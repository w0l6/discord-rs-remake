//! Colonne des membres, à droite d'un salon ou d'un groupe.
use super::*;
use crate::members::{list_id, ranges, Item};
use egui::{vec2, Rect};

const ROW: f32 = 44.0;
/// (serveur, salon, tranches) suivis auprès de Discord.
pub type Watched = (Id, Id, Vec<(usize, usize)>);

impl App {
    pub(super) fn has_members(&self, c: &Channel) -> bool {
        c.kind == 3 || (c.guild != 0 && c.is_text() && self.store.can_view(c))
    }

    pub(super) fn members_side(&mut self, ctx: &egui::Context, c: &Channel, actions: &mut Vec<Action>) {
        if self.hide_members || !self.has_members(c) || ctx.screen_rect().width() < MEMBERS_MIN_WIDTH {
            return;
        }
        let mut seen = 0..0;
        egui::SidePanel::right("membres")
            .exact_width(248.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(pal().side))
            .show(ctx, |ui| {
                ui.painter().vline(ui.max_rect().left(), ui.max_rect().y_range(), (1.0, pal().line));
                ui.spacing_mut().item_spacing.y = 0.0;
                if c.kind == 3 {
                    self.group_members(ui, c, actions);
                    return;
                }
                let guild = self.store.guilds.get(&c.guild);
                let everyone = guild.and_then(|g| g.roles.get(&g.id)).map_or(0, |r| r.permissions);
                let key = (c.guild, list_id(c, everyone & VIEW_CHANNEL != 0));
                let Some(l) = self.store.lists.get(&key).filter(|l| !l.items.is_empty()) else {
                    ui.vertical_centered(|ui| {
                        ui.add_space(24.0);
                        ui.spinner();
                    });
                    return;
                };
                let scroll = egui::ScrollArea::vertical().id_salt(&key).auto_shrink([false, false]);
                scroll.show_rows(ui, ROW, l.items.len(), |ui, rows| {
                    seen = rows.clone();
                    for i in rows {
                        match &l.items[i] {
                            Some(Item::Group(g)) => {
                                let name = match g.as_str() {
                                    "online" => "En ligne",
                                    "offline" => "Hors ligne",
                                    r => {
                                        let role = r.parse().ok().and_then(|r: Id| guild?.roles.get(&r));
                                        role.map_or("Rôle", |r| r.name.as_str())
                                    }
                                };
                                title(ui, &format!("{name} — {}", l.count(g)));
                            }
                            Some(Item::Member(u)) => self.member_row(ui, c.guild, *u, actions),
                            None => waiting(ui),
                        }
                    }
                });
            });
        if c.guild != 0 {
            self.watch_members(ctx, (c.guild, c.id, ranges(seen.start, seen.end.saturating_sub(1))));
        }
    }

    /// Demande les lignes visibles, une fois le défilement posé.
    fn watch_members(&mut self, ctx: &egui::Context, want: Watched) {
        if self.watched.as_ref() == Some(&want) {
            self.want = None;
            return;
        }
        let moved = self.watched.as_ref().is_none_or(|w| (w.0, w.1) != (want.0, want.1));
        let since = match &self.want {
            Some((w, t)) if *w == want => *t,
            _ => Instant::now(),
        };
        let wait = std::time::Duration::from_millis(250);
        if moved || since.elapsed() >= wait {
            self.send(Cmd::WatchMembers(want.clone()));
            (self.watched, self.want) = (Some(want), None);
        } else {
            self.want = Some((want, since));
            ctx.request_repaint_after(wait);
        }
    }

    fn group_members(&self, ui: &mut Ui, c: &Channel, actions: &mut Vec<Action>) {
        egui::ScrollArea::vertical().id_salt(c.id).auto_shrink([false, false]).show(ui, |ui| {
            title(ui, &format!("Membres — {}", c.recipients.len() + 1));
            self.user_row(ui, 0, &self.store.me, actions);
            c.recipients.iter().for_each(|u| self.user_row(ui, 0, u, actions));
        });
    }

    fn member_row(&self, ui: &mut Ui, guild: Id, user: Id, actions: &mut Vec<Action>) {
        match self.store.users.get(&user) {
            Some(u) => self.user_row(ui, guild, u, actions),
            None => waiting(ui),
        }
    }

    fn user_row(&self, ui: &mut Ui, guild: Id, u: &User, actions: &mut Vec<Action>) {
        let (name, color) = self.store.look(guild, u);
        let (rect, r) = row(ui, ROW, false, &name);
        let status = self.store.status(u.id);
        let away = matches!(status, "offline" | "invisible" | "");
        let back = if r.hovered() { pal().hover } else { pal().side };
        let face = Rect::from_center_size(rect.left_center() + vec2(24.0, 0.0), vec2(32.0, 32.0));
        paint_avatar_status(ui, face, u, status, back);
        if away && !r.hovered() {
            ui.painter().circle_filled(face.center(), 16.5, back.gamma_multiply(0.55));
        }
        let mut color = color.map_or(pal().text, readable);
        if away {
            color = color.lerp_to_gamma(back, 0.5);
        }
        let name = self.plugins.display_name(u, &name);
        let bot = if u.bot { 40.0 } else { 0.0 };
        let g = line(ui, &name, 15.0, false, color, rect.width() - 56.0 - bot);
        let (x, y) = (rect.left() + 48.0, rect.center().y);
        let custom = self.store.presences.get(&u.id).map(|p| p.custom.as_str()).unwrap_or_default();
        let top = if custom.is_empty() || away { y } else { y - 8.0 };
        if u.bot {
            let tag = Rect::from_min_size(egui::pos2(x + g.size().x + 6.0, top - 7.0), vec2(32.0, 15.0));
            ui.painter().rect_filled(tag, 4.0, ACCENT);
            let font = egui::FontId::new(10.0, bold());
            ui.painter().text(tag.center(), egui::Align2::CENTER_CENTER, "APP", font, Color32::WHITE);
        }
        put_line(ui.painter(), x, top, g);
        if top != y {
            put_line(ui.painter(), x, y + 9.0, line(ui, custom, 12.0, false, pal().muted, rect.width() - 56.0));
        }
        if r.clicked() {
            actions.push(Action::Profile(u.clone()));
        }
        self.person_menu(&r, u, guild, false, actions);
    }
}

/// En dessous, les messages n'auraient plus assez de place.
pub const MEMBERS_MIN_WIDTH: f32 = 900.0;

fn title(ui: &mut Ui, s: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), egui::Sense::hover());
    let g = line(ui, s, 13.0, true, pal().muted, rect.width() - 32.0);
    put_line(ui.painter(), rect.left() + 16.0, rect.bottom() - 14.0, g);
}
/// Ligne grisée en attendant les données.
fn waiting(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), egui::Sense::hover());
    ui.painter().circle_filled(rect.left_center() + vec2(32.0, 0.0), 16.0, pal().select);
    let bar = Rect::from_min_size(rect.left_center() + vec2(56.0, -6.0), vec2(110.0, 12.0));
    ui.painter().rect_filled(bar, 6.0, pal().select);
}
