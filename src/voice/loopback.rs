//! Son du PC pour le partage d'écran : celui d'une application, ou tout sauf FaultCord.
use super::{
    audio::{db, urgent, Encoder, Gate, GateState, FRAME, RATE, SILENCE},
    conn::Ctl,
    video::Source,
    Hub,
};
use std::{
    mem::ManuallyDrop,
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};
use tokio::sync::mpsc::UnboundedSender;
use windows::{
    core::{implement, w, Interface, IUnknown, Ref, HRESULT},
    Win32::{
        Foundation::{CloseHandle, HWND},
        Media::Audio::*,
        System::{
            Com::{CoInitializeEx, BLOB, COINIT_MULTITHREADED},
            Threading::{CreateEventW, WaitForSingleObject},
            Variant::VT_BLOB,
        },
        UI::WindowsAndMessaging::{FindWindowExW, GetWindowThreadProcessId},
    },
};

/// Capture en cours ; s'arrête quand la valeur est détruite.
pub struct Loopback(Arc<AtomicBool>);
impl Drop for Loopback {
    fn drop(&mut self) {
        self.0.store(true, Relaxed);
    }
}

/// Processus à écouter, et s'il faut l'écouter ou au contraire l'exclure.
fn target(source: &Source) -> Option<(u32, bool)> {
    match source {
        Source::Camera(_) => None,
        // Sans FaultCord : les amis s'entendraient eux-mêmes en écho.
        Source::Monitor(_) => Some((std::process::id(), false)),
        Source::Window(h) => {
            let top = HWND(*h as *mut _);
            let mut pid = 0;
            // SAFETY : une fenêtre fermée entre-temps donne simplement une erreur.
            unsafe {
                // Les applications du Store vivent dans la fenêtre d'un autre processus.
                let inner = FindWindowExW(Some(top), None, w!("Windows.UI.Core.CoreWindow"), None);
                GetWindowThreadProcessId(inner.unwrap_or(top), Some(&mut pid));
            }
            (pid != 0).then_some((pid, true))
        }
    }
}

pub fn start(hub: Arc<Hub>, source: &Source, out: UnboundedSender<Ctl>) -> Option<Loopback> {
    let (pid, include) = target(source)?;
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    std::thread::spawn(move || {
        urgent();
        let Some(mut enc) = Encoder::new(2) else { return hub.warn("Encodeur audio indisponible".into()) };
        let (mut feed, begun) = (Feed::default(), Instant::now());
        let r = capture(pid, include, &flag, |pcm| {
            match pcm {
                Some(pcm) => feed.buf.extend(pcm),
                None => feed.catch_up((begun.elapsed().as_micros() * 48 / 1000) as usize),
            }
            while let Some((state, frame, clock)) = feed.next() {
                let opus = match state {
                    GateState::Open => enc.encode(&frame),
                    GateState::Silence => Some(SILENCE.to_vec()),
                    GateState::End | GateState::Closed => None,
                };
                let at = Instant::now();
                if opus.is_some_and(|opus| out.send(Ctl::Audio { opus, clock, at }).is_err()) {
                    return false;
                }
            }
            true
        });
        if let Err(e) = r {
            hub.warn(format!("Son du partage indisponible : {}", e.message()));
        }
    });
    Some(Loopback(stop))
}

/// Découpe le son capturé en trames de 20 ms, sans rien envoyer pendant les silences.
#[derive(Default)]
struct Feed {
    buf: Vec<f32>,
    clock: usize,
    gate: Gate,
}
impl Feed {
    /// Windows n'envoie rien quand rien ne joue : l'horloge doit avancer quand même.
    fn catch_up(&mut self, now: usize) {
        let missing = now.saturating_sub(self.clock + self.buf.len() / 2);
        self.buf.resize(self.buf.len() + missing * 2, 0.0);
    }
    fn next(&mut self) -> Option<(GateState, Vec<f32>, u32)> {
        if self.buf.len() < FRAME * 2 {
            return None;
        }
        let frame: Vec<f32> = self.buf.drain(..FRAME * 2).collect();
        let clock = self.clock as u32;
        self.clock += FRAME;
        Some((self.gate.step(db(&frame) > -90.0, false), frame, clock))
    }
}

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Done(mpsc::Sender<()>);
impl IActivateAudioInterfaceCompletionHandler_Impl for Done_Impl {
    fn ActivateCompleted(&self, _: Ref<'_, IActivateAudioInterfaceAsyncOperation>) -> windows::core::Result<()> {
        let _ = self.0.send(());
        Ok(())
    }
}

/// `sink` reçoit le son stéréo, ou `None` quand rien n'est arrivé depuis 100 ms ; il renvoie `false` pour arrêter.
fn capture(
    pid: u32,
    include: bool,
    stop: &AtomicBool,
    mut sink: impl FnMut(Option<&[f32]>) -> bool,
) -> windows::core::Result<()> {
    let mode = if include {
        PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE
    } else {
        PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE
    };
    let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS { TargetProcessId: pid, ProcessLoopbackMode: mode },
        },
    };
    let format = WAVEFORMATEX {
        wFormatTag: 3, // nombres à virgule
        nChannels: 2,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * 8,
        nBlockAlign: 8,
        wBitsPerSample: 32,
        cbSize: 0,
    };
    // SAFETY : `params`, `variant` et `format` vivent jusqu'à la fin des appels qui les lisent ;
    // `variant` n'est jamais libéré, car il pointe vers la pile et non vers une allocation COM.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let mut variant = ManuallyDrop::new(windows::Win32::System::Com::StructuredStorage::PROPVARIANT::default());
        let inner = &mut *variant.Anonymous.Anonymous;
        inner.vt = VT_BLOB;
        inner.Anonymous.blob =
            BLOB { cbSize: size_of_val(&params) as u32, pBlobData: (&raw mut params).cast() };
        let (tx, rx) = mpsc::channel();
        let handler: IActivateAudioInterfaceCompletionHandler = Done(tx).into();
        let op = ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&raw const *variant),
            &handler,
        )?;
        let _ = rx.recv_timeout(Duration::from_secs(5));
        let (mut status, mut client) = (HRESULT(0), None::<IUnknown>);
        op.GetActivateResult(&mut status, &mut client)?;
        status.ok()?;
        let client: IAudioClient = client.ok_or(windows::core::Error::empty())?.cast()?;
        let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
            | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 200_000, 0, &format, None)?;
        let event = CreateEventW(None, false, false, None)?;
        client.SetEventHandle(event)?;
        let reader: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        let mut last = Instant::now();
        let r = 'run: loop {
            if stop.load(Relaxed) {
                break Ok(());
            }
            WaitForSingleObject(event, 50);
            loop {
                match reader.GetNextPacketSize() {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(e) => break 'run Err(e),
                }
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
                if let Err(e) = reader.GetBuffer(&mut data, &mut frames, &mut flags, None, None) {
                    break 'run Err(e);
                }
                last = Instant::now();
                let n = frames as usize * 2;
                let more = if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    sink(Some(&vec![0.0; n]))
                } else {
                    sink(Some(std::slice::from_raw_parts(data.cast(), n)))
                };
                let _ = reader.ReleaseBuffer(frames);
                if !more {
                    break 'run Ok(());
                }
            }
            if last.elapsed() > Duration::from_millis(100) && !sink(None) {
                break Ok(());
            }
        };
        let _ = client.Stop();
        let _ = CloseHandle(event);
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_runs_while_nothing_plays() {
        let mut f = Feed::default();
        f.buf.extend([0.5; FRAME * 2 * 3]);
        let drain = |f: &mut Feed| std::iter::from_fn(|| f.next().map(|(s, _, c)| (s, c))).collect::<Vec<_>>();
        assert!(drain(&mut f).iter().all(|(s, _)| *s == GateState::Open));
        // Deux secondes sans rien : le son s'éteint, puis plus aucun envoi.
        f.catch_up(RATE as usize * 2);
        let quiet = drain(&mut f);
        assert_eq!(quiet.last().unwrap(), &(GateState::Closed, (RATE as usize * 2 - FRAME) as u32));
        f.buf.extend([0.5; FRAME * 2]);
        assert_eq!(drain(&mut f), [(GateState::Open, RATE * 2)]);
    }

    /// Joue un son inaudible (19 kHz, très faible) depuis ce programme : l'inclure doit le capter, l'exclure non.
    #[test]
    #[ignore]
    fn real_loopback() {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        const TONE: f32 = 19_000.0;
        let dev = cpal::default_host().default_output_device().expect("sortie audio");
        let cfg = dev.default_output_config().unwrap();
        let (ch, rate) = (cfg.channels() as usize, cfg.sample_rate().0 as f32);
        let mut n = 0u32;
        let play = move |d: &mut [f32], _: &cpal::OutputCallbackInfo| {
            d.chunks_mut(ch).for_each(|f| {
                n = (n + 1) % rate as u32;
                f.fill((n as f32 * TONE / rate * std::f32::consts::TAU).sin() * 0.01);
            });
        };
        let s = dev.build_output_stream(&cfg.into(), play, |e| panic!("{e}"), None).unwrap();
        s.play().unwrap();
        // Force de ce signal précis, sans se laisser tromper par le reste du PC.
        let run = |include: bool| {
            let (begun, mut pcm) = (Instant::now(), vec![]);
            capture(std::process::id(), include, &AtomicBool::new(false), |p| {
                pcm.extend(p.unwrap_or_default().iter().step_by(2).copied());
                begun.elapsed() < Duration::from_millis(1500)
            })
            .unwrap();
            let (mut re, mut im) = (0f64, 0f64);
            for (i, v) in pcm.iter().enumerate() {
                let a = i as f64 * TONE as f64 / RATE as f64 * std::f64::consts::TAU;
                (re, im) = (re + *v as f64 * a.cos(), im + *v as f64 * a.sin());
            }
            let force = 2.0 * re.hypot(im) / pcm.len().max(1) as f64;
            println!("inclus {include} : {} échantillons, signal {force:.6}", pcm.len());
            force
        };
        let (with, without) = std::thread::scope(|t| {
            let a = t.spawn(|| run(true));
            let b = run(false);
            (a.join().unwrap(), b)
        });
        assert!(with > 0.0005, "son de l'application non capté");
        assert!(without < with / 20.0, "FaultCord s'entendrait lui-même");
    }
}
