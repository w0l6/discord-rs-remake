//! Caméra, capture d'écran, encodage et décodage H264.
use super::{conn::Ctl, Frame, Hub, Key};
use nokhwa::{
    utils::{ApiBackend, CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType, Resolution},
};
use openh264::{
    decoder::Decoder,
    encoder::{BitRate, Complexity, Encoder, EncoderConfig, FrameRate, IntraFramePeriod, RateControlMode, UsageType},
    formats::{YUVBuffer, YUVSource},
    OpenH264API,
};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio::sync::mpsc::UnboundedSender;
use windows_capture::{
    capture::{Context, GraphicsCaptureApiHandler},
    frame::Frame as WinFrame,
    graphics_capture_api::{GraphicsCaptureApi, InternalCaptureControl},
    monitor::Monitor,
    settings::*,
    window::Window,
};

pub const FPS: u32 = 30;

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Camera(u32),
    /// Numéro d'écran, à partir de 1.
    Monitor(usize),
    Window(isize),
}

/// Réglages d'un partage d'écran.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quality {
    pub height: u32,
    pub fps: u32,
    pub cursor: bool,
    /// Partager aussi le son du PC.
    pub sound: bool,
    pub mode: Mode,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    /// Le plus fluide possible.
    Game,
    /// Le plus net possible, 15 images par seconde.
    Text,
    Custom,
}
impl Default for Quality {
    fn default() -> Self {
        Self { height: 720, fps: FPS, cursor: true, sound: true, mode: Mode::Game }
    }
}
impl Quality {
    /// Ramène aux limites de Discord pour ce compte et ce serveur.
    pub fn capped(self, (height, fps): (u32, u32)) -> Self {
        let (h, f) = match self.mode {
            // En 1440p, l'encodage n'atteint pas 60 images par seconde.
            Mode::Game => (height.min(1080), fps),
            Mode::Text => (height, 15),
            Mode::Custom => (self.height, self.fps),
        };
        Self { height: h.clamp(480, height), fps: f.clamp(5, fps), ..self }
    }
    fn bitrate(&self) -> u32 {
        // 4 Mbit/s en 720p à 30 images/s ; le reste grandit moins vite que le nombre de pixels.
        let pixels = (self.height as f64 / 720.0).powi(2) * self.fps as f64 / 30.0;
        (4e6 * pixels.powf(0.55)) as u32
    }
}

/// Écrans puis fenêtres que l'on peut partager.
pub fn share_targets() -> Vec<(String, Source)> {
    let screens = Monitor::enumerate().unwrap_or_default().into_iter().enumerate().map(|(i, m)| {
        let size = m.width().ok().zip(m.height().ok()).map(|(w, h)| format!(" ({w}×{h})"));
        (format!("Écran {}{}", i + 1, size.unwrap_or_default()), Source::Monitor(i + 1))
    });
    let windows = Window::enumerate().unwrap_or_default().into_iter().filter_map(|w| {
        let title = w.title().ok().filter(|t| !t.trim().is_empty())?;
        Some((title, Source::Window(w.as_raw_hwnd() as isize)))
    });
    screens.chain(windows).collect()
}
pub fn cameras() -> Vec<(String, u32)> {
    let all = nokhwa::query(ApiBackend::MediaFoundation).unwrap_or_default();
    all.iter().filter_map(|c| Some((c.human_name(), c.index().as_index().ok()?))).collect()
}

/// Image brute, avec la position du rouge et du bleu dans chaque pixel.
pub struct Raw {
    pub w: usize,
    pub h: usize,
    pub bpp: usize,
    pub red: usize,
    pub data: Vec<u8>,
}

/// Taille de sortie : tient dans un cadre 16:9 de hauteur `max`, dimensions paires.
pub fn fit(w: usize, h: usize, max: u32) -> (usize, usize) {
    let max = max as f64;
    let k = (max * 16.0 / 9.0 / w as f64).min(max / h as f64).min(1.0);
    let even = |v: usize| (((v as f64 * k).round() as usize) & !1).max(16);
    (even(w), even(h))
}

/// Redimensionne (interpolation bilinéaire) et convertit en I420 BT.601.
pub fn to_i420(src: &Raw, w: usize, h: usize) -> YUVBuffer {
    let mut out = vec![0u8; w * h * 3 / 2];
    let (luma, chroma) = out.split_at_mut(w * h);
    let (us, vs) = chroma.split_at_mut(w * h / 4);
    // Positions en virgule fixe 8 bits.
    let axis = |i: usize, from: usize, to: usize| {
        let p = ((i * 2 + 1) * from * 128 / to).saturating_sub(128);
        let a = (p >> 8).min(from - 1);
        (a, (a + 1).min(from - 1), (p & 255) as u32)
    };
    let cols: Vec<_> = (0..w).map(|x| axis(x, src.w, w)).collect();
    let (red, blue) = (src.red, 2 - src.red);
    let line = |y: usize, luma: &mut [u8], us: &mut [u8], vs: &mut [u8]| {
        let (y0, y1, fy) = axis(y, src.h, h);
        let row = |y: usize| &src.data[y * src.w * src.bpp..(y + 1) * src.w * src.bpp];
        let (top, bottom) = (row(y0), row(y1));
        for (x, &(x0, x1, fx)) in cols.iter().enumerate() {
            let (i, j) = (x0 * src.bpp, x1 * src.bpp);
            let get = |c: usize| {
                let t = top[i + c] as u32 * (256 - fx) + top[j + c] as u32 * fx;
                let b = bottom[i + c] as u32 * (256 - fx) + bottom[j + c] as u32 * fx;
                ((t * (256 - fy) + b * fy) >> 16) as i32
            };
            let (r, g, b) = (get(red), get(1), get(blue));
            luma[x] = (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16) as u8;
            if x & 1 == 0 && y & 1 == 0 {
                us[x / 2] = (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128) as u8;
                vs[x / 2] = (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128) as u8;
            }
        }
    };
    // Quatre bandes horizontales, une par thread.
    let band = h.div_ceil(8) * 2;
    std::thread::scope(|s| {
        let chroma = us.chunks_mut(band * w / 4).zip(vs.chunks_mut(band * w / 4));
        for (n, (luma, (us, vs))) in luma.chunks_mut(band * w).zip(chroma).enumerate() {
            let line = &line;
            s.spawn(move || {
                for (i, l) in luma.chunks_mut(w).enumerate() {
                    let c = i / 2 * (w / 2)..(i / 2 + 1) * (w / 2);
                    line(n * band + i, l, &mut us[c.clone()], &mut vs[c]);
                }
            });
        }
    });
    YUVBuffer::from_vec(out, w, h)
}

fn to_rgba(yuv: &YUVBuffer) -> Frame {
    let (w, h) = yuv.dimensions();
    let (ys, us, vs) = (yuv.y(), yuv.u(), yuv.v());
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let c = 298 * (ys[y * w + x] as i32 - 16);
            let i = y / 2 * (w / 2) + x / 2;
            let (d, e) = (us[i] as i32 - 128, vs[i] as i32 - 128);
            let px = |v: i32| ((v + 128) >> 8).clamp(0, 255) as u8;
            rgba.extend([px(c + 409 * e), px(c - 100 * d - 208 * e), px(c + 516 * d), 255]);
        }
    }
    Frame { w, h, rgba, serial: 0 }
}

/// Le mode « contenu d'écran » d'OpenH264 est 7 fois plus lent : trop pour du 30 images/s.
pub fn encoder(bitrate: u32, fps: u32) -> Result<Encoder, String> {
    let cfg = EncoderConfig::new()
        .bitrate(BitRate::from_bps(bitrate))
        .max_frame_rate(FrameRate::from_hz(fps as f32))
        .rate_control_mode(RateControlMode::Bitrate)
        .usage_type(UsageType::CameraVideoRealTime)
        .intra_frame_period(IntraFramePeriod::from_num_frames(fps * 5))
        .skip_frames(true)
        .complexity(Complexity::Low)
        .num_threads(4);
    Encoder::with_api_config(OpenH264API::from_source(), cfg).map_err(|e| e.to_string())
}

/// Capture en cours ; s'arrête quand la valeur est détruite.
pub struct Capture(Arc<AtomicBool>);
impl Drop for Capture {
    fn drop(&mut self) {
        self.0.store(true, Relaxed);
    }
}

type Slot = Arc<Mutex<Option<Raw>>>;

/// `force_key` : passe à vrai quand quelqu'un a besoin d'une image complète.
pub fn start(
    hub: Arc<Hub>,
    source: Source,
    key: Key,
    out: UnboundedSender<Ctl>,
    force_key: Arc<AtomicBool>,
) -> Capture {
    let stop = Arc::new(AtomicBool::new(false));
    let slot: Slot = Default::default();
    let (s, st, h, ended) = (slot.clone(), stop.clone(), hub.clone(), out.clone());
    let src = source.clone();
    let (q, bitrate) = match source {
        Source::Camera(_) => (Quality::default(), 2_000_000),
        _ => {
            let q = hub.config.lock().unwrap().share;
            (q, q.bitrate())
        }
    };
    std::thread::spawn(move || {
        let done = match src {
            Source::Camera(i) => camera(i, &s, &st),
            Source::Monitor(i) => Monitor::from_index(i).map_err(|e| e.to_string()).and_then(|m| screen(m, s, st.clone(), q)),
            Source::Window(w) => screen(Window::from_raw_hwnd(w as *mut _), s, st.clone(), q),
        };
        if let Err(e) = done {
            h.warn(format!("Capture vidéo : {e}"));
        }
        // La source a disparu (fenêtre fermée, caméra débranchée).
        if !st.swap(true, Relaxed) {
            let _ = ended.send(Ctl::SourceEnded);
        }
        h.frames.lock().unwrap().remove(&key);
    });
    // Convertir pendant que l'image d'avant s'encode : les deux à la suite dépasseraient 1/60 s.
    let ready: Arc<Mutex<Option<YUVBuffer>>> = Default::default();
    let (st, next) = (stop.clone(), ready.clone());
    std::thread::spawn(move || {
        while !st.load(Relaxed) {
            let raw = slot.lock().unwrap().take();
            let Some(raw) = raw else {
                std::thread::sleep(Duration::from_millis(2));
                continue;
            };
            let (w, h) = fit(raw.w, raw.h, q.height);
            let yuv = to_i420(&raw, w, h);
            *next.lock().unwrap() = Some(yuv);
        }
    });
    let st = stop.clone();
    std::thread::spawn(move || {
        if let Err(e) = encode_loop(&hub, (q, bitrate), key, &ready, &st, &force_key, out) {
            hub.warn(format!("Encodage vidéo : {e}"));
        }
    });
    Capture(stop)
}

fn encode_loop(
    hub: &Hub,
    (q, bitrate): (Quality, u32),
    key: Key,
    ready: &Mutex<Option<YUVBuffer>>,
    stop: &AtomicBool,
    force_key: &AtomicBool,
    out: UnboundedSender<Ctl>,
) -> Result<(), String> {
    let mut enc = encoder(bitrate, q.fps)?;
    let period = Duration::from_micros(1_000_000 / q.fps as u64);
    let (mut last, mut size, mut sent, mut count) = (None, (0, 0), Instant::now(), 0u32);
    let mut next = Instant::now();
    while !stop.load(Relaxed) {
        next = (next + period).max(Instant::now());
        std::thread::sleep(next - Instant::now());
        let new = ready.lock().unwrap().take();
        let fresh = new.is_some();
        if let Some(yuv) = new {
            let (w, h) = yuv.dimensions();
            if (w, h) != size {
                size = (w, h);
                let _ = out.send(Ctl::VideoOn { w, h, bitrate, fps: q.fps });
                force_key.store(true, Relaxed);
            }
            last = Some(yuv);
        }
        let Some(yuv) = &last else { continue };
        let wants_key = force_key.swap(false, Relaxed);
        // Écran immobile : inutile d'envoyer 30 fois la même image.
        if !fresh && !wants_key && sent.elapsed() < Duration::from_millis(500) {
            continue;
        }
        if wants_key {
            enc.force_intra_frame();
        }
        let data = enc.encode(yuv).map_err(|e| e.to_string())?.to_vec();
        sent = Instant::now();
        if !data.is_empty() && out.send(Ctl::Video(data)).is_err() {
            return Ok(());
        }
        if fresh && count % (q.fps / 10).max(1) == 0 && !stop.load(Relaxed) {
            hub.show(key, to_rgba(yuv));
        }
        count = count.wrapping_add(1);
    }
    Ok(())
}

struct Screen {
    slot: Slot,
    stop: Arc<AtomicBool>,
    last: Instant,
    gap: Duration,
}
impl GraphicsCaptureApiHandler for Screen {
    type Flags = (Slot, Arc<AtomicBool>, u32);
    type Error = String;

    fn new(ctx: Context<Self::Flags>) -> Result<Self, String> {
        let (slot, stop, fps) = ctx.flags;
        // Un peu moins qu'une période, pour ne pas sauter une image arrivée en avance.
        let gap = Duration::from_millis(1000 / fps as u64 * 5 / 6);
        Ok(Self { slot, stop, gap, last: Instant::now() - Duration::from_secs(1) })
    }
    fn on_frame_arrived(&mut self, f: &mut WinFrame, control: InternalCaptureControl) -> Result<(), String> {
        if self.stop.load(Relaxed) {
            control.stop();
            return Ok(());
        }
        if self.last.elapsed() < self.gap {
            return Ok(());
        }
        self.last = Instant::now();
        let mut b = f.buffer().map_err(|e| e.to_string())?;
        let (w, h) = (b.width() as usize, b.height() as usize);
        let data = b.as_nopadding_buffer().map_err(|e| e.to_string())?.to_vec();
        if w > 1 && h > 1 && data.len() >= w * h * 4 {
            *self.slot.lock().unwrap() = Some(Raw { w, h, bpp: 4, red: 2, data });
        }
        Ok(())
    }
}

/// Windows garde le cadre tant que l'application n'a pas demandé cet accès.
fn borderless_allowed() -> bool {
    use windows::{
        Graphics::Capture::{GraphicsCaptureAccess, GraphicsCaptureAccessKind},
        Security::Authorization::AppCapabilityAccess::AppCapabilityAccessStatus,
    };
    let status = GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless).and_then(|r| r.get());
    crate::journal::log(&format!("capture sans bordure : {status:?}"));
    #[cfg(test)]
    println!("capture sans bordure : {status:?}");
    status.is_ok_and(|s| s == AppCapabilityAccessStatus::Allowed)
}

fn screen<T>(item: T, slot: Slot, stop: Arc<AtomicBool>, q: Quality) -> Result<(), String>
where
    T: TryIntoCaptureItemWithType + Send + 'static,
{
    // Windows entoure sinon l'écran d'un cadre coloré ; Windows 10 ne permet pas toujours de l'ôter.
    let border = match GraphicsCaptureApi::is_border_settings_supported() {
        Ok(true) if borderless_allowed() => DrawBorderSettings::WithoutBorder,
        _ => DrawBorderSettings::Default,
    };
    let cursor = if q.cursor { CursorCaptureSettings::WithCursor } else { CursorCaptureSettings::WithoutCursor };
    let control = Screen::start_free_threaded(Settings::new(
        item,
        cursor,
        border,
        SecondaryWindowSettings::Default,
        MinimumUpdateIntervalSettings::Default,
        DirtyRegionSettings::Default,
        ColorFormat::Bgra8,
        (slot, stop.clone(), q.fps),
    ))
    .map_err(|e| e.to_string())?;
    // Un écran immobile n'envoie plus d'image : l'arrêt se surveille donc ici.
    while !stop.load(Relaxed) && !control.is_finished() {
        std::thread::sleep(Duration::from_millis(50));
    }
    control.stop().map_err(|e| e.to_string())
}

fn camera(index: u32, slot: &Slot, stop: &AtomicBool) -> Result<(), String> {
    const FORMATS: &[FrameFormat] =
        &[FrameFormat::NV12, FrameFormat::YUYV, FrameFormat::MJPEG];
    let wanted = CameraFormat::new(Resolution::new(1280, 720), FrameFormat::MJPEG, FPS);
    let attempts = [
        RequestedFormatType::Closest(wanted),
        RequestedFormatType::HighestFrameRate(FPS),
        RequestedFormatType::None,
    ];
    let mut err = String::from("caméra introuvable");
    let opened = attempts.into_iter().find_map(|t| {
        let mut c = nokhwa::Camera::new(CameraIndex::Index(index), RequestedFormat::with_formats(t, FORMATS))
            .map_err(|e| err = e.to_string())
            .ok()?;
        c.open_stream().map_err(|e| err = e.to_string()).ok()?;
        Some(c)
    });
    let mut cam = opened.ok_or(err)?;
    let mut failures = 0;
    while !stop.load(Relaxed) {
        let buf = match cam.frame() {
            Ok(b) => b,
            Err(e) if failures > 30 => return Err(e.to_string()),
            Err(_) => {
                failures += 1;
                std::thread::sleep(Duration::from_millis(30));
                continue;
            }
        };
        failures = 0;
        let r = buf.resolution();
        let (w, h) = (r.width() as usize, r.height() as usize);
        if let Some(raw) = camera_rgb(buf.source_frame_format(), buf.buffer(), w, h) {
            *slot.lock().unwrap() = Some(raw);
        }
    }
    let _ = cam.stop_stream();
    Ok(())
}

fn camera_rgb(format: FrameFormat, data: &[u8], w: usize, h: usize) -> Option<Raw> {
    if format == FrameFormat::MJPEG {
        let img = image::load_from_memory_with_format(data, image::ImageFormat::Jpeg).ok()?.into_rgb8();
        let (w, h) = (img.width() as usize, img.height() as usize);
        return Some(Raw { w, h, bpp: 3, red: 0, data: img.into_raw() });
    }
    let nv12 = format == FrameFormat::NV12;
    if data.len() < if nv12 { w * h * 3 / 2 } else { w * h * 2 } {
        return None;
    }
    let mut rgb = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            let (l, u, v) = if nv12 {
                let c = w * h + y / 2 * w + (x & !1);
                (data[y * w + x], data[c], data[c + 1])
            } else {
                let c = (y * w + (x & !1)) * 2;
                (data[(y * w + x) * 2], data[c + 1], data[c + 3])
            };
            let (c, d, e) = (298 * (l as i32 - 16), u as i32 - 128, v as i32 - 128);
            let px = |v: i32| ((v + 128) >> 8).clamp(0, 255) as u8;
            rgb.extend([px(c + 409 * e), px(c - 100 * d - 208 * e), px(c + 516 * d)]);
        }
    }
    Some(Raw { w, h, bpp: 3, red: 0, data: rgb })
}

/// Décode les images d'une personne sur un thread à part.
pub fn decode_thread(hub: Arc<Hub>, key: Key, need_key: Arc<AtomicBool>) -> mpsc::Sender<Vec<u8>> {
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let Ok(mut dec) = Decoder::new() else { return hub.warn("Décodeur vidéo indisponible".into()) };
        while let Ok(data) = rx.recv() {
            match dec.decode(&data) {
                Ok(Some(yuv)) => {
                    let (w, h) = yuv.dimensions();
                    let mut rgba = vec![0; w * h * 4];
                    yuv.write_rgba8(&mut rgba);
                    hub.show(key, Frame { w, h, rgba, serial: 0 });
                }
                Ok(None) => {}
                Err(_) => need_key.store(true, Relaxed),
            }
        }
        hub.frames.lock().unwrap().remove(&key);
    });
    tx
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Moitié gauche rouge, moitié droite bleue, en BGRA.
    pub fn picture(w: usize, h: usize) -> Raw {
        let px = |i: usize| if i % w < w / 2 { [0, 0, 220, 255] } else { [220, 0, 0, 255] };
        Raw { w, h, bpp: 4, red: 2, data: (0..w * h).flat_map(px).collect() }
    }
    pub fn check(f: &Frame) {
        let at = |x: usize| &f.rgba[(f.h / 2 * f.w + x) * 4..][..3];
        let (l, r) = (at(f.w / 4), at(f.w * 3 / 4));
        assert!(l[0] > 180 && l[2] < 60 && r[2] > 180 && r[0] < 60, "{l:?} {r:?}");
    }

    #[test]
    fn colors_survive_scaling_and_h264() {
        let raw = picture(1920, 1080);
        let (w, h) = fit(1920, 1080, 720);
        assert_eq!((w, h), (1280, 720));
        let yuv = to_i420(&raw, w, h);
        check(&to_rgba(&yuv));
        let data = encoder(4_000_000, 30).unwrap().encode(&yuv).unwrap().to_vec();
        assert!(super::super::rtp::has_keyframe(&data));
        let mut dec = Decoder::new().unwrap();
        let img = dec.decode(&data).unwrap().unwrap();
        let mut rgba = vec![0; w * h * 4];
        img.write_rgba8(&mut rgba);
        check(&Frame { w, h, rgba, serial: 0 });
        assert_eq!(fit(601, 999, 720).0 % 2, 0);
        assert_eq!((fit(2560, 1440, 1080), fit(800, 600, 1080)), ((1920, 1080), (800, 600)));
        let q = Quality { height: 1080, fps: 60, cursor: false, sound: true, mode: Mode::Custom };
        assert_eq!(q.capped((720, 30)), Quality { height: 720, fps: 30, ..q });
        assert_eq!(Quality { mode: Mode::Game, ..q }.capped((1440, 60)).height, 1080);
        assert_eq!(Quality { mode: Mode::Text, ..q }.capped((1440, 60)), Quality { height: 1440, fps: 15, mode: Mode::Text, ..q });
        assert!(q.bitrate() > Quality::default().bitrate() && q.bitrate() < 12_000_000);
    }
}
