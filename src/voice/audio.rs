//! Micro, haut-parleurs et codec Opus.
use super::{conn::Ctl, Hub};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc, Arc,
    },
    time::Duration,
};
use tokio::sync::mpsc::UnboundedSender;
use unsafe_libopus as opus;

pub const RATE: u32 = 48_000;
/// 20 ms par canal.
pub const FRAME: usize = 960;

pub struct Encoder(*mut opus::OpusEncoder);
unsafe impl Send for Encoder {}
impl Encoder {
    pub fn new() -> Option<Self> {
        let mut err = 0;
        // SAFETY : paramètres valides ; le pointeur est vérifié puis libéré dans Drop.
        unsafe {
            let e = opus::opus_encoder_create(RATE as i32, 1, opus::OPUS_APPLICATION_VOIP, &mut err);
            if e.is_null() || err != 0 {
                return None;
            }
            for (k, v) in [
                (opus::OPUS_SET_BITRATE_REQUEST, 64_000),
                (opus::OPUS_SET_INBAND_FEC_REQUEST, 1),
                (opus::OPUS_SET_PACKET_LOSS_PERC_REQUEST, 10),
            ] {
                opus::opus_encoder_ctl_impl(e, k, opus::varargs!(v));
            }
            Some(Self(e))
        }
    }
    pub fn encode(&mut self, mono: &[f32]) -> Option<Vec<u8>> {
        assert_eq!(mono.len(), FRAME);
        let mut out = vec![0; 1500];
        // SAFETY : `mono` contient FRAME échantillons et `out` la taille annoncée.
        let n = unsafe {
            opus::opus_encode_float(self.0, mono.as_ptr(), FRAME as i32, out.as_mut_ptr(), out.len() as i32)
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
}
#[derive(Default)]
struct Voice {
    buf: VecDeque<f32>,
    playing: bool,
}
impl Mixer {
    const START: usize = FRAME * 2 * 3;
    const MAX: usize = FRAME * 2 * 20;

    pub fn push(&mut self, key: (u64, u32), pcm: &[f32], volume: f32) {
        let v = self.voices.entry(key).or_default();
        v.buf.extend(pcm.iter().map(|s| s * volume));
        if v.buf.len() > Self::MAX {
            // Trop de retard accumulé : on revient au direct.
            v.buf.drain(..v.buf.len() - Self::START);
        }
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
            if v.playing {
                out[0] += v.buf.pop_front().unwrap_or(0.0);
                out[1] += v.buf.pop_front().unwrap_or(0.0);
            }
        }
        out.map(|s| s.clamp(-1.0, 1.0))
    }
}

/// Rééchantillonnage linéaire, un point à la fois.
struct Resampler<const N: usize> {
    step: f64,
    pos: f64,
    a: [f32; N],
    b: [f32; N],
}
impl<const N: usize> Resampler<N> {
    fn new(from: u32, to: u32) -> Self {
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
    fn push(&mut self, sample: [f32; N], mut sink: impl FnMut([f32; N])) {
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
        let Some(mut enc) = Encoder::new() else { return hub.warn("Encodeur audio indisponible".into()) };
        let mut rs = Resampler::<1>::new(rate, RATE);
        let mut buf: Vec<f32> = vec![];
        let mut gate = Gate::default();
        while !flag.load(Relaxed) {
            let Ok(chunk) = rx.recv_timeout(Duration::from_millis(200)) else { continue };
            for s in chunk {
                rs.push([s], |[v]| buf.push(v));
            }
            while buf.len() >= FRAME {
                let frame: Vec<f32> = buf.drain(..FRAME).collect();
                let level = db(&frame);
                hub.set_mic_level(level);
                let threshold = hub.config.lock().unwrap().gate;
                let muted = hub.muted.load(Relaxed) || hub.deafened.load(Relaxed);
                let msg = match gate.step(!muted && level > threshold) {
                    GateState::Open => enc.encode(&frame).map(Ctl::Audio),
                    GateState::Closing => Some(Ctl::AudioEnd),
                    GateState::Closed => None,
                };
                if msg.is_some_and(|m| mic.send(m).is_err()) {
                    return;
                }
            }
        }
    });
    AudioIo(stop)
}

fn db(frame: &[f32]) -> f32 {
    let power = frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32;
    10.0 * power.max(1e-10).log10()
}

/// Détection de voix : reste ouverte 300 ms après la dernière parole.
#[derive(Default)]
struct Gate {
    hold: u32,
}
#[derive(PartialEq, Debug)]
enum GateState {
    Open,
    Closing,
    Closed,
}
impl Gate {
    fn step(&mut self, loud: bool) -> GateState {
        if loud {
            self.hold = 16;
        }
        match self.hold {
            0 => GateState::Closed,
            1 => {
                self.hold = 0;
                GateState::Closing
            }
            _ => {
                self.hold -= 1;
                GateState::Open
            }
        }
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

fn input(hub: &Arc<Hub>, tx: mpsc::Sender<Vec<f32>>) -> Result<(cpal::Stream, u32), String> {
    let name = hub.config.lock().unwrap().input.clone();
    let dev = pick(true, &name).ok_or("aucun périphérique")?;
    let cfg = dev.default_input_config().map_err(|e| e.to_string())?;
    let (ch, rate) = (cfg.channels() as usize, cfg.sample_rate().0);
    let e = hub.clone();
    let s = dev
        .build_input_stream(
            &cfg.into(),
            move |data: &[f32], _: &_| {
                let mono = data.chunks(ch).map(|f| f.iter().sum::<f32>() / ch as f32).collect();
                let _ = tx.send(mono);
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
        let (mut enc, mut track) = (Encoder::new().unwrap(), Track::new().unwrap());
        let mut pcm = vec![];
        for n in (0..20).filter(|n| *n != 10) {
            pcm.extend(track.feed(n as u16, &enc.encode(&tone(n)).unwrap()));
        }
        assert_eq!(pcm.len(), 20 * FRAME * 2);
        assert!((db(&pcm[FRAME * 4..]) - -9.0).abs() < 2.0, "{}", db(&pcm));
        assert!(track.feed(5, &[0xF8, 0xFF, 0xFE]).is_empty(), "paquet en retard joué");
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
