//! Partage d'écran : choix de la source, qualité et son.
use super::{menu::*, *};
use crate::voice::{
    thumbs::{self, Thumb, Thumbs},
    video::{self, Mode, Quality, Source},
};
use egui::{vec2, Rect};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Apps,
    Screens,
    Devices,
}
type Faces = (egui::TextureHandle, Option<egui::TextureHandle>);
pub struct Picker {
    kind: Kind,
    all: Vec<(String, Source)>,
    thumbs: Thumbs,
    faces: HashMap<usize, Faces>,
}
impl Picker {
    pub fn open(ctx: &egui::Context, demo: bool) -> Self {
        // En démo, rien du vrai écran n'est montré.
        let all = if demo { demo_targets() } else { video::share_targets() };
        let thumbs = if demo { demo_thumbs(all.len()) } else { thumbs::load(ctx.clone(), all.iter().map(|t| t.1.clone()).collect()) };
        let all = if demo {
            all
        } else {
            let cams = video::cameras().into_iter().map(|(name, i)| (name, Source::Camera(i)));
            all.into_iter().chain(cams).collect()
        };
        #[cfg(debug_assertions)]
        let kind = if std::env::var("FAULTCORD_VIEW").as_deref() == Ok("ecrans") { Kind::Screens } else { Kind::Apps };
        #[cfg(not(debug_assertions))]
        let kind = Kind::Apps;
        Self { kind, all, thumbs, faces: HashMap::new() }
    }
    fn update(&mut self, ctx: &egui::Context) {
        for (i, t) in self.thumbs.lock().unwrap().drain() {
            let load = |img, what: &str| ctx.load_texture(format!("apercu-{what}-{i}"), img, egui::TextureOptions::LINEAR);
            self.faces.insert(i, (load(t.image, "image"), t.icon.map(|i| load(i, "icone"))));
        }
    }
}

fn mode_name(m: Mode) -> &'static str {
    match m {
        Mode::Game => "Jeux",
        Mode::Text => "Présentation",
        Mode::Custom => "Personnalisé",
    }
}

impl App {
    fn share_quality(&self) -> Quality {
        let guild = self.call.as_ref().map_or(0, |c| c.guild);
        self.hub.config.lock().unwrap().share.capped(self.store.share_limit(guild))
    }

    pub(super) fn share_window(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some(mut p) = self.call_ui.picker.take() else { return };
        p.update(ctx);
        let mut chosen = None;
        let modal = egui::Modal::new("partage".into())
            .frame(egui::Frame::new().fill(pal().card).stroke((1.0, pal().line)).corner_radius(12).inner_margin(16))
            .show(ctx, |ui| {
                let size = (ctx.screen_rect().size() - vec2(80.0, 90.0)).min(vec2(820.0, 640.0)).max(vec2(300.0, 260.0));
                ui.set_width(size.x);
                self.share_tabs(ui, &mut p.kind);
                ui.add_space(12.0);
                let height = size.y - 130.0;
                egui::ScrollArea::vertical().id_salt(p.kind as u8).max_height(height).min_scrolled_height(height).auto_shrink([false, false]).show(
                    ui,
                    |ui| chosen = targets(ui, &p),
                );
                ui.separator();
                self.share_footer(ui, actions);
            });
        if let Some((name, source)) = chosen {
            let q = self.share_quality();
            self.hub.config.lock().unwrap().share = q;
            self.call_ui.shared = name;
            actions.push(Action::Voice(VoiceCmd::Share(Some(source))));
        } else if !modal.should_close() {
            self.call_ui.picker = Some(p);
        }
    }

    fn share_tabs(&self, ui: &mut Ui, kind: &mut Kind) {
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), egui::Sense::hover());
        ui.painter().rect_filled(bar, 8.0, pal().rail);
        let inner = bar.shrink(4.0);
        let w = inner.width() / 3.0;
        for (i, (k, glyph, name)) in
            [(Kind::Apps, "\u{E737}", "Applications"), (Kind::Screens, ic::SCREEN, "Écran entier"), (Kind::Devices, ic::CAMERA, "Appareils")]
                .into_iter()
                .enumerate()
        {
            let rect = Rect::from_min_size(inner.min + vec2(i as f32 * w, 0.0), vec2(w, inner.height()));
            let r = ui.interact(rect, ui.id().with(name), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            let on = *kind == k;
            if on || r.hovered() {
                ui.painter().rect_filled(rect, 6.0, if on { pal().select } else { pal().hover });
            }
            let color = if on { pal().strong } else { pal().muted };
            let g = line(ui, name, 14.5, on, color, w - 40.0);
            let left = rect.center().x - g.size().x / 2.0 + 12.0;
            paint_icon(ui.painter(), egui::pos2(left - 16.0, rect.center().y), glyph, 15.0, color);
            put_line(ui.painter(), left, rect.center().y, g);
            r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, on, name));
            if r.clicked() {
                *kind = k;
            }
        }
    }

    /// Mode choisi, et roue dentée pour le changer.
    fn share_footer(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let q = self.share_quality();
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new(mode_name(q.mode)).size(16.0).family(bold()).color(pal().strong));
                let sound = if q.sound { "Avec le son" } else { "Sans le son" };
                let text = format!("{}p, {} images par seconde. {sound}.", q.height, q.fps);
                ui.label(RichText::new(text).size(13.0).color(if q.sound { pal().muted } else { RED }));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let r = icon_button(ui, ic::GEAR, pal().strong, false, "Qualité et son");
                egui::Popup::menu(&r).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                    ui.set_width(270.0);
                    self.share_options(ui, actions);
                });
            });
        });
    }

    /// Mode, son et curseur ; s'applique tout de suite à un partage en cours.
    pub(super) fn share_options(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let guild = self.call.as_ref().map_or(0, |c| c.guild);
        let limit = self.store.share_limit(guild);
        let before = self.share_quality();
        let mut q = before;
        ui.label(RichText::new("Mode du partage").size(13.0).color(pal().muted));
        for (m, what) in [(Mode::Game, "Image plus fluide"), (Mode::Text, "Texte plus net"), (Mode::Custom, "Tes propres réglages")] {
            let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), egui::Sense::click());
            if q.mode == m || r.hovered() {
                ui.painter().rect_filled(rect, 8.0, if q.mode == m { pal().select } else { pal().hover });
            }
            let shown = Quality { mode: m, ..q }.capped(limit);
            let detail = if m == Mode::Custom { what.to_owned() } else { format!("{what} ({}p, {} i/s)", shown.height, shown.fps) };
            put_line(ui.painter(), rect.left() + 10.0, rect.top() + 13.0, line(ui, mode_name(m), 14.5, true, pal().strong, 200.0));
            put_line(ui.painter(), rect.left() + 10.0, rect.top() + 30.0, line(ui, &detail, 12.0, false, pal().muted, rect.width() - 46.0));
            let at = rect.right_center() - vec2(18.0, 0.0);
            ui.painter().circle_stroke(at, 8.0, (1.5, if q.mode == m { ACCENT } else { pal().muted }));
            if q.mode == m {
                ui.painter().circle_filled(at, 5.0, ACCENT);
            }
            r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, q.mode == m, mode_name(m)));
            if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                q.mode = m;
            }
        }
        if q.mode == Mode::Custom {
            let locked = "Demande Nitro, ou un serveur assez boosté";
            let small = vec2(48.0, 28.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for h in [480, 720, 1080, 1440] {
                    let b = egui::Button::new(RichText::new(format!("{h}p")).size(13.0)).selected(q.height == h).min_size(small);
                    if ui.add_enabled(h <= limit.0, b).on_disabled_hover_text(locked).clicked() {
                        q.height = h;
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for f in [15, 30, 60] {
                    let b = egui::Button::new(RichText::new(format!("{f} i/s")).size(13.0)).selected(q.fps == f).min_size(small);
                    if ui.add_enabled(f <= limit.1, b).on_disabled_hover_text(locked).clicked() {
                        q.fps = f;
                    }
                }
            });
        }
        ui.separator();
        if tick(ui, "Partager le son", q.sound) {
            q.sound ^= true;
        }
        if tick(ui, "Montrer la souris", q.cursor) {
            q.cursor ^= true;
        }
        let q = q.capped(limit);
        if q == before {
            return;
        }
        self.hub.config.lock().unwrap().share = q;
        actions.push(Action::SaveVoice);
        if self.call.as_ref().is_some_and(|c| c.sharing) {
            // Couper le son ne doit pas interrompre l'image.
            let same = (q.height, q.fps, q.cursor) == (before.height, before.fps, before.cursor);
            actions.push(Action::Voice(if same { VoiceCmd::ShareSound } else { VoiceCmd::ShareQuality }));
        }
    }

    /// Menu de notre partage en cours.
    pub(super) fn share_items(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        if danger(ui, "Arrêter le partage") {
            actions.push(Action::Voice(VoiceCmd::Share(None)));
        }
        if item(ui, "Partager autre chose") {
            actions.push(Action::PickShare);
        }
        ui.separator();
        self.share_options(ui, actions);
    }

    /// Ce que l'on partage, au-dessus de l'appel.
    pub(super) fn share_bar(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let q = self.share_quality();
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width() - 40.0, 36.0), egui::Sense::hover());
            let face = Rect::from_min_size(rect.min + vec2(0.0, 2.0), vec2(32.0, 32.0));
            ui.painter().rect_filled(face, 8.0, GREEN);
            paint_icon(ui.painter(), face.center(), ic::SCREEN, 16.0, Color32::WHITE);
            let (x, w) = (face.right() + 8.0, rect.width() - 40.0);
            let name = if self.call_ui.shared.is_empty() { "Partage en cours" } else { &self.call_ui.shared };
            put_line(ui.painter(), x, rect.top() + 10.0, line(ui, name, 14.0, true, pal().strong, w));
            let detail = format!("{}p {} i/s{}", q.height, q.fps, if q.sound { "" } else { ", sans le son" });
            put_line(ui.painter(), x, rect.top() + 27.0, line(ui, &detail, 12.0, false, pal().muted, w));
            if icon_button(ui, ic::CLOSE, RED, false, "Arrêter le partage").clicked() {
                actions.push(Action::Voice(VoiceCmd::Share(None)));
            }
        });
        ui.separator();
    }
}

/// Grille des sources de cet onglet ; renvoie celle qui est cliquée.
fn targets(ui: &mut Ui, p: &Picker) -> Option<(String, Source)> {
    let wanted = |s: &Source| match s {
        Source::Window(_) => Kind::Apps,
        Source::Monitor(_) => Kind::Screens,
        Source::Camera(_) => Kind::Devices,
    };
    let all: Vec<_> = p.all.iter().enumerate().filter(|(_, t)| wanted(&t.1) == p.kind).collect();
    if all.is_empty() {
        ui.add_space(80.0);
        ui.vertical_centered(|ui| ui.label(RichText::new("Rien à partager ici.").color(pal().muted)));
        return None;
    }
    let mut chosen = None;
    let gap = 14.0;
    let w = ((ui.available_width() - gap - 12.0) / 2.0).floor();
    ui.spacing_mut().item_spacing = vec2(gap, gap);
    for pair in all.chunks(2) {
        ui.horizontal(|ui| {
            for (i, (name, source)) in pair {
                let glyph = match source {
                    Source::Window(_) => "\u{E737}",
                    Source::Monitor(_) => ic::SCREEN,
                    Source::Camera(_) => ic::CAMERA,
                };
                let (rect, r) = ui.allocate_exact_size(vec2(w, w * 9.0 / 16.0 + 30.0), egui::Sense::click());
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                let screen = Rect::from_min_size(rect.min, vec2(w, w * 9.0 / 16.0));
                ui.painter().rect_filled(screen, 8.0, Color32::BLACK);
                let face = p.faces.get(i);
                match face.map(|f| &f.0).filter(|t| t.size()[0] > 1) {
                    Some(t) => {
                        let s = t.size_vec2();
                        let fit = s * (screen.width() / s.x).min(screen.height() / s.y);
                        egui::Image::new(t).corner_radius(8).paint_at(ui, Rect::from_center_size(screen.center(), fit));
                    }
                    None => paint_icon(ui.painter(), screen.center(), glyph, 34.0, Color32::GRAY),
                }
                if r.hovered() {
                    ui.painter().rect_stroke(screen, 8.0, (2.0, ACCENT), egui::StrokeKind::Inside);
                }
                let y = rect.bottom() - 13.0;
                let small = Rect::from_center_size(egui::pos2(rect.left() + 10.0, y), vec2(18.0, 18.0));
                match face.and_then(|f| f.1.as_ref()) {
                    Some(t) => egui::Image::new(t).paint_at(ui, small),
                    None => paint_icon(ui.painter(), small.center(), glyph, 14.0, pal().muted),
                }
                put_line(ui.painter(), rect.left() + 26.0, y, line(ui, name, 14.0, true, pal().text, w - 30.0));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name));
                if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    chosen = Some((name.clone(), source.clone()));
                }
            }
        });
    }
    chosen
}

fn demo_targets() -> Vec<(String, Source)> {
    let app = |n: &str, i| (n.to_owned(), Source::Window(i));
    vec![
        app("Navigateur", 1),
        app("Éditeur de code", 2),
        app("Jeu en plein écran", 3),
        ("Écran 1".into(), Source::Monitor(1)),
        ("Écran 2".into(), Source::Monitor(2)),
        ("Webcam".into(), Source::Camera(0)),
    ]
}
fn demo_thumbs(n: usize) -> Thumbs {
    let image = |i: usize| {
        let px = (0..64 * 36).map(|p| Color32::from_rgb((p % 64 * 3) as u8, (i * 40) as u8, (p / 64 * 6) as u8)).collect();
        Thumb { image: egui::ColorImage::new([64, 36], px), icon: None }
    };
    Arc::new(std::sync::Mutex::new((0..n - 1).map(|i| (i, image(i))).collect()))
}
