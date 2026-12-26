//! Aperçus des écrans et des fenêtres proposés au partage.
#[cfg(test)]
use super::video;
use super::video::{Raw, Source};
use eframe::egui;
use std::{
    collections::HashMap,
    ffi::c_void,
    sync::{Arc, Mutex, Weak},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    Graphics::Gdi::*,
    Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS},
    UI::WindowsAndMessaging::*,
};

#[derive(Clone)]
pub struct Thumb {
    pub image: egui::ColorImage,
    pub icon: Option<egui::ColorImage>,
}
/// Rempli petit à petit, par numéro de cible.
pub type Thumbs = Arc<Mutex<HashMap<usize, Thumb>>>;

/// S'arrête dès que plus personne ne garde le résultat.
pub fn load(ctx: egui::Context, all: Vec<Source>) -> Thumbs {
    let out = Thumbs::default();
    let weak: Weak<_> = Arc::downgrade(&out);
    std::thread::spawn(move || {
        for (i, s) in all.iter().enumerate() {
            let shot = shoot(s);
            let Some(out) = weak.upgrade() else { return };
            if let Some(t) = shot {
                out.lock().unwrap().insert(i, t);
                ctx.request_repaint();
            }
        }
    });
    out
}

fn shoot(s: &Source) -> Option<Thumb> {
    const FULL_CONTENT: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(2);
    // SAFETY : les fenêtres fermées entre-temps renvoient une erreur ; `paint` borne le dessin à son image.
    unsafe {
        match s {
            Source::Camera(_) => None,
            Source::Monitor(n) => {
                let m = windows_capture::monitor::Monitor::from_index(*n).ok()?;
                let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
                GetMonitorInfoW(HMONITOR(m.as_raw_hmonitor()), &mut info).ok().ok()?;
                let r = info.rcMonitor;
                let (w, h) = (r.right - r.left, r.bottom - r.top);
                let raw = paint(w, h, |dc| {
                    let screen = GetDC(None);
                    let ok = BitBlt(dc, 0, 0, w, h, Some(screen), r.left, r.top, SRCCOPY).is_ok();
                    ReleaseDC(None, screen);
                    ok
                })?;
                Some(Thumb { image: small(&raw, 440), icon: None })
            }
            Source::Window(h) => {
                let hwnd = HWND(*h as *mut _);
                let icon = icon(hwnd);
                // Réduite, une fenêtre n'a pas d'image ; figée, elle bloquerait la suite.
                if IsIconic(hwnd).as_bool() || IsHungAppWindow(hwnd).as_bool() {
                    let image = egui::ColorImage::new([1, 1], vec![egui::Color32::TRANSPARENT]);
                    return Some(Thumb { image, icon });
                }
                let mut r = Default::default();
                GetWindowRect(hwnd, &mut r).ok()?;
                let raw = paint(r.right - r.left, r.bottom - r.top, |dc| PrintWindow(hwnd, dc, FULL_CONTENT).as_bool())?;
                Some(Thumb { image: small(&raw, 440), icon })
            }
        }
    }
}

unsafe fn icon(hwnd: HWND) -> Option<egui::ColorImage> {
    let mut found = 0usize;
    for kind in [ICON_BIG, ICON_SMALL2] {
        SendMessageTimeoutW(hwnd, WM_GETICON, WPARAM(kind as usize), LPARAM(0), SMTO_ABORTIFHUNG, 50, Some(&mut found));
        if found != 0 {
            break;
        }
    }
    if found == 0 {
        found = GetClassLongPtrW(hwnd, GCLP_HICON);
    }
    if found == 0 {
        return None;
    }
    let raw = paint(32, 32, |dc| DrawIconEx(dc, 0, 0, HICON(found as *mut _), 32, 32, 0, None, DI_NORMAL).is_ok())?;
    let px = raw.data.chunks_exact(4).map(|p| egui::Color32::from_rgba_premultiplied(p[2], p[1], p[0], p[3]));
    Some(egui::ColorImage::new([32, 32], px.collect()))
}

/// Dessine dans une image en mémoire (BGRA) et la renvoie si le dessin a réussi.
unsafe fn paint(w: i32, h: i32, draw: impl FnOnce(HDC) -> bool) -> Option<Raw> {
    if !(1..=16_000).contains(&w) || !(1..=16_000).contains(&h) {
        return None;
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // de haut en bas
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let dc = CreateCompatibleDC(None);
    let mut bits: *mut c_void = std::ptr::null_mut();
    let bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0);
    let mut out = None;
    if let Ok(bitmap) = bitmap {
        let old = SelectObject(dc, bitmap.into());
        let ok = draw(dc);
        let _ = GdiFlush();
        if ok && !bits.is_null() {
            let (w, h) = (w as usize, h as usize);
            let data = std::slice::from_raw_parts(bits as *const u8, w * h * 4).to_vec();
            out = Some(Raw { w, h, bpp: 4, red: 2, data });
        }
        SelectObject(dc, old);
        let _ = DeleteObject(bitmap.into());
    }
    let _ = DeleteDC(dc);
    out
}

/// Réduit par moyenne de blocs, pour que le texte ne scintille pas.
fn small(raw: &Raw, width: usize) -> egui::ColorImage {
    let k = raw.w.div_ceil(width).max(1);
    let (w, h) = ((raw.w / k).max(1), (raw.h / k).max(1));
    let k = k.min(raw.w).min(raw.h);
    let mut px = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0usize; 3];
            for row in 0..k {
                let at = ((y * k + row).min(raw.h - 1) * raw.w + x * k) * raw.bpp;
                for p in raw.data[at..].chunks_exact(raw.bpp).take(k) {
                    (0..3).for_each(|c| sum[c] += p[c] as usize);
                }
            }
            let [b, g, r] = sum.map(|s| (s / (k * k)) as u8);
            px.push(egui::Color32::from_rgb(r, g, b));
        }
    }
    egui::ColorImage::new([w, h], px)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_keeps_colors() {
        let data = [10u8, 20, 200, 0].repeat(1000 * 500);
        let i = small(&Raw { w: 1000, h: 500, bpp: 4, red: 2, data }, 440);
        assert_eq!(i.size, [333, 166]);
        assert!(i.pixels.iter().all(|p| *p == egui::Color32::from_rgb(200, 20, 10)));
    }

    /// Vrais écrans et fenêtres, sans rien enregistrer. `cargo test -- --ignored`
    #[test]
    #[ignore]
    fn real_thumbs() {
        let (mut ok, mut icons, start) = (0, 0, std::time::Instant::now());
        let all = video::share_targets();
        for (_, s) in &all {
            if let Some(t) = shoot(s) {
                ok += t.image.pixels.iter().any(|p| *p != t.image.pixels[0]) as u32;
                icons += t.icon.is_some() as u32;
            }
        }
        println!("{ok} aperçus et {icons} icônes pour {} cibles en {:?}", all.len(), start.elapsed());
        assert!(ok > 0);
    }
}
