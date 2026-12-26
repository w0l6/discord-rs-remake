//! Tout ce qui concerne les appels : barre d'état, tuiles vidéo, réglages.
use super::*;
use crate::{
    store::VoiceState,
    voice::{
        audio,
        video::{self, Source},
        Frame, Key,
    },
};
use std::sync::atomic::Ordering::Relaxed;


#[derive(Default)]
pub struct CallUi {
    textures: HashMap<Key, (u64, egui::TextureHandle)>,
    /// Écrans et fenêtres proposés, tant que le choix est ouvert.
    picker: Option<Vec<(String, Source)>>,
    devices: Option<Devices>,
}
struct Devices {
    inputs: Vec<String>,
    outputs: Vec<String>,
    cameras: Vec<(String, u32)>,
}
impl CallUi {
    pub fn open_picker(&mut self) {
        self.picker = Some(video::share_targets());
    }
    /// Texture à jour de ce flux, s'il en existe un.
    fn texture(&mut self, ctx: &egui::Context, hub: &Hub, key: Key) -> Option<egui::TextureHandle> {
        let frames = hub.frames.lock().unwrap();
        let Some(Frame { w, h, rgba, serial }) = frames.get(&key) else {
            self.textures.remove(&key);
            return None;
        };
        let image = || egui::ColorImage::from_rgba_unmultiplied([*w, *h], rgba);
        match self.textures.get_mut(&key) {
            Some((s, t)) => {
                if s != serial {
                    t.set(image(), egui::TextureOptions::LINEAR);
                    *s = *serial;
                }
                Some(t.clone())
            }
            None => {
                let t = ctx.load_texture(format!("{key:?}"), image(), egui::TextureOptions::LINEAR);
                self.textures.insert(key, (*serial, t.clone()));
                Some(t)
            }
        }
    }
}

struct Tile {
    key: Key,
    user: User,
    /// Partage d'écran que l'on ne regarde pas encore.
    offer: bool,
}

impl App {
    pub(super) fn toggle(&mut self, deafen: bool) {
        let flag = if deafen { &self.hub.deafened } else { &self.hub.muted };
        flag.fetch_xor(true, Relaxed);
        self.send(Cmd::Voice(VoiceCmd::Refresh));
    }

    pub(super) fn mic_buttons(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        for (icon, flag, tip, action) in [
            (ic::MIC, &self.hub.muted, "Couper le micro", Action::Mute),
            (ic::HEADPHONES, &self.hub.deafened, "Couper le son", Action::Deafen),
        ] {
            if icon_button(ui, icon, pal().text, flag.load(Relaxed), tip).clicked() {
                actions.push(action);
            }
        }
    }

    /// État de l'appel en cours, au-dessus de notre pseudo.
    pub(super) fn call_bar(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let Some(c) = &self.call else { return };
        let name = self.store.channels.get(&c.channel).map_or("Appel", |c| &c.name);
        let (state, color) = match (c.connected, c.private) {
            (false, _) => ("Connexion…", YELLOW),
            (true, true) => ("Connecté, chiffré", GREEN),
            (true, false) => ("Connecté", GREEN),
        };
        ui.label(RichText::new(state).family(bold()).color(color));
        let link = egui::Label::new(RichText::new(name).size(13.0).color(pal().muted)).truncate().sense(egui::Sense::click());
        if ui.add(link).clicked() {
            actions.push(Action::Guild(c.guild));
            actions.push(Action::Open(c.channel));
        }
        ui.horizontal(|ui| {
            let on = |b: bool| if b { GREEN } else { pal().text };
            if icon_button(ui, ic::CAMERA, on(c.camera), false, "Caméra").clicked() {
                let camera = Source::Camera(self.hub.config.lock().unwrap().camera);
                actions.push(Action::Voice(VoiceCmd::Camera((!c.camera).then_some(camera))));
            }
            let tip = if c.sharing { "Réglages du partage" } else { "Partager mon écran" };
            if icon_button(ui, ic::SCREEN, on(c.sharing), false, tip).clicked() {
                actions.push(Action::PickShare);
            }
            if icon_button(ui, ic::HANG_UP, RED, false, "Raccrocher").clicked() {
                actions.push(Action::Voice(VoiceCmd::Leave));
            }
        });
        ui.separator();
    }

    pub(super) fn voice_members(&self, ui: &mut Ui, channel: Id, actions: &mut Vec<Action>) {
        for (u, v) in self.store.in_voice(channel) {
            // Toute la ligne ouvre le profil : photo, pseudo, icônes et LIVE.
            let (rect, r) = row(ui, 32.0, false, u.display());
            let face = egui::Rect::from_center_size(rect.left_center() + egui::vec2(44.0, 0.0), egui::vec2(24.0, 24.0));
            paint_avatar(ui, face, &u);
            let talking = self.hub.is_talking(u.id);
            if talking {
                ui.painter().circle_stroke(face.center(), 13.0, egui::Stroke::new(2.0, GREEN));
            }
            let (mut right, y) = (rect.right() - 8.0, rect.center().y);
            if v.stream {
                let tag = egui::Rect::from_min_size(egui::pos2(right - 34.0, y - 8.0), egui::vec2(34.0, 16.0));
                ui.painter().rect_filled(tag, 8.0, RED);
                let font = egui::FontId::new(10.5, bold());
                ui.painter().text(tag.center(), egui::Align2::CENTER_CENTER, "LIVE", font, Color32::WHITE);
                right -= 40.0;
            }
            for m in marks(v) {
                paint_icon(ui.painter(), egui::pos2(right - 8.0, y), m, 13.0, pal().muted);
                right -= 20.0;
            }
            let (name, _) = self.store.look(v.guild, &u);
            let color = if talking || r.hovered() { pal().strong } else { pal().muted };
            let x = rect.left() + 64.0;
            put_line(ui.painter(), x, y, line(ui, &name, 14.0, false, color, right - x - 4.0));
            if r.clicked() {
                actions.push(Action::Profile(u));
            }
        }
    }

    pub(super) fn call_grid(&mut self, ui: &mut Ui, c: &Channel, actions: &mut Vec<Action>) {
        let view = self.call.clone().filter(|v| v.channel == c.id);
        let people = self.store.in_voice(c.id);
        if view.is_none() || people.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.4);
                let text = if view.is_some() { "Connexion à l'appel…" } else { "Tu n'es pas dans ce salon vocal." };
                ui.label(RichText::new(text).size(17.0).color(pal().muted));
                if view.is_none() && ui.button("Rejoindre").clicked() {
                    actions.push(Action::Open(c.id));
                }
            });
            return;
        }
        let watching = view.map(|v| v.watching).unwrap_or_default();
        let me = self.store.me.id;
        let mut tiles = vec![];
        for (user, v) in people {
            let (stream, id) = (v.stream || (user.id == me && self.call.as_ref().is_some_and(|c| c.sharing)), user.id);
            tiles.push(Tile { key: Key { stream: false, user: id }, user: user.clone(), offer: false });
            if stream {
                let offer = id != me && !watching.contains(&id);
                tiles.push(Tile { key: Key { stream: true, user: id }, user, offer });
            }
        }
        let area = ui.available_size();
        let gap = 10.0;
        // Nombre de colonnes qui donne les plus grandes tuiles 16:9.
        let size = |cols: usize| {
            let rows = tiles.len().div_ceil(cols);
            let w = (area.x - gap * (cols - 1) as f32) / cols as f32;
            let h = (area.y - gap * (rows - 1) as f32) / rows as f32;
            w.min(h * 16.0 / 9.0).max(60.0)
        };
        let cols = (1..=tiles.len()).max_by(|a, b| size(*a).total_cmp(&size(*b))).unwrap_or(1);
        let tile = egui::vec2(size(cols), size(cols) * 9.0 / 16.0);
        let rows = tiles.len().div_ceil(cols);
        let origin = ui.min_rect().min;
        let top = (area.y - rows as f32 * (tile.y + gap) + gap).max(0.0) / 2.0;
        for (i, t) in tiles.iter().enumerate() {
            let in_row = cols.min(tiles.len() - i / cols * cols);
            let left = (area.x - in_row as f32 * (tile.x + gap) + gap) / 2.0;
            let at = egui::vec2(left + (i % cols) as f32 * (tile.x + gap), top + (i / cols) as f32 * (tile.y + gap));
            self.tile(ui, egui::Rect::from_min_size(origin + at, tile), t, actions);
        }
    }

    fn tile(&mut self, ui: &mut Ui, rect: egui::Rect, t: &Tile, actions: &mut Vec<Action>) {
        let r = ui.interact(rect, ui.id().with(t.key), egui::Sense::click());
        let texture = self.call_ui.texture(ui.ctx(), &self.hub, t.key);
        let p = ui.painter().clone();
        p.rect_filled(rect, 8.0, if pal().light { pal().select } else { pal().field });
        let mine = t.user.id == self.store.me.id;
        if let Some(tex) = texture {
            let s = tex.size_vec2();
            let fit = s * (rect.width() / s.x).min(rect.height() / s.y);
            egui::Image::new(&tex)
                .corner_radius(8)
                .paint_at(ui, egui::Rect::from_center_size(rect.center(), fit));
        } else if t.offer {
            let button = egui::Rect::from_center_size(rect.center(), egui::vec2(170.0_f32.min(rect.width()), 34.0));
            let b = egui::Button::new(RichText::new("Regarder le partage").color(Color32::WHITE)).fill(ACCENT);
            if ui.put(button, b).clicked() {
                actions.push(Action::Voice(VoiceCmd::Watch(t.user.id)));
            }
        } else if t.key.stream {
            p.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Chargement du partage…",
                egui::FontId::proportional(15.0),
                pal().muted,
            );
        } else {
            let d = (rect.height() * 0.45).clamp(24.0, 96.0);
            egui::Image::new(t.user.avatar_url())
                .corner_radius((d / 2.0) as u8)
                .show_loading_spinner(false)
                .paint_at(ui, egui::Rect::from_center_size(rect.center(), egui::vec2(d, d)));
        }
        let what = if t.key.stream { "Écran de " } else { "" };
        let marks = self.store.voice.get(&t.user.id).filter(|_| !t.key.stream).map(marks).unwrap_or_default();
        let label = line(ui, &format!("{what}{}", t.user.display()), 13.0, false, Color32::WHITE, rect.width() - 60.0);
        let at = rect.left_bottom() + egui::vec2(10.0, -label.size().y - 8.0);
        let size = label.size() + egui::vec2(marks.len() as f32 * 18.0, 0.0);
        let back = egui::Rect::from_min_size(at, size).expand2(egui::vec2(6.0, 3.0));
        p.rect_filled(back, 4.0, Color32::from_black_alpha(170));
        for (i, m) in marks.iter().enumerate() {
            let x = at.x + label.size().x + 12.0 + i as f32 * 18.0;
            paint_icon(&p, egui::pos2(x, back.center().y), m, 12.0, Color32::WHITE);
        }
        p.galley(at, label, Color32::WHITE);
        if !t.key.stream && self.hub.is_talking(t.user.id) {
            p.rect_stroke(rect, 8.0, egui::Stroke::new(3.0, GREEN), egui::StrokeKind::Inside);
        }
        if mine {
            return;
        }
        r.context_menu(|ui| {
            ui.label(format!("Volume de {}", t.user.display()));
            let mut cfg = self.hub.config.lock().unwrap();
            let v = cfg.volumes.entry(t.user.id).or_insert(1.0);
            let mut percent = *v * 100.0;
            let slider = ui.add(egui::Slider::new(&mut percent, 0.0..=200.0).suffix(" %").fixed_decimals(0));
            *v = percent / 100.0;
            drop(cfg);
            if slider.drag_stopped() {
                self.save_voice();
            }
            if t.key.stream && !t.offer && ui.button("Ne plus regarder").clicked() {
                actions.push(Action::Voice(VoiceCmd::Unwatch(t.user.id)));
                ui.close();
            }
        });
    }

    fn save_voice(&mut self) {
        let Some(path) = &self.voice_path else { return };
        let saved = self.hub.config.lock().unwrap().save(path);
        if let Err(e) = saved {
            self.fail(format!("Réglages non enregistrés : {e}"));
        }
    }

    /// Appel entrant et choix de l'écran à partager.
    pub(super) fn call_windows(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        if self.call.is_some() {
            // Les contours « en train de parler » doivent s'éteindre seuls.
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }
        let me = self.store.me.id;
        let ringing = self.store.calls.iter().find(|(_, r)| r.contains(&me)).map(|(c, _)| *c);
        if let Some(c) = ringing {
            let who = self.store.channels.get(&c).map_or("Quelqu'un", |c| &c.name).to_owned();
            egui::Window::new("Appel entrant")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_TOP, [0.0, 60.0])
                .show(ctx, |ui| {
                    ui.label(RichText::new(format!("{who} t'appelle")).size(17.0).family(bold()));
                    ui.horizontal(|ui| {
                        if ui.button(RichText::new("Répondre").color(GREEN)).clicked() {
                            actions.push(Action::Guild(0));
                            actions.push(Action::Open(c));
                            actions.push(Action::Call(c));
                        }
                        if ui.button(RichText::new("Refuser").color(RED)).clicked() {
                            actions.push(Action::Decline(c));
                        }
                    });
                });
        }
        if self.call_ui.picker.is_none() {
            return;
        }
        let sharing = self.call.as_ref().is_some_and(|c| c.sharing);
        let (mut chosen, mut stop, mut changed) = (None, false, false);
        let modal = egui::Modal::new("partage".into())
            .frame(egui::Frame::new().fill(pal().card).stroke((1.0, pal().line)).corner_radius(12).inner_margin(20))
            .show(ctx, |ui| {
                ui.set_width(440.0);
                ui.label(RichText::new("Partage d'écran").size(20.0).family(bold()).color(pal().strong));
                ui.add_space(4.0);
                changed = self.share_options(ui);
                if sharing {
                    ui.add_space(12.0);
                    let b = egui::Button::new(RichText::new("Arrêter le partage").color(Color32::WHITE)).fill(RED);
                    stop = ui.add_sized([ui.available_width(), 36.0], b).clicked();
                }
                heading(ui, if sharing { "Partager autre chose" } else { "Que veux-tu partager ?" });
                egui::ScrollArea::vertical().max_height(260.0).min_scrolled_height(260.0).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    for (name, source) in self.call_ui.picker.iter().flatten() {
                        let b = egui::Button::new(name).truncate().right_text("");
                        if ui.add_sized([ui.available_width() - 10.0, 34.0], b).clicked() {
                            chosen = Some(source.clone());
                        }
                    }
                });
                ui.label(RichText::new("L'image est partagée, pas encore le son du PC.").small().color(pal().muted));
            });
        if modal.should_close() || chosen.is_some() || stop {
            self.call_ui.picker = None;
        }
        if chosen.is_some() || stop {
            actions.push(Action::Voice(VoiceCmd::Share(chosen)));
        } else if changed && sharing {
            actions.push(Action::Voice(VoiceCmd::ShareQuality));
        }
    }

    /// Résolution, fluidité et curseur. Renvoie `true` si un réglage a changé.
    fn share_options(&mut self, ui: &mut Ui) -> bool {
        let guild = self.call.as_ref().map_or(0, |c| c.guild);
        let limit = self.store.share_limit(guild);
        let before = self.hub.config.lock().unwrap().share;
        let mut q = before.capped(limit);
        let locked = "Demande Nitro, ou un serveur assez boosté";
        heading(ui, "Qualité");
        ui.horizontal(|ui| {
            for h in [480, 720, 1080] {
                let b = egui::Button::new(format!("{h}p")).selected(q.height == h).min_size(egui::vec2(84.0, 32.0));
                if ui.add_enabled(h <= limit.0, b).on_disabled_hover_text(locked).clicked() {
                    q.height = h;
                }
            }
        });
        heading(ui, "Images par seconde");
        ui.horizontal(|ui| {
            for (f, what) in [(15, "Texte, présentation"), (30, "Usage courant"), (60, "Jeux, vidéos ; demande plus au processeur")] {
                let b = egui::Button::new(f.to_string()).selected(q.fps == f).min_size(egui::vec2(84.0, 32.0));
                if ui.add_enabled(f <= limit.1, b).on_hover_text(what).on_disabled_hover_text(locked).clicked() {
                    q.fps = f;
                }
            }
        });
        ui.add_space(10.0);
        ui.checkbox(&mut q.cursor, "Montrer le curseur de la souris");
        if q == before {
            return false;
        }
        self.hub.config.lock().unwrap().share = q;
        self.save_voice();
        true
    }

    pub(super) fn voice_settings(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        settings::title(ui, "Voix et vidéo");
        let dev = self.call_ui.devices.get_or_insert_with(|| Devices {
            inputs: audio::devices(true),
            outputs: audio::devices(false),
            cameras: video::cameras(),
        });
        let mut cfg = self.hub.config.lock().unwrap();
        let mut restart = false;
        let mut combo = |ui: &mut Ui, label: &str, all: &[String], value: &mut Option<String>| {
            ui.label(RichText::new(label).family(bold()));
            let default = "Par défaut".to_owned();
            egui::ComboBox::from_id_salt(label)
                .width(420.0)
                .selected_text(value.as_ref().unwrap_or(&default))
                .show_ui(ui, |ui| {
                    restart |= ui.selectable_value(value, None, &default).changed();
                    for d in all {
                        restart |= ui.selectable_value(value, Some(d.clone()), d).changed();
                    }
                });
            ui.add_space(12.0);
        };
        combo(ui, "Micro", &dev.inputs, &mut cfg.input);
        combo(ui, "Casque ou haut-parleurs", &dev.outputs, &mut cfg.output);
        let mut changed = restart;

        ui.label(RichText::new("Sensibilité du micro").family(bold()));
        ui.label(RichText::new("Le micro s'ouvre au-dessus de ce niveau.").color(pal().muted));
        ui.spacing_mut().slider_width = 360.0;
        let r = ui.add(egui::Slider::new(&mut cfg.gate, -90.0..=0.0).suffix(" dB").fixed_decimals(0));
        changed |= r.drag_stopped() || (r.changed() && !r.dragged());
        if self.call.is_some() {
            let level = self.hub.mic_level();
            let color = if level > cfg.gate { GREEN } else { pal().muted };
            ui.add(egui::ProgressBar::new((level + 90.0) / 90.0).desired_width(360.0).fill(color));
        } else {
            ui.label(RichText::new("Le niveau s'affiche ici pendant un appel.").small().color(pal().muted));
        }
        ui.add_space(12.0);

        ui.label(RichText::new("Caméra").family(bold()));
        let current = dev.cameras.iter().find(|c| c.1 == cfg.camera).map_or("Aucune caméra", |c| &c.0);
        egui::ComboBox::from_id_salt("camera").width(420.0).selected_text(current).show_ui(ui, |ui| {
            for (name, i) in &dev.cameras {
                changed |= ui.selectable_value(&mut cfg.camera, *i, name).changed();
            }
        });
        drop(cfg);
        ui.add_space(12.0);
        if ui.button("Actualiser la liste").clicked() {
            self.call_ui.devices = None;
        }
        if changed {
            self.save_voice();
        }
        ui.add_space(16.0);
        ui.label(RichText::new("Partage d'écran").size(18.0).family(bold()).color(pal().strong));
        if self.share_options(ui) {
            actions.push(Action::Voice(VoiceCmd::ShareQuality));
        }
        if restart {
            actions.push(Action::Voice(VoiceCmd::RestartAudio));
        }
    }

    /// Faux appel du mode démo, pour voir l'interface sans compte.
    #[cfg(debug_assertions)]
    pub(super) fn demo_call(&mut self) {
        self.open(demo::VOICE);
        self.call = Some(CallView {
            guild: demo::GUILD,
            channel: demo::VOICE,
            connected: true,
            private: true,
            camera: false,
            sharing: std::env::var("FAULTCORD_VIEW").as_deref() == Ok("partage"),
            watching: vec![],
        });
        let (w, h) = (640, 360);
        let rgba = (0..w * h).flat_map(|i| [(i % w * 255 / w) as u8, 90, (i / w * 255 / h) as u8, 255]).collect();
        self.hub.show(Key { stream: false, user: demo::LEA }, Frame { w, h, rgba, serial: 0 });
    }
}

/// Icônes d'état : casque ou micro coupé, caméra allumée.
fn marks(v: &VoiceState) -> Vec<&'static str> {
    let mut all = vec![];
    if v.deaf {
        all.push("\u{E74F}");
    } else if v.mute {
        all.push("\u{EC54}");
    }
    if v.video {
        all.push(ic::CAMERA);
    }
    all
}
