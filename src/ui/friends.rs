//! Page des amis : liste, demandes, personnes bloquées et ajout.
use super::*;
use crate::net::Relate;
use egui::{vec2, Rect};

#[derive(Clone, Copy, PartialEq, Default)]
pub enum View {
    #[default]
    Online,
    All,
    Pending,
    Blocked,
    Add,
}
#[derive(Default)]
pub struct Friends {
    pub view: View,
    search: String,
    pub name: String,
    pub busy: bool,
    /// Personne dont on attend confirmation avant de la retirer.
    confirm: Option<Id>,
}

impl App {
    pub(super) fn friends_page(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let frame = egui::Frame::new().fill(pal().main);
        let incoming = self.store.bonded(Bond::Incoming).len();
        egui::TopBottomPanel::top("titre-amis").show_separator_line(false).exact_height(48.0).frame(frame).show(ctx, |ui| {
            let bar = ui.max_rect();
            ui.painter().hline(bar.x_range(), bar.bottom(), (1.0, pal().line));
            ui.horizontal_centered(|ui| {
                ui.add_space(16.0);
                ui.label(icon(ic::PEOPLE, 18.0).color(pal().muted));
                ui.label(RichText::new("Amis").size(16.0).family(bold()).color(pal().strong));
                ui.add_space(10.0);
                let pending = if incoming > 0 { format!("En attente ({incoming})") } else { "En attente".into() };
                for (v, name) in [
                    (View::Online, "En ligne"),
                    (View::All, "Tous"),
                    (View::Pending, &pending),
                    (View::Blocked, "Bloqués"),
                    (View::Add, "Ajouter"),
                ] {
                    let on = self.friends.view == v;
                    let mut b = egui::Button::new(name).selected(on).frame_when_inactive(on);
                    if v == View::Add && !on {
                        b = egui::Button::new(RichText::new(name).color(Color32::WHITE)).fill(ACCENT);
                    }
                    if ui.add(b).clicked() {
                        self.friends.view = v;
                        self.friends.confirm = None;
                    }
                }
            });
        });
        egui::CentralPanel::default().frame(frame.inner_margin(egui::Margin::symmetric(20, 16))).show(ctx, |ui| {
            if self.friends.view == View::Add {
                return self.add_friend(ui, actions);
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.friends.search)
                    .hint_text("Rechercher")
                    .desired_width(f32::INFINITY)
                    .margin(10),
            );
            ui.add_space(12.0);
            let store = &self.store;
            let away = |u: &User| matches!(store.status(u.id), "offline" | "invisible" | "");
            let groups: Vec<(&str, Bond, Vec<(&User, &str)>)> = match self.friends.view {
                View::Online => {
                    let mut all = store.bonded(Bond::Friend);
                    all.retain(|(u, _)| !away(u));
                    vec![("En ligne", Bond::Friend, all)]
                }
                View::All => vec![("Tous les amis", Bond::Friend, store.bonded(Bond::Friend))],
                View::Pending => vec![
                    ("Demandes reçues", Bond::Incoming, store.bonded(Bond::Incoming)),
                    ("Demandes envoyées", Bond::Outgoing, store.bonded(Bond::Outgoing)),
                ],
                _ => vec![("Bloqués", Bond::Blocked, store.bonded(Bond::Blocked))],
            };
            let query = reactions::plain(self.friends.search.trim());
            let keep = |(u, n): &(&User, &str)| {
                reactions::plain(n).contains(&query) || reactions::plain(&u.username).contains(&query)
            };
            let mut confirm = self.friends.confirm;
            egui::ScrollArea::vertical().id_salt(self.friends.view as u8).auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let mut empty = true;
                for (title, bond, mut all) in groups {
                    all.retain(keep);
                    if all.is_empty() {
                        continue;
                    }
                    empty = false;
                    ui.label(RichText::new(format!("{title} — {}", all.len())).size(13.0).family(bold()).color(pal().muted));
                    ui.add_space(4.0);
                    for (u, name) in all {
                        self.friend_row(ui, u, name, bond, &mut confirm, actions);
                    }
                    ui.add_space(14.0);
                }
                if empty {
                    let none = match self.friends.view {
                        _ if !query.is_empty() => "Personne ne correspond.",
                        View::Online => "Aucun ami en ligne pour le moment.",
                        View::All => "Aucun ami pour l'instant. Clique sur Ajouter.",
                        View::Pending => "Aucune demande en attente.",
                        _ => "Tu n'as bloqué personne.",
                    };
                    ui.label(RichText::new(none).color(pal().muted));
                }
            });
            self.friends.confirm = confirm;
        });
    }

    fn friend_row(
        &self,
        ui: &mut Ui,
        u: &User,
        name: &str,
        bond: Bond,
        confirm: &mut Option<Id>,
        actions: &mut Vec<Action>,
    ) {
        let (rect, r) = row(ui, 58.0, false, name);
        if !ui.is_rect_visible(rect) {
            return;
        }
        let back = if r.hovered() { pal().hover } else { pal().main };
        let face = Rect::from_center_size(rect.left_center() + vec2(28.0, 0.0), vec2(36.0, 36.0));
        let status = self.store.status(u.id);
        if bond == Bond::Friend {
            paint_avatar_status(ui, face, u, status, back);
        } else {
            paint_avatar(ui, face, u);
        }
        // Les boutons passent au-dessus de la ligne et prennent donc le clic.
        let mut x = rect.right() - 26.0;
        let mut button = |s: &str, color: Color32, tip: &str| {
            let b = Rect::from_center_size(egui::pos2(x, rect.center().y), vec2(34.0, 34.0));
            x -= 42.0;
            let hit = ui.interact(b, ui.id().with((u.id, tip)), egui::Sense::click());
            ui.painter().circle_filled(b.center(), 17.0, if hit.hovered() { pal().line } else { pal().select });
            paint_icon(ui.painter(), b.center(), s, 15.0, color);
            hit.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, format!("{tip} {name}")));
            hit.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
        };
        let mut detail = match bond {
            Bond::Friend => {
                let custom = self.store.presences.get(&u.id).map(|p| p.custom.as_str()).unwrap_or_default();
                if custom.is_empty() { status_name(status) } else { custom }
            }
            _ => &u.username,
        };
        if *confirm == Some(u.id) {
            detail = "Retirer cette personne de tes amis ?";
            if button(ic::CLOSE, pal().text, "Garder") {
                *confirm = None;
            }
            if button(ic::CHECK, RED, "Confirmer le retrait de") {
                *confirm = None;
                actions.push(Action::Relate(Relate::Remove(u.id)));
            }
        } else {
            match bond {
                Bond::Friend => {
                    if button(ic::CLOSE, pal().muted, "Retirer") {
                        *confirm = Some(u.id);
                    }
                    if button(ic::CHAT, pal().text, "Envoyer un message à") {
                        actions.push(Action::Go(search::Target::User(u.id)));
                    }
                }
                Bond::Incoming => {
                    if button(ic::CLOSE, RED, "Refuser") {
                        actions.push(Action::Relate(Relate::Remove(u.id)));
                    }
                    if button(ic::CHECK, GREEN, "Accepter") {
                        actions.push(Action::Relate(Relate::Accept(u.id)));
                    }
                }
                Bond::Outgoing => {
                    if button(ic::CLOSE, RED, "Annuler la demande à") {
                        actions.push(Action::Relate(Relate::Remove(u.id)));
                    }
                }
                Bond::Blocked => {
                    if button(ic::UNBLOCK, pal().text, "Débloquer") {
                        actions.push(Action::Relate(Relate::Remove(u.id)));
                    }
                }
            }
        }
        let width = x - rect.left() - 40.0;
        let left = rect.left() + 58.0;
        let g = line(ui, name, 15.0, true, pal().strong, width);
        let after = left + g.size().x + 8.0;
        put_line(ui.painter(), left, rect.center().y - 9.0, g);
        if r.hovered() && bond == Bond::Friend && after + 40.0 < x {
            let g = line(ui, &u.username, 13.0, false, pal().muted, x - after);
            put_line(ui.painter(), after, rect.center().y - 9.0, g);
        }
        put_line(ui.painter(), left, rect.center().y + 10.0, line(ui, detail, 13.0, false, pal().muted, width));
        if r.clicked() {
            actions.push(Action::Profile(u.clone()));
        }
        self.person_menu(&r, u, 0, false, actions);
    }

    fn add_friend(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        ui.label(RichText::new("Ajouter un ami").size(18.0).family(bold()).color(pal().strong));
        ui.label(RichText::new("Écris son nom d'utilisateur exact, pas son pseudo affiché.").color(pal().muted));
        ui.add_space(10.0);
        let f = &mut self.friends;
        ui.horizontal(|ui| {
            let field = egui::TextEdit::singleline(&mut f.name).hint_text("nom.utilisateur").char_limit(32);
            let r = ui.add_sized([320.0f32.min(ui.available_width() - 180.0), 38.0], field.margin(10));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let ready = !f.name.trim().is_empty() && !f.busy;
            let b = egui::Button::new(RichText::new("Envoyer la demande").color(Color32::WHITE)).fill(ACCENT);
            let sent = ui.add_enabled(ready, b.min_size(vec2(150.0, 38.0))).clicked();
            if (sent || enter) && ready {
                let name = f.name.trim().trim_start_matches('@').to_lowercase();
                actions.push(Action::Relate(Relate::Ask(name)));
            }
            if f.busy {
                ui.spinner();
            }
        });
        ui.add_space(10.0);
        let warn = "Évite d'en envoyer beaucoup d'un coup : Discord peut bloquer le compte pour ça.";
        ui.label(RichText::new(warn).size(13.0).color(pal().muted));
    }

    pub(super) fn relate(&mut self, r: Relate) {
        if let Relate::Ask(name) = &r {
            if self.demo {
                return self.asked(Ok(name.clone()));
            }
            self.friends.busy = true;
        }
        if self.demo {
            let (event, user, kind) = match r {
                Relate::Accept(u) if self.store.bond(u) == Some(Bond::Incoming) => ("RELATIONSHIP_ADD", u, 1),
                Relate::Accept(u) => ("RELATIONSHIP_ADD", u, 4),
                Relate::Block(u) => ("RELATIONSHIP_ADD", u, 2),
                Relate::Remove(u) => ("RELATIONSHIP_REMOVE", u, 0),
                Relate::Ignore(u, on) => {
                    if on {
                        self.store.ignored.insert(u);
                    } else {
                        self.store.ignored.remove(&u);
                    }
                    return;
                }
                Relate::Ask(_) => return,
            };
            let d = serde_json::json!({"id": user.to_string(), "type": kind});
            return self.store.handle(event, &d, &self.plugins);
        }
        self.send(Cmd::Relate(r));
    }
    /// Résultat d'une demande d'ami.
    pub(super) fn asked(&mut self, r: Result<String, String>) {
        self.friends.busy = false;
        match r {
            Ok(name) => {
                self.friends.name.clear();
                self.say(format!("Demande d'ami envoyée à {name}."));
            }
            Err(e) => self.fail(format!("Demande non envoyée : {e}")),
        }
    }

    /// Boutons sous un profil : écrire, ajouter, retirer, bloquer.
    pub(super) fn bond_buttons(&self, ui: &mut Ui, u: &User, actions: &mut Vec<Action>) {
        if u.id == self.store.me.id {
            if ui.button("Modifier le profil").clicked() {
                actions.push(Action::Settings(Some(Tab::Profile)));
            }
            return;
        }
        ui.horizontal_wrapped(|ui| {
            let bond = self.store.bond(u.id);
            let filled = |s: &str| egui::Button::new(RichText::new(s).color(Color32::WHITE)).fill(ACCENT);
            if bond != Some(Bond::Blocked) && ui.add(filled("Message")).clicked() {
                actions.push(Action::Go(search::Target::User(u.id)));
            }
            let mut ask = |r: Relate| actions.push(Action::Relate(r));
            match bond {
                Some(Bond::Incoming) => {
                    if ui.button("Accepter").clicked() {
                        ask(Relate::Accept(u.id));
                    }
                    if ui.button("Refuser").clicked() {
                        ask(Relate::Remove(u.id));
                    }
                }
                Some(Bond::Outgoing) => {
                    if ui.button("Annuler la demande").clicked() {
                        ask(Relate::Remove(u.id));
                    }
                }
                Some(Bond::Blocked) => {
                    if ui.button("Débloquer").clicked() {
                        ask(Relate::Remove(u.id));
                    }
                }
                None if !u.bot => {
                    if ui.button("Ajouter en ami").clicked() {
                        ask(Relate::Accept(u.id));
                    }
                }
                _ => {}
            }
            if bond != Some(Bond::Blocked) {
                ui.menu_button("…", |ui| {
                    if bond == Some(Bond::Friend) && ui.button(RichText::new("Retirer des amis").color(RED)).clicked() {
                        ask(Relate::Remove(u.id));
                        ui.close();
                    }
                    if ui.button(RichText::new("Bloquer").color(RED)).clicked() {
                        ask(Relate::Block(u.id));
                        ui.close();
                    }
                });
            }
        });
    }
}
