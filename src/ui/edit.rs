//! Modification de son profil et de son statut.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use image::ImageDecoder;
use serde_json::{json, Value};
use std::path::Path;

#[derive(Clone, PartialEq)]
struct Picture {
    uri: String,
    mime: &'static str,
    bytes: Arc<[u8]>,
}
#[derive(Clone, PartialEq, Default)]
enum Change {
    #[default]
    Keep,
    Remove,
    Set(Picture),
}
impl Change {
    fn json(&self) -> Option<Value> {
        match self {
            Self::Keep => None,
            Self::Remove => Some(Value::Null),
            Self::Set(p) => Some(format!("data:{};base64,{}", p.mime, STANDARD.encode(&p.bytes)).into()),
        }
    }
    fn view(&self, old: &Option<String>) -> Option<String> {
        match self {
            Self::Keep => old.clone(),
            Self::Remove => None,
            Self::Set(p) => Some(p.uri.clone()),
        }
    }
}
#[derive(Clone, PartialEq, Default)]
struct Draft {
    name: String,
    pronouns: String,
    bio: String,
    accent: Option<u32>,
    themes: Option<[u32; 2]>,
    avatar: Change,
    banner: Change,
}
impl Draft {
    fn new(p: &Profile) -> Self {
        Self {
            name: p.user.global_name.clone().unwrap_or_default(),
            pronouns: p.pronouns.clone(),
            bio: p.bio.clone(),
            accent: p.accent,
            themes: p.themes,
            ..Default::default()
        }
    }
    /// Seulement ce qui a changé : (`/users/@me`, `/users/@me/profile`).
    fn changes(&self, old: &Self) -> (Value, Value) {
        let (mut user, mut profile) = (json!({}), json!({}));
        let name = self.name.trim();
        if name != old.name {
            user["global_name"] = if name.is_empty() { Value::Null } else { name.into() };
        }
        if let Some(v) = self.avatar.json() {
            user["avatar"] = v;
        }
        if self.pronouns != old.pronouns {
            profile["pronouns"] = self.pronouns.trim().into();
        }
        if self.bio != old.bio {
            profile["bio"] = self.bio.trim().into();
        }
        if self.accent != old.accent {
            profile["accent_color"] = json!(self.accent);
        }
        if self.themes != old.themes {
            profile["theme_colors"] = json!(self.themes);
        }
        if let Some(v) = self.banner.json() {
            profile["banner"] = v;
        }
        (user, profile)
    }
}

type Picked = (bool, Result<Picture, String>);
pub struct Edit {
    base: Option<Profile>,
    draft: Draft,
    error: Option<String>,
    asked: bool,
    saving: bool,
    custom: Option<String>,
    status_busy: bool,
    picked: (mpsc::Sender<Picked>, mpsc::Receiver<Picked>),
}
impl Default for Edit {
    fn default() -> Self {
        Self {
            base: None,
            draft: Draft::default(),
            error: None,
            asked: false,
            saving: false,
            custom: None,
            status_busy: false,
            picked: mpsc::channel(),
        }
    }
}

/// Recadre et réduit l'image comme Discord l'attend. Un GIF n'est gardé animé qu'avec Nitro.
fn prepare(path: &Path, banner: bool, animated: bool) -> Result<Picture, String> {
    let err = |e: &dyn std::fmt::Display| format!("Image illisible : {e}");
    let raw = std::fs::read(path).map_err(|e| err(&e))?;
    let reader = image::ImageReader::new(std::io::Cursor::new(&raw)).with_guessed_format().map_err(|e| err(&e))?;
    let gif = reader.format() == Some(image::ImageFormat::Gif);
    let name = format!("bytes://profil-{}", chrono::Utc::now().timestamp_micros());
    if gif && animated {
        if raw.len() > 10 << 20 {
            return Err("Ce GIF dépasse 10 Mo.".into());
        }
        return Ok(Picture { uri: name + ".gif", mime: "image/gif", bytes: raw.into() });
    }
    let mut decoder = reader.into_decoder().map_err(|e| err(&e))?;
    let turn = decoder.orientation().map_err(|e| err(&e))?;
    let mut img = image::DynamicImage::from_decoder(decoder).map_err(|e| err(&e))?;
    img.apply_orientation(turn);
    let (w, h) = if banner { (1360, 480) } else { (1024, 1024) };
    let k = (img.width() as f32 / w as f32).min(img.height() as f32 / h as f32);
    let (cw, ch) = (((w as f32 * k) as u32).max(1), ((h as f32 * k) as u32).max(1));
    let mut img = img.crop_imm((img.width() - cw.min(img.width())) / 2, (img.height() - ch.min(img.height())) / 2, cw, ch);
    if k > 1.0 {
        img = img.resize_exact(w, h, image::imageops::FilterType::Lanczos3);
    }
    let mut out = std::io::Cursor::new(vec![]);
    image::DynamicImage::from(img.to_rgba8()).write_to(&mut out, image::ImageFormat::Png).map_err(|e| err(&e))?;
    Ok(Picture { uri: name + ".png", mime: "image/png", bytes: out.into_inner().into() })
}

fn color(ui: &mut Ui, c: &mut u32) {
    let mut rgb = [(*c >> 16) as u8, (*c >> 8) as u8, *c as u8];
    if ui.color_edit_button_srgb(&mut rgb).changed() {
        *c = u32::from_be_bytes([0, rgb[0], rgb[1], rgb[2]]);
    }
}

impl App {
    fn nitro(&self) -> bool {
        self.store.me.premium == 2
    }

    pub(super) fn edit_profile(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        settings::title(ui, "Profil");
        while let Ok((banner, p)) = self.edit.picked.1.try_recv() {
            match p {
                Ok(p) => {
                    ui.ctx().include_bytes(p.uri.clone(), p.bytes.clone());
                    let slot = if banner { &mut self.edit.draft.banner } else { &mut self.edit.draft.avatar };
                    *slot = Change::Set(p);
                }
                Err(e) => self.fail(e),
            }
        }
        self.status_editor(ui, actions);
        ui.add_space(22.0);
        if self.edit.base.is_none() {
            if self.demo {
                let p = self.store.profiles.get(&self.store.me.id).cloned();
                self.my_profile(p.ok_or_else(String::new));
            } else if !self.edit.asked {
                self.edit.asked = true;
                self.send(Cmd::MyProfile(self.store.me.id));
            }
            match self.edit.error.clone() {
                Some(e) => {
                    ui.colored_label(RED, format!("Profil non chargé : {e}"));
                    if ui.button("Réessayer").clicked() {
                        (self.edit.asked, self.edit.error) = (false, None);
                    }
                }
                None => _ = ui.spinner(),
            }
            return;
        }
        let wide = ui.available_width() >= 760.0;
        if wide {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width() - 370.0);
                    self.profile_form(ui, actions);
                });
                ui.add_space(20.0);
                ui.vertical(|ui| self.profile_preview(ui));
            });
        } else {
            self.profile_form(ui, actions);
            ui.add_space(20.0);
            self.profile_preview(ui);
        }
    }

    fn status_editor(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        heading(ui, "Statut");
        let s = &self.store.settings;
        let now = if matches!(s.status.as_str(), "" | "unknown") { "online".to_owned() } else { s.status.clone() };
        let old = s.custom_text.clone();
        let busy = self.edit.status_busy;
        ui.horizontal_wrapped(|ui| {
            for status in ["online", "idle", "dnd", "invisible"] {
                let b = egui::Button::new(format!("     {}", status_name(status))).selected(now == status);
                let r = ui.add_enabled(!busy, b.min_size(egui::vec2(0.0, 32.0)));
                let back = if now == status { ui.visuals().selection.bg_fill } else { pal().select };
                status_dot(ui.painter(), r.rect.left_center() + egui::vec2(16.0, 0.0), 5.0, status, back);
                if r.clicked() && now != status {
                    actions.push(Action::Status(status.into(), old.clone()));
                }
            }
        });
        heading(ui, "Statut personnalisé");
        ui.horizontal(|ui| {
            let text = self.edit.custom.get_or_insert_with(|| old.clone());
            let field = egui::TextEdit::singleline(text).hint_text("Que fais-tu ?").char_limit(128);
            ui.add(field.desired_width(320.0).margin(8));
            let text = text.trim().to_owned();
            if ui.add_enabled(text != old && !busy, egui::Button::new("Valider")).clicked() {
                actions.push(Action::Status(now.clone(), text));
            }
            if !old.is_empty() && ui.add_enabled(!busy, egui::Button::new("Effacer")).clicked() {
                self.edit.custom = Some(String::new());
                actions.push(Action::Status(now, String::new()));
            }
            if busy {
                ui.spinner();
            }
        });
    }

    fn profile_form(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let nitro = self.nitro();
        let Some(base) = &self.edit.base else { return };
        let old = Draft::new(base);
        let username = &base.user.username;
        let (has_avatar, has_banner) = (base.user.avatar.is_some(), base.banner.is_some());
        let mut pick = None;
        let d = &mut self.edit.draft;
        ui.add_enabled_ui(!self.edit.saving, |ui| {
            heading(ui, "Pseudo affiché");
            ui.add(egui::TextEdit::singleline(&mut d.name).hint_text(username).char_limit(32).desired_width(f32::INFINITY).margin(8));
            heading(ui, "Pronoms");
            ui.add(egui::TextEdit::singleline(&mut d.pronouns).char_limit(40).desired_width(f32::INFINITY).margin(8));
            heading(ui, "Avatar");
            ui.horizontal(|ui| {
                if ui.button("Changer l'avatar").clicked() {
                    pick = Some(false);
                }
                let shown = d.avatar.view(&has_avatar.then(String::new)).is_some();
                if shown && ui.button("Retirer").clicked() {
                    d.avatar = if has_avatar { Change::Remove } else { Change::Keep };
                }
            });
            heading(ui, "Bannière");
            ui.horizontal(|ui| {
                let locked = "Discord réserve la bannière en image à Nitro.";
                if ui.add_enabled(nitro, egui::Button::new("Changer la bannière")).on_disabled_hover_text(locked).clicked() {
                    pick = Some(true);
                }
                let shown = d.banner.view(&has_banner.then(String::new)).is_some();
                if shown && ui.button("Retirer").clicked() {
                    d.banner = if has_banner { Change::Remove } else { Change::Keep };
                }
            });
            ui.horizontal(|ui| {
                ui.label("Couleur de bannière");
                let mut c = d.accent.unwrap_or(0x5865f2);
                let before = c;
                color(ui, &mut c);
                if c != before {
                    d.accent = Some(c);
                }
                if d.accent.is_some() && ui.button("Par défaut").clicked() {
                    d.accent = None;
                }
            });
            if nitro {
                ui.horizontal(|ui| {
                    ui.label("Thème du profil");
                    let mut t = d.themes.unwrap_or([0x202024; 2]);
                    let before = t;
                    t.iter_mut().for_each(|c| color(ui, c));
                    if t != before {
                        d.themes = Some(t);
                    }
                    if d.themes.is_some() && ui.button("Par défaut").clicked() {
                        d.themes = None;
                    }
                });
            }
            heading(ui, &format!("Bio ({} / 190)", d.bio.chars().count()));
            ui.add(egui::TextEdit::multiline(&mut d.bio).char_limit(190).desired_rows(5).desired_width(f32::INFINITY).margin(8));
        });
        ui.add_space(14.0);
        let (user, profile) = d.changes(&old);
        let changed = user != json!({}) || profile != json!({});
        ui.horizontal(|ui| {
            let ready = changed && !self.edit.saving;
            let b = egui::Button::new(RichText::new("Enregistrer").color(Color32::WHITE)).fill(GREEN);
            if ui.add_enabled(ready, b).clicked() {
                actions.push(Action::SaveProfile { user, profile });
            }
            if ui.add_enabled(ready, egui::Button::new("Annuler")).clicked() {
                self.edit.draft = old;
            }
            if self.edit.saving {
                ui.spinner();
            }
        });
        if let Some(banner) = pick {
            let (tx, ctx) = (self.edit.picked.0.clone(), ui.ctx().clone());
            std::thread::spawn(move || {
                let dialog = rfd::FileDialog::new().set_title("Choisir une image");
                if let Some(p) = dialog.add_filter("Images", &["png", "jpg", "jpeg", "gif", "webp"]).pick_file() {
                    let _ = tx.send((banner, prepare(&p, banner, nitro)));
                    ctx.request_repaint();
                }
            });
        }
    }

    fn profile_preview(&self, ui: &mut Ui) {
        let Some(mut p) = self.edit.base.clone() else { return };
        let d = &self.edit.draft;
        p.user.global_name = Some(d.name.trim().to_owned()).filter(|n| !n.is_empty());
        p.user.avatar = d.avatar.view(&p.user.avatar);
        p.banner = d.banner.view(&p.banner);
        (p.pronouns, p.bio) = (d.pronouns.clone(), d.bio.clone());
        p.theme = d.themes.map(|t| t[0]);
        p.color = p.theme.or(d.accent);
        heading(ui, "Aperçu");
        let theme = card_palette(p.theme);
        with_palette(theme, || {
            egui::Frame::new().fill(theme.card).corner_radius(12).stroke((1.0, theme.line)).show(ui, |ui| {
                ui.set_width(340.0);
                self.profile_card(ui, &p.user, Some(&p), theme.card, None);
            });
        });
    }

    pub(super) fn my_profile(&mut self, r: Result<Profile, String>) {
        match r {
            Ok(p) => {
                self.edit.draft = Draft::new(&p);
                (self.edit.base, self.edit.error) = (Some(p), None);
            }
            Err(e) => self.edit.error = Some(e),
        }
    }

    pub(super) fn save_profile(&mut self, user: Value, profile: Value) {
        if self.demo {
            return self.say("Mode démo : rien n'est envoyé.".into());
        }
        self.edit.saving = true;
        self.send(Cmd::SaveProfile { user, profile });
    }
    pub(super) fn profile_saved(&mut self, r: Result<Value, String>) {
        self.edit.saving = false;
        match r {
            Ok(user) => {
                if user["id"].is_string() {
                    self.store.handle("USER_UPDATE", &user, &self.plugins);
                }
                self.say("Profil enregistré.".into());
                // On relit ce que Discord a vraiment gardé.
                (self.edit.base, self.edit.asked) = (None, false);
                let me = self.store.me.id;
                self.store.profiles.remove(&me);
                self.profile_asked.remove(&me);
            }
            Err(e) => self.fail(format!("Profil non enregistré : {e}")),
        }
    }

    pub(super) fn set_status(&mut self, status: &str, text: &str) {
        let Some(settings) = self.store.settings.with_status(status, text) else {
            return self.fail("Tes réglages Discord ne sont pas chargés : statut inchangé.".into());
        };
        if self.demo {
            return self.status_saved(Ok(settings));
        }
        self.edit.status_busy = true;
        self.send(Cmd::SaveStatus(settings));
    }
    pub(super) fn status_saved(&mut self, r: Result<String, String>) {
        self.edit.status_busy = false;
        match r {
            Ok(s) => {
                self.store.settings.merge(&s);
                self.store.own_presence();
                self.edit.custom = None;
                self.announce();
            }
            Err(e) => self.fail(format!("Statut inchangé : {e}")),
        }
    }
    /// Annonce notre statut : sans cela, un compte invisible apparaîtrait en ligne.
    pub(super) fn announce(&self) {
        if self.store.settings.loaded {
            self.send(Cmd::Gateway(self.store.settings.presence()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_changes_are_sent() {
        let old = Draft { name: "Moi".into(), bio: "a".into(), accent: Some(1), ..Default::default() };
        assert_eq!(old.clone().changes(&old), (json!({}), json!({})));
        let new = Draft { name: "  ".into(), bio: "b".into(), accent: None, avatar: Change::Remove, ..old.clone() };
        let (user, profile) = new.changes(&old);
        assert_eq!(user, json!({"global_name": null, "avatar": null}));
        assert_eq!(profile, json!({"bio": "b", "accent_color": null}));
    }

    #[test]
    fn pictures_are_cropped_and_reduced() {
        let path = std::env::temp_dir().join(format!("faultcord-image-{}.png", std::process::id()));
        // Bandes rouges à gauche et à droite : le recadrage centré doit les retirer.
        let red = |x: u32| !(500..2500).contains(&x);
        image::RgbImage::from_fn(3000, 2000, |x, _| image::Rgb(if red(x) { [255, 0, 0] } else { [0, 0, 255] }))
            .save(&path)
            .unwrap();
        let (avatar, banner) = (prepare(&path, false, false).unwrap(), prepare(&path, true, false).unwrap());
        std::fs::remove_file(&path).unwrap();
        let open = |p: &Picture| image::load_from_memory(&p.bytes).unwrap().to_rgb8();
        assert_eq!(open(&avatar).dimensions(), (1024, 1024));
        assert_eq!(open(&avatar).get_pixel(2, 500).0, [0, 0, 255]);
        assert_eq!(open(&banner).dimensions(), (1360, 480));
        assert!(Change::Set(avatar).json().unwrap().as_str().unwrap().starts_with("data:image/png;base64,iVBOR"));
        assert!(prepare(Path::new("absent.png"), false, false).is_err());
    }
}
