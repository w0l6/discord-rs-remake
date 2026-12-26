//! Couleurs, icônes et petits éléments dessinés à la main.
use super::*;
use egui::{epaint::text::TextWrapping, text::LayoutJob, Align2, FontId, Galley, Painter, Rect, Response, Sense};
use std::cell::Cell;

#[derive(Clone, Copy)]
pub struct Palette {
    pub rail: Color32,
    pub side: Color32,
    pub main: Color32,
    pub field: Color32,
    pub foot: Color32,
    pub card: Color32,
    pub line: Color32,
    pub hover: Color32,
    pub select: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub strong: Color32,
    pub light: bool,
}
const fn c(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}
#[rustfmt::skip]
const DARK: Palette = Palette {
    rail: c(0x121214), side: c(0x121214), main: c(0x1a1a1e), field: c(0x222327), foot: c(0x202024), card: c(0x242429),
    line: c(0x28282d), hover: c(0x1d1d21), select: c(0x2c2c31), text: c(0xdfe0e2), muted: c(0x94959c),
    strong: c(0xfbfbfb), light: false,
};
#[rustfmt::skip]
const ASH: Palette = Palette {
    rail: c(0x2c2d32), side: c(0x2c2d32), main: c(0x323339), field: c(0x383a40), foot: c(0x36373d), card: c(0x3d3e45),
    line: c(0x3e3f45), hover: c(0x36373c), select: c(0x44454c), text: c(0xe3e3e6), muted: c(0xa5a6ad),
    strong: c(0xfbfbfb), light: false,
};
#[rustfmt::skip]
const ONYX: Palette = Palette {
    rail: c(0x000000), side: c(0x000000), main: c(0x070709), field: c(0x131416), foot: c(0x101012), card: c(0x18181b),
    line: c(0x1d1d20), hover: c(0x121215), select: c(0x222226), text: c(0xd8d9db), muted: c(0x85868e),
    strong: c(0xfbfbfb), light: false,
};
#[rustfmt::skip]
const LIGHT: Palette = Palette {
    rail: c(0xf3f3f4), side: c(0xf3f3f4), main: c(0xfbfbfb), field: c(0xffffff), foot: c(0xffffff), card: c(0xffffff),
    line: c(0xdfdfe2), hover: c(0xe9e9ec), select: c(0xdcdce0), text: c(0x323339), muted: c(0x60616a),
    strong: c(0x060607), light: true,
};

pub const ACCENT: Color32 = c(0x5865f2);
pub const RED: Color32 = c(0xe5484d);
pub const GREEN: Color32 = c(0x23a55a);
pub const YELLOW: Color32 = c(0xf0b232);

thread_local!(static CURRENT: Cell<Palette> = const { Cell::new(DARK) });
pub fn pal() -> Palette {
    CURRENT.get()
}

/// Exécute `f` avec d'autres couleurs.
pub fn with_palette<R>(p: Palette, f: impl FnOnce() -> R) -> R {
    let old = CURRENT.replace(p);
    let r = f();
    CURRENT.set(old);
    r
}
/// Aligne les textes et boutons de `ui` sur les couleurs en cours.
pub fn adopt_palette(ui: &mut Ui) {
    let (p, v) = (pal(), ui.visuals_mut());
    v.widgets.noninteractive.fg_stroke.color = p.text;
    v.widgets.inactive.fg_stroke.color = p.text;
    v.widgets.inactive.weak_bg_fill = p.select;
    v.widgets.hovered.fg_stroke.color = p.strong;
    v.widgets.hovered.weak_bg_fill = p.line;
}
/// Couleurs d'une carte de profil : teintées, claires ou sombres selon le thème choisi par la personne.
pub fn card_palette(theme: Option<u32>) -> Palette {
    let Some(t) = theme.map(c) else { return pal() };
    let light = t.r() as u32 * 3 + t.g() as u32 * 6 + t.b() as u32 > 1280;
    let (base, tone) = if light { (LIGHT, Color32::WHITE) } else { (DARK, Color32::BLACK) };
    let mix = |k: f32| t.lerp_to_gamma(tone, k);
    let ink = if light { Color32::BLACK } else { Color32::WHITE };
    let card = mix(0.6);
    Palette { card, select: card.lerp_to_gamma(ink, 0.09), line: card.lerp_to_gamma(ink, 0.16), muted: card.lerp_to_gamma(ink, 0.65), ..base }
}

/// `n` : thème choisi sur Discord (voir `proto::Settings::theme`).
pub fn set_theme(ctx: &egui::Context, n: u64) {
    let p = match n {
        1 => ASH,
        2 => LIGHT,
        4 => ONYX,
        _ => DARK,
    };
    CURRENT.set(p);
    ctx.all_styles_mut(|s| {
        s.visuals = if p.light { egui::Visuals::light() } else { egui::Visuals::dark() };
        let v = &mut s.visuals;
        v.panel_fill = p.main;
        v.window_fill = p.card;
        v.window_stroke.color = p.line;
        v.extreme_bg_color = p.field;
        v.widgets.noninteractive.fg_stroke.color = p.text;
        v.widgets.noninteractive.bg_stroke.color = p.line;
        for (w, fill) in [
            (&mut v.widgets.inactive, p.select),
            (&mut v.widgets.hovered, p.line),
            (&mut v.widgets.active, p.line),
            (&mut v.widgets.open, p.select),
        ] {
            w.fg_stroke.color = p.text;
            w.weak_bg_fill = fill;
            w.bg_fill = fill;
            w.bg_stroke = egui::Stroke::NONE;
            w.corner_radius = 8.into();
            w.expansion = 0.0;
        }
        v.hyperlink_color = if p.light { c(0x006ce7) } else { c(0x5197ed) };
        v.selection.bg_fill = if p.light { c(0xc7ccfb) } else { c(0x3c45a5) };
        v.selection.stroke.color = p.strong;
    });
}

/// Icônes de la police système de Windows.
pub mod ic {
    pub const MIC: &str = "\u{E720}";
    pub const HEADPHONES: &str = "\u{E7F6}";
    pub const GEAR: &str = "\u{E713}";
    pub const CAMERA: &str = "\u{E714}";
    pub const PHONE: &str = "\u{E717}";
    pub const HANG_UP: &str = "\u{E778}";
    pub const SCREEN: &str = "\u{E7F4}";
    pub const LOCK: &str = "\u{E72E}";
    pub const SPEAKER: &str = "\u{E767}";
    pub const CHAT: &str = "\u{E8BD}";
    pub const DOWN: &str = "\u{E70D}";
    pub const RIGHT: &str = "\u{E76C}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const REPLY: &str = "\u{E97A}";
    pub const PEOPLE: &str = "\u{E716}";
    pub const ADD: &str = "\u{E710}";
    pub const FILE: &str = "\u{E8A5}";
    pub const SMILE: &str = "\u{E76E}";
    pub const EDIT: &str = "\u{E70F}";
    pub const DELETE: &str = "\u{E74D}";
    pub const CLOSE: &str = "\u{E711}";
    pub const FORUM: &str = "\u{E8F2}";
    pub const NEWS: &str = "\u{E789}";
    pub const SEARCH: &str = "\u{E721}";
    pub const CHECK: &str = "\u{E73E}";
    pub const TROPHY: &str = "\u{E734}";
    pub const REFRESH: &str = "\u{E72C}";
    pub const UNBLOCK: &str = "\u{E785}";
}
pub fn icons() -> FontFamily {
    FontFamily::Name("icons".into())
}
pub fn icon(s: &str, size: f32) -> RichText {
    RichText::new(s).family(icons()).size(size)
}
pub fn paint_icon(p: &Painter, at: egui::Pos2, s: &str, size: f32, color: Color32) {
    p.text(at, Align2::CENTER_CENTER, s, FontId::new(size, icons()), color);
}
/// Bouton carré ; `off` le barre en rouge.
pub fn icon_button(ui: &mut Ui, s: &str, color: Color32, off: bool, tip: &str) -> Response {
    let (rect, r) = ui.allocate_exact_size(egui::vec2(32.0, 32.0), Sense::click());
    if r.hovered() {
        ui.painter().rect_filled(rect, 8.0, pal().select);
    }
    let color = if off { RED } else { color };
    paint_icon(ui.painter(), rect.center(), s, 16.0, color);
    if off {
        let d = egui::vec2(8.0, -8.0);
        ui.painter().line_segment([rect.center() - d, rect.center() + d], egui::Stroke::new(2.0, RED));
    }
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tip));
    r.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Une ligne de texte, coupée avec « … » si elle dépasse `width`.
pub fn line(ui: &Ui, s: &str, size: f32, heavy: bool, color: Color32, width: f32) -> Arc<Galley> {
    let family = if heavy { bold() } else { FontFamily::Proportional };
    let mut job = LayoutJob::simple_singleline(s.replace('\n', " "), FontId::new(size, family), color);
    job.wrap = TextWrapping::truncate_at_width(width.max(1.0));
    ui.fonts(|f| f.layout_job(job))
}
/// Dessine `g` centré en hauteur sur `y`.
pub fn put_line(p: &Painter, x: f32, y: f32, g: Arc<Galley>) {
    let at = egui::pos2(x, y - g.size().y / 2.0);
    p.galley(at, g, Color32::PLACEHOLDER);
}

/// Ligne cliquable d'une liste, avec fond arrondi au survol.
pub fn row(ui: &mut Ui, height: f32, selected: bool, name: &str) -> (Rect, Response) {
    let (rect, r) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), Sense::click());
    let rect = rect.shrink2(egui::vec2(8.0, 0.0));
    if selected || r.hovered() {
        ui.painter().rect_filled(rect, 8.0, if selected { pal().select } else { pal().hover });
    }
    r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, selected, name));
    (rect, r.on_hover_cursor(egui::CursorIcon::PointingHand))
}

/// Pastille rouge du nombre de mentions, calée à droite sur `right`. Renvoie sa largeur.
pub fn count(p: &Painter, right: egui::Pos2, n: u64, border: Option<Color32>) -> f32 {
    let s = if n > 99 { "99+".into() } else { n.to_string() };
    let g = p.layout_no_wrap(s, FontId::new(11.5, bold()), Color32::WHITE);
    let w = (g.size().x + 9.0).max(16.0);
    let rect = Rect::from_min_size(right - egui::vec2(w, 8.0), egui::vec2(w, 16.0));
    if let Some(b) = border {
        p.rect_filled(rect.expand(3.0), 11.0, b);
    }
    p.rect_filled(rect, 8.0, RED);
    p.galley(rect.center() - g.size() / 2.0, g, Color32::WHITE);
    w
}

/// Pastille de statut, détourée avec la couleur de fond `back`.
pub fn status_dot(p: &Painter, at: egui::Pos2, r: f32, status: &str, back: Color32) {
    p.circle_filled(at, r * 1.6, back);
    match status {
        "online" => {
            p.circle_filled(at, r, GREEN);
        }
        "idle" => {
            p.circle_filled(at, r, YELLOW);
            p.circle_filled(at - egui::vec2(r, r) * 0.45, r * 0.72, back);
        }
        "dnd" => {
            p.circle_filled(at, r, RED);
            p.rect_filled(Rect::from_center_size(at, egui::vec2(r * 1.2, r * 0.45)), r * 0.2, back);
        }
        _ => {
            p.circle_stroke(at, r * 0.72, egui::Stroke::new(r * 0.56, c(0x82838b)));
        }
    }
}
pub fn status_name(s: &str) -> &'static str {
    match s {
        "online" => "En ligne",
        "idle" => "Absent",
        "dnd" => "Ne pas déranger",
        "invisible" => "Invisible",
        _ => "Hors ligne",
    }
}

pub fn paint_avatar(ui: &Ui, rect: Rect, u: &User) {
    egui::Image::new(u.avatar_url())
        .corner_radius((rect.width() / 2.0) as u8)
        .show_loading_spinner(false)
        .paint_at(ui, rect);
}
pub fn paint_avatar_status(ui: &Ui, rect: Rect, u: &User, status: &str, back: Color32) {
    paint_avatar(ui, rect, u);
    let r = rect.width() * 0.15;
    status_dot(ui.painter(), rect.right_bottom() - egui::vec2(r, r), r, status, back);
}

pub fn heading(ui: &mut Ui, s: &str) {
    ui.add_space(12.0);
    ui.label(RichText::new(s).size(12.5).family(bold()).color(pal().strong));
}

/// Image recadrée au centre pour remplir `rect`, sans l'étirer.
pub fn cover(ui: &Ui, url: String, rect: Rect, radius: egui::CornerRadius) {
    let mut img = egui::Image::new(url).corner_radius(radius).show_loading_spinner(false);
    let Ok(state) = img.load_for_size(ui.ctx(), rect.size()) else { return };
    if let Some(size) = state.size() {
        let k = (rect.width() / size.x).max(rect.height() / size.y);
        img = img.uv(Rect::from_center_size(egui::pos2(0.5, 0.5), rect.size() / (size * k)));
    }
    img.maintain_aspect_ratio(false).paint_at(ui, rect);
}

/// Nom avec étiquette de serveur éventuelle.
pub fn guild_tag(ui: &mut Ui, u: &User) {
    let Some((guild, badge, tag)) = &u.tag else { return };
    egui::Frame::new().fill(pal().select).corner_radius(5).inner_margin(egui::Margin::symmetric(4, 1)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            if !badge.is_empty() {
                let url = format!("https://cdn.discordapp.com/guild-tag-badges/{guild}/{badge}.png?size=32");
                ui.add(egui::Image::new(url).fit_to_exact_size(egui::vec2(13.0, 13.0)).show_loading_spinner(false));
            }
            ui.label(RichText::new(tag).size(12.0).family(bold()));
        });
    });
}

pub fn rgb(n: u32) -> Color32 {
    c(n)
}
/// Couleur de rôle rendue lisible sur le fond actuel.
pub fn readable(n: u32) -> Color32 {
    let k = c(n);
    let lum = (k.r() as u32 * 3 + k.g() as u32 * 6 + k.b() as u32) / 10;
    if pal().light && lum > 170 {
        k.lerp_to_gamma(Color32::BLACK, 0.4)
    } else if !pal().light && lum < 70 {
        k.lerp_to_gamma(Color32::WHITE, 0.4)
    } else {
        k
    }
}
