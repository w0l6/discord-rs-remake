//! Micro, haut-parleurs et codec Opus.
use super::{conn::Ctl, Hub};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};
use tokio::sync::mpsc::UnboundedSender;
use unsafe_libopus as opus;

pub const RATE: u32 = 48_000;
/// 20 ms par canal.
pub const FRAME: usize = 960;

pub struct Encoder(*mut opus::OpusEncoder, usize);
unsafe impl Send for Encoder {}
impl Encoder {
    /// Voix en mono, son du PC en stéréo.
    pub fn new(channels: usize) -> Option<Self> {
        let (app, rate) =
            if channels == 1 { (opus::OPUS_APPLICATION_VOIP, 64_000) } else { (opus::OPUS_APPLICATION_AUDIO, 128_000) };
        let mut err = 0;
        // SAFETY : paramètres valides ; le pointeur est vérifié puis libéré dans Drop.
        unsafe {
            let e = opus::opus_encoder_create(RATE as i32, channels as i32, app, &mut err);
            if e.is_null() || err != 0 {
                return None;
            }
            for (k, v) in [
                (opus::OPUS_SET_BITRATE_REQUEST, rate),
                (opus::OPUS_SET_INBAND_FEC_REQUEST, 1),
                (opus::OPUS_SET_PACKET_LOSS_PERC_REQUEST, 10),
            ] {
                opus::opus_encoder_ctl_impl(e, k, opus::varargs!(v));
            }
            Some(Self(e, channels))
        }
    }
    pub fn encode(&mut self, pcm: &[f32]) -> Option<Vec<u8>> {
        assert_eq!(pcm.len(), FRAME * self.1);
        let mut out = vec![0; 1500];
        // SAFETY : `pcm` contient FRAME échantillons par canal et `out` la taille annoncée.
        let n = unsafe {
            opus::opus_encode_float(self.0, pcm.as_ptr(), FRAME as i32, out.as_mut_ptr(), out.len() as i32)
        };
        out.truncate(usize::try_from(n).ok()?);
        Some(out)
    }
}
impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe { opus::opus_encoder_destroy(self.0) }
    }
}

pub struct Decoder(*mut opus::OpusDecoder);
unsafe impl Send for Decoder {}
impl Decoder {
    pub fn new() -> Option<Self> {
        let mut err = 0;
        let d = unsafe { opus::opus_decoder_create(RATE as i32, 2, &mut err) };
        (!d.is_null() && err == 0).then_some(Self(d))
    }
    /// `None` : paquet perdu, le décodeur comble le trou. Sortie stéréo entrelacée.
    pub fn decode(&mut self, packet: Option<&[u8]>) -> Option<Vec<f32>> {
        const MAX: usize = 5760; // 120 ms, durée maximale d'un paquet Opus
        let mut out = vec![0.0; MAX * 2];
        let (ptr, len, size) = match packet {
            Some(p) => (p.as_ptr(), p.len() as i32, MAX),
            None => (std::ptr::null(), 0, FRAME),
        };
        // SAFETY : `out` peut contenir `size` échantillons stéréo.
        let n = unsafe { opus::opus_decode_float(self.0, ptr, len, out.as_mut_ptr(), size as i32, 0) };
        out.truncate(usize::try_from(n).ok()? * 2);
        Some(out)
    }
}
impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe { opus::opus_decoder_destroy(self.0) }
    }
}

/// Mélange toutes les personnes entendues (stéréo 48 kHz).
#[derive(Default)]
pub struct Mixer {
    voices: HashMap<(u64, u32), Voice>,
    /// Sons du soundboard en cours : personne, son, position, volume.
    clips: Vec<(u64, Arc<Vec<f32>>, usize, f32)>,
}
#[derive(Default)]
struct Voice {
    buf: VecDeque<f32>,
    playing: bool,
    /// Plus petite réserve vue depuis `seen` échantillons.
    low: usize,
    seen: u32,
}
impl Voice {
    /// Réserve jamais utilisée pendant une seconde : du retard inutile, qu'on retire en fondu.
    fn trim(&mut self) {
        self.low = self.low.min(self.buf.len());
        self.seen += 1;
        if self.seen < RATE {
            return;
        }
        let extra = self.low.saturating_sub(FRAME * 2) & !1;
        (self.low, self.seen) = (usize::MAX, 0);
        const FADE: usize = 480;
        if extra < FADE || self.buf.len() < extra + FADE {
            return;
        }
        for i in 0..FADE {
            let k = i as f32 / FADE as f32;
            self.buf[extra + i] = self.buf[i] * (1.0 - k) + self.buf[extra + i] * k;
        }
        self.buf.drain(..extra);
    }
}
impl Mixer {
    const START: usize = FRAME * 2 * 3;
    const MAX: usize = FRAME * 2 * 12;

    pub fn push(&mut self, key: (u64, u32), pcm: &[f32], volume: f32) {
        let v = self.voices.entry(key).or_default();
        v.buf.extend(pcm.iter().map(|s| s * volume));
        if v.buf.len() > Self::MAX {
            // Trop de retard accumulé : on revient au direct.
            v.buf.drain(..v.buf.len() - Self::START);
        }
    }
    pub fn play(&mut self, user: u64, clip: Arc<Vec<f32>>, volume: f32) {
        // Au plus huit à la fois : au-delà, ce n'est plus que du bruit.
        if self.clips.len() < 8 {
            self.clips.push((user, clip, 0, volume));
        }
    }
    /// Fait taire les sons de cette personne.
    pub fn hush(&mut self, user: u64) {
        self.clips.retain(|c| c.0 != user);
    }
    pub fn remove_conn(&mut self, conn: u64) {
        self.voices.retain(|k, _| k.0 != conn);
    }
    #[cfg(test)]
    pub fn loudest(&self) -> f32 {
        self.voices.values().flat_map(|v| &v.buf).fold(0.0, |m, s| m.max(s.abs()))
    }
    fn next(&mut self) -> [f32; 2] {
        let mut out = [0.0; 2];
        for v in self.voices.values_mut() {
            v.playing = !v.buf.is_empty() && (v.playing || v.buf.len() >= Self::START);
            if !v.playing {
                (v.low, v.seen) = (usize::MAX, 0);
            } else {
                v.trim();
                out[0] += v.buf.pop_front().unwrap_or(0.0);
                out[1] += v.buf.pop_front().unwrap_or(0.0);
            }
        }
        self.clips.retain_mut(|(_, clip, at, volume)| {
            let Some(s) = clip.get(*at..*at + 2) else { return false };
            out[0] += s[0] * *volume;
            out[1] += s[1] * *volume;
            *at += 2;
            true
        });
        out.map(|s| s.clamp(-1.0, 1.0))
    }
}

/// Rééchantillonnage linéaire, un point à la fois.
pub struct Resampler<const N: usize> {
    step: f64,
    pos: f64,
    a: [f32; N],
    b: [f32; N],
}
impl<const N: usize> Resampler<N> {
    pub fn new(from: u32, to: u32) -> Self {
        Self { step: from as f64 / to as f64, pos: 0.0, a: [0.0; N], b: [0.0; N] }
    }
    fn at(&self) -> [f32; N] {
        std::array::from_fn(|i| self.a[i] + (self.b[i] - self.a[i]) * self.pos as f32)
    }
    fn pull(&mut self, mut source: impl FnMut() -> [f32; N]) -> [f32; N] {
        while self.pos >= 1.0 {
            self.pos -= 1.0;
            self.a = std::mem::replace(&mut self.b, source());
        }
        let v = self.at();
        self.pos += self.step;
        v
    }
    pub fn push(&mut self, sample: [f32; N], mut sink: impl FnMut([f32; N])) {
        self.a = std::mem::replace(&mut self.b, sample);
        while self.pos < 1.0 {
            sink(self.at());
            self.pos += self.step;
        }
        self.pos -= 1.0;
    }
}

pub fn devices(input: bool) -> Vec<String> {
    let host = cpal::default_host();
    let all = if input { host.input_devices() } else { host.output_devices() };
    all.map(|d| d.filter_map(|d| d.name().ok()).collect()).unwrap_or_default()
}
fn pick(input: bool, name: &Option<String>) -> Option<cpal::Device> {
    let host = cpal::default_host();
    let named = name.as_ref().and_then(|n| {
        let mut all = if input { host.input_devices() } else { host.output_devices() }.ok()?;
        all.find(|d| d.name().is_ok_and(|x| x == *n))
    });
    named.or_else(|| if input { host.default_input_device() } else { host.default_output_device() })
}

/// Garde le son ouvert ; tout s'arrête quand la valeur est détruite.
pub struct AudioIo(Arc<AtomicBool>);
impl Drop for AudioIo {
    fn drop(&mut self) {
        self.0.store(true, Relaxed);
    }
}

/// `mic` reçoit les paquets Opus ; `None` pour n'ouvrir que la sortie.
pub fn start(hub: Arc<Hub>, mic: Option<UnboundedSender<Ctl>>) -> AudioIo {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    std::thread::spawn(move || {
        urgent();
        let _out = output(&hub).map_err(|e| hub.warn(format!("Sortie audio : {e}")));
        let (tx, rx) = mpsc::channel();
        let input = mic.is_some().then(|| input(&hub, tx));
        if let Some(Err(e)) = &input {
            hub.warn(format!("Micro : {e}"));
        }
        let (Some(mic), Some(Ok((_stream, rate)))) = (mic, input) else {
            while !flag.load(Relaxed) {
                std::thread::sleep(Duration::from_millis(100));
            }
            return;
        };
        let Some(mut enc) = Encoder::new(1) else { return hub.warn("Encodeur audio indisponible".into()) };
        let mut mic_in = Mic::new(rate);
        while !flag.load(Relaxed) {
            let Ok(first) = rx.recv_timeout(Duration::from_millis(200)) else { continue };
            // Tout ce qui attend est lu d'un coup, pour voir un éventuel retard.
            for (at, chunk) in std::iter::once(first).chain(rx.try_iter()) {
                mic_in.add(at, &chunk);
            }
            while let Some((frame, clock, at)) = mic_in.next() {
                let level = db(&frame);
                hub.set_mic_level(level);
                let threshold = hub.config.lock().unwrap().gate;
                let muted = hub.muted.load(Relaxed) || hub.deafened.load(Relaxed);
                let opus = match mic_in.gate.step(level > threshold, muted) {
                    GateState::Open => enc.encode(&frame),
                    GateState::Silence => Some(SILENCE.to_vec()),
                    GateState::End => {
                        if mic.send(Ctl::AudioEnd).is_err() {
                            return;
                        }
                        None
                    }
                    GateState::Closed => None,
                };
                if opus.is_some_and(|opus| mic.send(Ctl::Audio { opus, clock, at }).is_err()) {
                    return;
                }
            }
        }
    });
    AudioIo(stop)
}

/// Passe devant l'encodage vidéo, qui occupe sinon tous les cœurs et retarde la voix.
pub fn urgent() {
    use windows::Win32::System::Threading::*;
    // SAFETY : ne concerne que le thread qui appelle.
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
}

pub fn db(frame: &[f32]) -> f32 {
    let power = frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32;
    10.0 * power.max(1e-10).log10()
}

pub const SILENCE: [u8; 3] = davey::OPUS_SILENCE_PACKET;

/// Découpe le micro en trames de 20 ms, datées par leur position dans la prise de son.
struct Mic {
    rs: Resampler<1>,
    buf: Vec<f32>,
    /// Avance aussi pendant les silences : l'application d'en face prend sinon
    /// chaque pause pour un retard du réseau, et retarde la voix d'autant.
    clock: u32,
    at: Instant,
    gate: Gate,
}
impl Mic {
    /// Au-delà, le son en attente est trop vieux : on revient au direct.
    const MAX: usize = FRAME * 5;

    fn new(rate: u32) -> Self {
        Self { rs: Resampler::new(rate, RATE), buf: vec![], clock: 0, at: Instant::now(), gate: Gate::default() }
    }
    fn add(&mut self, at: Instant, chunk: &[f32]) {
        for s in chunk {
            self.rs.push([*s], |[v]| self.buf.push(v));
        }
        self.at = at;
        if self.buf.len() > Self::MAX {
            let old = self.buf.len() - FRAME;
            self.buf.drain(..old);
            self.clock = self.clock.wrapping_add(old as u32);
        }
    }
    fn next(&mut self) -> Option<(Vec<f32>, u32, Instant)> {
        if self.buf.len() < FRAME {
            return None;
        }
        let clock = self.clock;
        self.clock = clock.wrapping_add(FRAME as u32);
        Some((self.buf.drain(..FRAME).collect(), clock, self.at))
    }
}

/// Détection de voix : reste ouverte 300 ms après la dernière parole, puis
/// envoie cinq trames de silence, au rythme normal, comme Discord le demande.
#[derive(Default)]
pub struct Gate {
    hold: u32,
}
#[derive(PartialEq, Debug)]
pub enum GateState {
    Open,
    Silence,
    End,
    Closed,
}
impl Gate {
    const TAIL: u32 = 6;

    pub fn step(&mut self, loud: bool, muted: bool) -> GateState {
        if muted {
            // Couper le micro doit être immédiat.
            self.hold = self.hold.min(Self::TAIL);
        } else if loud {
            self.hold = Self::TAIL + 15;
        }
        let state = match self.hold {
            0 => return GateState::Closed,
            1 => GateState::End,
            2..=Self::TAIL => GateState::Silence,
            _ => GateState::Open,
        };
        self.hold -= 1;
        state
    }
}

type Stream = Result<cpal::Stream, String>;

fn output(hub: &Arc<Hub>) -> Stream {
    let name = hub.config.lock().unwrap().output.clone();
    let dev = pick(false, &name).ok_or("aucun périphérique")?;
    let cfg = dev.default_output_config().map_err(|e| e.to_string())?;
    let ch = cfg.channels() as usize;
    let mut rs = Resampler::<2>::new(RATE, cfg.sample_rate().0);
    let (h, e) = (hub.clone(), hub.clone());
    let s = dev
        .build_output_stream(
            &cfg.into(),
            move |data: &mut [f32], _: &_| {
                let deaf = h.deafened.load(Relaxed);
                let mut mix = h.mixer.lock().unwrap();
                for frame in data.chunks_mut(ch) {
                    let v = rs.pull(|| mix.next());
                    let v = if deaf { [0.0; 2] } else { v };
                    if let [mono] = frame {
                        *mono = (v[0] + v[1]) / 2.0;
                    } else {
                        frame.fill(0.0);
                        frame[..2].copy_from_slice(&v);
                    }
                }
            },
            move |err| e.warn(format!("Sortie audio : {err}")),
            None,
        )
        .map_err(|e| e.to_string())?;
    s.play().map_err(|e| e.to_string())?;
    Ok(s)
}

fn input(hub: &Arc<Hub>, tx: mpsc::Sender<(Instant, Vec<f32>)>) -> Result<(cpal::Stream, u32), String> {
    let name = hub.config.lock().unwrap().input.clone();
    let dev = pick(true, &name).ok_or("aucun périphérique")?;
    let cfg = dev.default_input_config().map_err(|e| e.to_string())?;
    let (ch, rate) = (cfg.channels() as usize, cfg.sample_rate().0);
    let (h, e) = (hub.clone(), hub.clone());
    let s = dev
        .build_input_stream(
            &cfg.into(),
            move |data: &[f32], info: &cpal::InputCallbackInfo| {
                let t = info.timestamp();
                // Retard propre au micro (Bluetooth…) : noté, mais ce son reste du direct.
                let age = t.callback.duration_since(&t.capture).unwrap_or_default();
                h.mic_delay.store(age.as_millis() as u32, Relaxed);
                let mono = data.chunks(ch).map(|f| f.iter().sum::<f32>() / ch as f32).collect();
                let _ = tx.send((Instant::now(), mono));
            },
            move |err| e.warn(format!("Micro : {err}")),
            None,
        )
        .map_err(|e| e.to_string())?;
    s.play().map_err(|e| e.to_string())?;
    Ok((s, rate))
}

/// Suit une voix reçue : comble les pertes courtes, ignore les paquets en retard.
pub struct Track {
    dec: Decoder,
    last: Option<u16>,
}
impl Track {
    pub fn new() -> Option<Self> {
        Some(Self { dec: Decoder::new()?, last: None })
    }
    pub fn feed(&mut self, seq: u16, packet: &[u8]) -> Vec<f32> {
        let step = self.last.map_or(1, |l| seq.wrapping_sub(l) as i16);
        // Un grand saut en arrière est une reprise de flux, pas un retard.
        if step <= 0 && step > -100 {
            return vec![];
        }
        self.last = Some(seq);
        let mut out = vec![];
        if (2..=4).contains(&step) {
            for _ in 1..step {
                out.extend(self.dec.decode(None).unwrap_or_default());
            }
        }
        out.extend(self.dec.decode(Some(packet)).unwrap_or_default());
        out
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn tone(n: usize) -> Vec<f32> {
        let at = |i: usize| (n * FRAME + i) as f32 / RATE as f32;
        (0..FRAME).map(|i| (at(i) * 440.0 * std::f32::consts::TAU).sin() * 0.5).collect()
    }

    #[test]
    fn opus_keeps_the_sound_even_with_a_lost_packet() {
        let (mut enc, mut track) = (Encoder::new(1).unwrap(), Track::new().unwrap());
        let mut pcm = vec![];
        for n in (0..20).filter(|n| *n != 10) {
            pcm.extend(track.feed(n as u16, &enc.encode(&tone(n)).unwrap()));
        }
        assert_eq!(pcm.len(), 20 * FRAME * 2);
        assert!((db(&pcm[FRAME * 4..]) - -9.0).abs() < 2.0, "{}", db(&pcm));
        assert!(track.feed(5, &[0xF8, 0xFF, 0xFE]).is_empty(), "paquet en retard joué");
    }

    #[test]
    fn mic_clock_follows_time_through_silence() {
        let mut mic = Mic::new(RATE);
        let (mut sent, mut frames) = (vec![], 0u32);
        let mut run = |mic: &mut Mic, n: usize, loud: bool, muted: bool| {
            for i in 0..n {
                mic.add(Instant::now(), &if loud { tone(i) } else { vec![0.0; FRAME] });
                while let Some((f, clock, _)) = mic.next() {
                    assert_eq!(clock, frames * FRAME as u32);
                    frames += 1;
                    sent.push(mic.gate.step(db(&f) > -50.0, muted));
                }
            }
            std::mem::take(&mut sent)
        };
        let count = |v: &[GateState], s: GateState| v.iter().filter(|x| **x == s).count();
        assert_eq!(count(&run(&mut mic, 50, true, false), GateState::Open), 50);
        let quiet = run(&mut mic, 150, false, false);
        let all = [GateState::Open, GateState::Silence, GateState::End].map(|s| count(&quiet, s));
        assert_eq!(all, [14, 5, 1]);
        // Reprise pile après 3 s de silence, puis micro coupé en pleine parole.
        assert_eq!(run(&mut mic, 1, true, false), [GateState::Open]);
        assert_eq!(count(&run(&mut mic, 20, true, true), GateState::Open), 0);
        // Une seconde de retard d'un coup : seule la dernière trame est gardée.
        mic.add(Instant::now(), &vec![0.0; RATE as usize]);
        assert_eq!(mic.next().unwrap().1, (frames * FRAME as u32) + RATE - FRAME as u32);
        assert!(mic.next().is_none());
    }

    #[test]
    fn mixer_gives_back_useless_delay() {
        let mut m = Mixer::default();
        // 200 ms arrivent d'un coup, puis le rythme redevient normal.
        (0..10).for_each(|_| m.push((1, 1), &[0.1; FRAME * 2], 1.0));
        for _ in 0..150 {
            (0..FRAME).for_each(|_| assert!((m.next()[0] - 0.1).abs() < 0.001, "coupure audible"));
            m.push((1, 1), &[0.1; FRAME * 2], 1.0);
        }
        let ms = m.voices[&(1, 1)].buf.len() / (FRAME * 2) * 20;
        assert!(ms <= 60, "{ms} ms de retard gardés");
    }

    #[test]
    fn clips_play_over_voices_and_can_be_hushed() {
        let mut m = Mixer::default();
        let clip = Arc::new(vec![0.4; 200]);
        m.play(1, clip.clone(), 0.5);
        m.play(2, clip, 1.0);
        assert!((m.next()[0] - 0.6).abs() < 1e-6);
        m.hush(2);
        assert!((m.next()[1] - 0.2).abs() < 1e-6);
        (0..200).for_each(|_| _ = m.next());
        assert_eq!((m.next(), m.clips.len()), ([0.0; 2], 0));
    }

    #[test]
    fn resampler_keeps_duration() {
        let (mut rs, mut n) = (Resampler::<1>::new(44_100, 48_000), 0);
        (0..44_100).for_each(|_| rs.push([0.5], |_| n += 1));
        assert!((47_990..=48_010).contains(&n), "{n}");
        let (mut rs, mut n) = (Resampler::<2>::new(48_000, 44_100), 0);
        (0..44_100).for_each(|_| { rs.pull(|| { n += 1; [0.0; 2] }); });
        assert!((47_990..=48_010).contains(&n), "{n}");
    }
}
