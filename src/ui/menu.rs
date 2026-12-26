//! Menus du clic droit : personnes, salons, serveurs ; et confirmations des actions graves.
use super::*;
use crate::net::Mod;
use std::sync::atomic::Ordering::Relaxed;

/// Action à confirmer.
pub enum Ask {
    Unfriend(User),
    Block(User),
    Kick { guild: Id, user: User, reason: String },
    /// `delete` : secondes de messages à effacer.
    Ban { guild: Id, user: User, reason: String, delete: u64 },
}

const TIMEOUTS: [(&str, u64); 6] = [
    ("60 secondes", 60),
    ("5 minutes", 300),
    ("10 minutes", 600),
    ("1 heure", 3600),
    ("1 jour", 86_400),
    ("1 semaine", 604_800),
];

/// Menu du clic droit sur `r`. Il reste ouvert quand on règle un volume ou une case.
pub fn popup(r: &egui::Response, content: impl FnOnce(&mut Ui)) {
    egui::Popup::context_menu(r).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        ui.set_width(230.0);
        ui.spacing_mut().button_padding.y = 4.0;
        content(ui);
    });
}
pub fn item(ui: &mut Ui, label: &str) -> bool {
    colored(ui, label, pal().text)
}
pub fn danger(ui: &mut Ui, label: &str) -> bool {
    colored(ui, label, RED)
}
fn colored(ui: &mut Ui, label: &str, color: Color32) -> bool {
    let hit = ui.button(RichText::new(label).color(color)).clicked();
    if hit {
        ui.close();
    }
    hit
}
/// Ligne avec une case à cocher ; ne ferme pas le menu.
pub fn tick(ui: &mut Ui, label: &str, on: bool) -> bool {
    let mark = icon(if on { "\u{E73A}" } else { "\u{E739}" }, 16.0).color(if on { ACCENT } else { pal().muted });
    let r = ui.add(egui::Button::new(label).right_text(mark));
    r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, on, label));
    r.clicked()
}

impl App {
    /// Menu d'une personne. `stream` : ouvert depuis son partage d'écran.
    pub(super) fn person_menu(&self, r: &egui::Response, u: &User, guild: Id, stream: bool, actions: &mut Vec<Action>) {
        popup(r, |ui| self.person_items(ui, u, guild, stream, actions));
    }

    fn person_items(&self, ui: &mut Ui, u: &User, guild: Id, stream: bool, actions: &mut Vec<Action>) {
        let mine = u.id == self.store.me.id;
        let voice = self.store.voice.get(&u.id);
        if item(ui, "Profil") {
            actions.push(Action::Profile(u.clone()));
        }
        let open = self.store.channels.get(&self.store.open);
        if self.page.is_none() && open.is_some_and(|c| c.is_text() && self.store.can_view(c)) && item(ui, "Mentionner") {
            actions.push(Action::Mention(u.id));
        }
        if !mine {
            if item(ui, "Envoyer un message") {
                actions.push(Action::Go(search::Target::User(u.id)));
            }
            if let Some(c) = self.store.dm_with(u.id).filter(|c| self.call.as_ref().is_none_or(|v| v.channel != *c)) {
                if item(ui, "Appeler") {
                    actions.push(Action::Go(search::Target::Channel(c)));
                    actions.push(Action::Call(c));
                }
            }
        }
        ui.separator();
        if mine {
            for (label, flag, action) in [
                ("Couper mon micro", &self.hub.muted, Action::Mute),
                ("Couper le son", &self.hub.deafened, Action::Deafen),
            ] {
                if tick(ui, label, flag.load(Relaxed)) {
                    actions.push(action);
                }
            }
        } else {
            self.sound_items(ui, u.id, voice.is_some(), stream, actions);
            ui.separator();
            self.bond_items(ui, u, actions);
        }
        if guild != 0 {
            self.moderation_items(ui, u, guild, actions);
        }
        ui.separator();
        if item(ui, "Copier l'identifiant") {
            ui.ctx().copy_text(u.id.to_string());
        }
    }

    /// Réglages de son, valables seulement sur ce PC.
    fn sound_items(&self, ui: &mut Ui, user: Id, in_voice: bool, stream: bool, actions: &mut Vec<Action>) {
        let mut cfg = self.hub.config.lock().unwrap();
        let mut save = false;
        let mut volume = |ui: &mut Ui, label: &str, all: &mut HashMap<Id, f32>| {
            ui.label(RichText::new(label).size(13.0).color(pal().muted));
            let mut percent = all.get(&user).copied().unwrap_or(1.0) * 100.0;
            ui.spacing_mut().slider_width = 150.0;
            let r = ui.add(egui::Slider::new(&mut percent, 0.0..=200.0).suffix(" %").fixed_decimals(0));
            if r.changed() {
                all.insert(user, percent / 100.0);
            }
            save |= r.drag_stopped() || (r.changed() && !r.dragged());
        };
        if stream {
            volume(ui, "Volume du partage", &mut cfg.stream_volumes);
        }
        if in_voice {
            volume(ui, "Volume de la voix", &mut cfg.volumes);
        }
        let mut flip = |set: &mut HashSet<Id>| {
            if !set.remove(&user) {
                set.insert(user);
            }
            save = true;
        };
        if tick(ui, "Rendre muet", cfg.silenced.contains(&user)) {
            flip(&mut cfg.silenced);
        }
        if tick(ui, "Rendre muet le soundboard", cfg.no_sounds.contains(&user)) {
            flip(&mut cfg.no_sounds);
        }
        if save {
            let quiet = cfg.silenced.contains(&user) || cfg.no_sounds.contains(&user);
            drop(cfg);
            if quiet {
                self.hub.mixer.lock().unwrap().hush(user);
            }
            actions.push(Action::SaveVoice);
        }
        if stream && item(ui, "Ne plus regarder") {
            actions.push(Action::Voice(VoiceCmd::Unwatch(user)));
        }
    }

    fn bond_items(&self, ui: &mut Ui, u: &User, actions: &mut Vec<Action>) {
        let bond = self.store.bond(u.id);
        let mut relate = |r: Relate| actions.push(Action::Relate(r));
        match bond {
            Some(Bond::Incoming) => {
                if item(ui, "Accepter la demande d'ami") {
                    relate(Relate::Accept(u.id));
                }
                if item(ui, "Refuser la demande d'ami") {
                    relate(Relate::Remove(u.id));
                }
            }
            Some(Bond::Outgoing) if item(ui, "Annuler la demande d'ami") => relate(Relate::Remove(u.id)),
            None if !u.bot && item(ui, "Ajouter en ami") => relate(Relate::Accept(u.id)),
            _ => {}
        }
        let ignored = self.store.ignored.contains(&u.id);
        if item(ui, if ignored { "Ne plus ignorer" } else { "Ignorer" }) {
            relate(Relate::Ignore(u.id, !ignored));
        }
        if bond == Some(Bond::Blocked) {
            if item(ui, "Débloquer") {
                relate(Relate::Remove(u.id));
            }
            return;
        }
        if bond == Some(Bond::Friend) && danger(ui, "Retirer des amis") {
            actions.push(Action::Ask(Ask::Unfriend(u.clone())));
        }
        if danger(ui, "Bloquer") {
            actions.push(Action::Ask(Ask::Block(u.clone())));
        }
    }

    /// Seulement ce que nos rôles permettent ; Discord revérifie de toute façon.
    fn moderation_items(&self, ui: &mut Ui, u: &User, guild: Id, actions: &mut Vec<Action>) {
        let power = self.store.power(guild, u.id);
        let can = |p: u64| power & p != 0;
        let voice = self.store.voice.get(&u.id).filter(|v| v.guild == guild);
        if power == 0 || (voice.is_none() && !can(KICK_MEMBERS | BAN_MEMBERS | MODERATE_MEMBERS)) {
            return;
        }
        ui.separator();
        let mut act = |op: Mod| actions.push(Action::Moderate { guild, user: u.clone(), op, reason: String::new() });
        if let Some(v) = voice {
            if can(MUTE_MEMBERS) && tick(ui, "Rendre muet sur le serveur", v.server_mute) {
                act(Mod::Mute(!v.server_mute));
            }
            if can(DEAFEN_MEMBERS) && tick(ui, "Rendre sourd sur le serveur", v.server_deaf) {
                act(Mod::Deafen(!v.server_deaf));
            }
            if can(MOVE_MEMBERS) && danger(ui, "Déconnecter du vocal") {
                act(Mod::Disconnect);
            }
        }
        if can(MODERATE_MEMBERS) {
            if self.store.timed_out(guild, u.id) {
                if item(ui, "Lever l'exclusion temporaire") {
                    act(Mod::Timeout(None));
                }
            } else {
                ui.menu_button(RichText::new("Exclure temporairement").color(RED), |ui| {
                    for (label, seconds) in TIMEOUTS {
                        if item(ui, label) {
                            act(Mod::Timeout(Some(seconds)));
                        }
                    }
                });
            }
        }
        if can(KICK_MEMBERS) && danger(ui, "Expulser") {
            actions.push(Action::Ask(Ask::Kick { guild, user: u.clone(), reason: String::new() }));
        }
        if can(BAN_MEMBERS) && danger(ui, "Bannir") {
            actions.push(Action::Ask(Ask::Ban { guild, user: u.clone(), reason: String::new(), delete: 0 }));
        }
    }

    pub(super) fn channel_menu(&self, r: &egui::Response, c: &Channel, actions: &mut Vec<Action>) {
        popup(r, |ui| {
            let unread = self.store.unread.contains(&c.id) || self.store.mentions.contains_key(&c.id);
            if ui.add_enabled(unread, egui::Button::new("Marquer comme lu")).clicked() {
                actions.push(Action::MarkRead(vec![c.id]));
                ui.close();
            }
            if c.is_voice() && self.store.can_view(c) && item(ui, "Rejoindre le vocal") {
                actions.push(Action::Open(c.id));
            }
            if c.guild != 0 && item(ui, "Copier le lien") {
                ui.ctx().copy_text(format!("https://discord.com/channels/{}/{}", c.guild, c.id));
            }
            if item(ui, "Copier l'identifiant") {
                ui.ctx().copy_text(c.id.to_string());
            }
        });
    }

    pub(super) fn guild_menu(&self, r: &egui::Response, g: &Guild, actions: &mut Vec<Action>) {
        popup(r, |ui| {
            let here = |c: &&Id| self.store.channels.get(*c).is_some_and(|x| x.guild == g.id);
            let all: HashSet<Id> =
                self.store.unread.iter().chain(self.store.mentions.keys()).filter(here).copied().collect();
            if ui.add_enabled(!all.is_empty(), egui::Button::new("Marquer comme lu")).clicked() {
                actions.push(Action::MarkRead(all.into_iter().collect()));
                ui.close();
            }
            if item(ui, "Copier l'identifiant") {
                ui.ctx().copy_text(g.id.to_string());
            }
        });
    }

    pub(super) fn mark_read(&mut self, all: Vec<Id>) {
        let mut done = vec![];
        for c in all {
            self.store.unread.remove(&c);
            self.store.mentions.remove(&c);
            if let Some(last) = self.store.channels.get(&c).map(|c| c.last_message).filter(|m| *m != 0) {
                done.push((c, last));
            }
        }
        // Discord accepte cent salons par demande.
        done.chunks(100).for_each(|d| self.send(Cmd::AckAll(d.to_vec())));
    }

    pub(super) fn moderate(&mut self, guild: Id, user: User, op: Mod, reason: String) {
        if self.demo {
            return self.say(format!("Mode démo : {} n'est pas touché.", user.display()));
        }
        self.send(Cmd::Moderate { guild, user: user.id, name: user.display().to_owned(), op, reason });
    }

    /// Confirmation avant une action qui touche quelqu'un d'autre.
    pub(super) fn ask_window(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some(ask) = &mut self.ask else { return };
        let modal = egui::Modal::new("confirmer".into())
            .frame(egui::Frame::new().fill(pal().card).stroke((1.0, pal().line)).corner_radius(12).inner_margin(20));
        let guild_name = |g: &Id| self.store.guilds.get(g).map_or("ce serveur", |g| g.name.as_str());
        let r = modal.show(ctx, |ui| {
            ui.set_width(400.0);
            let (title, text, button) = match ask {
                Ask::Unfriend(u) => (
                    format!("Retirer {} de tes amis ?", u.display()),
                    "Il faudra renvoyer une demande pour redevenir amis.".to_owned(),
                    "Retirer",
                ),
                Ask::Block(u) => (
                    format!("Bloquer {} ?", u.display()),
                    "Cette personne ne pourra plus t'écrire, et ses messages seront masqués.".to_owned(),
                    "Bloquer",
                ),
                Ask::Kick { guild, user, .. } => (
                    format!("Expulser {} ?", user.display()),
                    format!("Cette personne quittera {}. Elle pourra revenir avec une invitation.", guild_name(guild)),
                    "Expulser",
                ),
                Ask::Ban { guild, user, .. } => (
                    format!("Bannir {} ?", user.display()),
                    format!("Cette personne ne pourra plus revenir sur {}.", guild_name(guild)),
                    "Bannir",
                ),
            };
            ui.label(RichText::new(title).size(18.0).family(bold()).color(pal().strong));
            ui.add_space(6.0);
            ui.label(text);
            if let Ask::Ban { delete, .. } = ask {
                heading(ui, "Effacer ses messages récents");
                const SPANS: [(&str, u64); 4] =
                    [("Ne rien effacer", 0), ("Dernière heure", 3600), ("Dernier jour", 86_400), ("7 derniers jours", 604_800)];
                let now = SPANS.iter().find(|s| s.1 == *delete).map_or("", |s| s.0);
                egui::ComboBox::from_id_salt("effacer").width(400.0).selected_text(now).show_ui(ui, |ui| {
                    SPANS.iter().for_each(|(l, s)| _ = ui.selectable_value(delete, *s, *l));
                });
            }
            if let Ask::Kick { reason, .. } | Ask::Ban { reason, .. } = ask {
                heading(ui, "Raison (facultative, visible dans le journal du serveur)");
                ui.add(egui::TextEdit::singleline(reason).desired_width(f32::INFINITY).margin(8).char_limit(400));
            }
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                let size = egui::vec2(110.0, 34.0);
                let b = egui::Button::new(RichText::new(button).color(Color32::WHITE)).fill(RED).min_size(size);
                let yes = ui.add(b).clicked();
                (yes, ui.add(egui::Button::new("Annuler").min_size(size)).clicked())
            })
            .inner
        });
        let (yes, no) = r.inner;
        if !yes && !no && !r.should_close() {
            return;
        }
        let Some(ask) = self.ask.take().filter(|_| yes) else { return };
        actions.push(match ask {
            Ask::Unfriend(u) => Action::Relate(Relate::Remove(u.id)),
            Ask::Block(u) => Action::Relate(Relate::Block(u.id)),
            Ask::Kick { guild, user, reason } => Action::Moderate { guild, user, op: Mod::Kick, reason },
            Ask::Ban { guild, user, reason, delete } => Action::Moderate { guild, user, op: Mod::Ban(delete), reason },
        });
    }
}
