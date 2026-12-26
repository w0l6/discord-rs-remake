use super::*;
use crate::proto::Folder;
use egui::{vec2, Rect};

impl App {
    pub(super) fn sidebar(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        egui::SidePanel::left("serveurs")
            .exact_width(72.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(pal().rail))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| self.rail(ui, actions));
            });

        let salons = egui::SidePanel::left("salons")
            .default_width(260.0)
            .width_range(200.0..=380.0)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(pal().side))
            .show(ctx, |ui| {
                egui::TopBottomPanel::bottom("moi")
                    .show_separator_line(false)
                    .frame(egui::Frame::new().inner_margin(8))
                    .show_inside(ui, |ui| {
                        egui::Frame::new()
                            .fill(pal().foot)
                            .stroke((1.0, pal().line))
                            .corner_radius(8)
                            .inner_margin(8)
                            .show(ui, |ui| {
                                self.call_bar(ui, actions);
                                self.me_bar(ui, actions);
                            });
                    });
                let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), egui::Sense::hover());
                if let Some(guild) = self.store.guilds.get(&self.guild) {
                    let g = line(ui, &guild.name, 16.0, true, pal().strong, head.width() - 32.0);
                    put_line(ui.painter(), head.left() + 16.0, head.center().y, g);
                } else {
                    let b = egui::Button::new(RichText::new("Rechercher (Ctrl+K)").size(13.5).color(pal().muted));
                    let b = ui.put(head.shrink2(vec2(10.0, 8.0)), b);
                    if b.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        actions.push(Action::Search);
                    }
                }
                ui.painter().hline(head.x_range(), head.bottom(), (1.0, pal().line));
                egui::ScrollArea::vertical().id_salt(self.guild).auto_shrink([false, false]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add_space(8.0);
                    if self.guild == 0 {
                        self.dm_list(ui, actions);
                    } else {
                        self.channel_list(ui, actions);
                    }
                    ui.add_space(8.0);
                });
            });
        self.side_right = salons.response.rect.right();
    }

    /// Colonne des serveurs.
    fn rail(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.add_space(4.0);
        let dm_mentions = self.store.activity(0).1 + self.store.bonded(Bond::Incoming).len() as u64;
        let (rect, r) = slot(ui, self.guild == 0, false, dm_mentions, |ui, rect, active| {
            ui.painter().rect_filled(rect, 14.0, if active { ACCENT } else { pal().select });
            let color = if active { Color32::WHITE } else { pal().text };
            paint_icon(ui.painter(), rect.center(), ic::CHAT, 20.0, color);
        });
        if r.on_hover_text("Messages privés").clicked() {
            actions.push(Action::Guild(0));
        }
        ui.painter().hline(rect.center().x - 16.0..=rect.center().x + 16.0, rect.bottom() + 8.0, (2.0, pal().line));
        ui.add_space(8.0);
        for f in self.store.rail() {
            match f.id {
                Some(_) => self.folder(ui, &f, actions),
                None => f.guilds.iter().for_each(|g| self.guild_slot(ui, *g, actions)),
            }
        }
        ui.add_space(8.0);
    }

    fn guild_slot(&self, ui: &mut Ui, g: Id, actions: &mut Vec<Action>) {
        let Some(g) = self.store.guilds.get(&g) else { return };
        let (unread, mentions) = self.store.activity(g.id);
        let (_, r) = slot(ui, self.guild == g.id, unread, mentions, |ui, rect, active| guild_icon(ui, rect, g, active));
        self.guild_menu(&r, g, actions);
        if r.on_hover_text(&g.name).clicked() {
            actions.push(Action::Guild(g.id));
        }
    }

    fn folder(&self, ui: &mut Ui, f: &Folder, actions: &mut Vec<Action>) {
        let key = f.id.unwrap_or(0) ^ f.guilds[0];
        let open = self.toggled.contains(&key);
        let tint = f.color.map_or(ACCENT, rgb);
        let back = pal().rail.lerp_to_gamma(tint, 0.28);
        let all: Vec<_> = f.guilds.iter().map(|g| self.store.activity(*g)).collect();
        // Ouvert, chaque serveur montre déjà sa propre activité.
        let unread = !open && all.iter().any(|a| a.0);
        let mentions = if open { 0 } else { all.iter().map(|a| a.1).sum() };
        let selected = !open && f.guilds.contains(&self.guild);
        let tray = ui.painter().add(egui::Shape::Noop);
        let (rect, r) = slot(ui, selected, unread, mentions, |ui, rect, _| {
            if open {
                paint_icon(ui.painter(), rect.center(), ic::FOLDER, 20.0, tint);
                return;
            }
            ui.painter().rect_filled(rect, 14.0, back);
            for (i, g) in f.guilds.iter().take(4).filter_map(|g| self.store.guilds.get(g)).enumerate() {
                let at = rect.min + vec2(5.0 + (i % 2) as f32 * 20.0, 5.0 + (i / 2) as f32 * 20.0);
                guild_icon(ui, Rect::from_min_size(at, vec2(17.0, 17.0)), g, false);
            }
        });
        let names: Vec<_> = f.guilds.iter().filter_map(|g| self.store.guilds.get(g)).map(|g| g.name.as_str()).collect();
        let name = if f.name.is_empty() { names.join(", ") } else { f.name.clone() };
        if r.on_hover_text(name).clicked() {
            actions.push(Action::Toggle(key));
        }
        if open {
            f.guilds.iter().for_each(|g| self.guild_slot(ui, *g, actions));
            let bottom = ui.min_rect().bottom();
            let area = Rect::from_min_max(rect.min, egui::pos2(rect.right(), bottom)).expand(3.0);
            ui.painter().set(tray, egui::Shape::rect_filled(area, 16.0, back));
        }
    }

    fn me_bar(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let me = &self.store.me;
        ui.horizontal(|ui| {
            let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width() - 104.0, 34.0), egui::Sense::click());
            if r.hovered() {
                ui.painter().rect_filled(rect.expand(3.0), 8.0, pal().select);
            }
            let status = self.store.status(me.id);
            let face = Rect::from_min_size(rect.min + vec2(0.0, 1.0), vec2(32.0, 32.0));
            paint_avatar_status(ui, face, me, status, pal().foot);
            let (x, w) = (rect.left() + 40.0, rect.width() - 40.0);
            put_line(ui.painter(), x, rect.top() + 9.0, line(ui, me.display(), 14.0, true, pal().strong, w));
            let custom = self.store.presences.get(&me.id).map(|p| p.custom.as_str()).filter(|c| !c.is_empty());
            let below = custom.unwrap_or(status_name(status));
            put_line(ui.painter(), x, rect.top() + 26.0, line(ui, below, 12.0, false, pal().muted, w));
            if r.on_hover_text("Voir mon profil").on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                actions.push(Action::Profile(me.clone()));
            }
            ui.spacing_mut().item_spacing.x = 0.0;
            self.mic_buttons(ui, actions);
            if icon_button(ui, ic::GEAR, pal().text, false, "Paramètres et extensions").clicked() {
                actions.push(Action::Settings(Some(Tab::Extensions)));
            }
        });
    }

    fn dm_list(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        for (page, s, name) in [(Page::Friends, ic::PEOPLE, "Amis"), (Page::Quests, ic::TROPHY, "Quêtes")] {
            let on = self.page == Some(page);
            let (rect, r) = row(ui, 40.0, on, name);
            let color = if on || r.hovered() { pal().strong } else { pal().muted };
            paint_icon(ui.painter(), rect.left_center() + vec2(24.0, 0.0), s, 17.0, color);
            put_line(ui.painter(), rect.left() + 48.0, rect.center().y, line(ui, name, 15.0, on, color, 150.0));
            let asks = self.store.bonded(Bond::Incoming).len() as u64;
            if page == Page::Friends && asks > 0 {
                count(ui.painter(), rect.right_center() - vec2(8.0, 0.0), asks, None);
            }
            if r.clicked() {
                actions.push(Action::Page(page));
            }
        }
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            heading(ui, "Messages privés");
        });
        ui.add_space(4.0);
        let all = self.store.dms();
        if all.is_empty() {
            ui.horizontal(|ui| {
                ui.add_space(16.0);
                ui.label(RichText::new("Aucune conversation.").color(pal().muted));
            });
        }
        for c in all {
            let selected = self.store.open == c.id;
            let (rect, r) = row(ui, 44.0, selected, &c.name);
            if !ui.is_rect_visible(rect) {
                continue;
            }
            let unread = self.store.unread.contains(&c.id);
            let face = Rect::from_center_size(rect.left_center() + vec2(24.0, 0.0), vec2(32.0, 32.0));
            let back = if selected {
                pal().select
            } else if r.hovered() {
                pal().hover
            } else {
                pal().side
            };
            let single = c.recipients.first().filter(|_| c.kind == 1);
            let custom = match single {
                Some(u) => {
                    paint_avatar_status(ui, face, u, self.store.status(u.id), back);
                    self.store.presences.get(&u.id).map(|p| p.custom.clone()).unwrap_or_default()
                }
                None => {
                    ui.painter().circle_filled(face.center(), 16.0, ACCENT);
                    paint_icon(ui.painter(), face.center(), ic::CHAT, 14.0, Color32::WHITE);
                    format!("{} membres", c.recipients.len() + 1)
                }
            };
            let mut width = rect.width() - 56.0;
            if let Some(n) = self.store.mentions.get(&c.id) {
                width -= count(ui.painter(), rect.right_center() - vec2(8.0, 0.0), *n, None) + 8.0;
            }
            let color = if unread || selected { pal().strong } else { pal().muted };
            let name = line(ui, &c.name, 15.0, unread, color, width);
            let (x, y) = (rect.left() + 48.0, rect.center().y);
            if custom.is_empty() {
                put_line(ui.painter(), x, y, name);
            } else {
                put_line(ui.painter(), x, y - 8.0, name);
                put_line(ui.painter(), x, y + 9.0, line(ui, &custom, 12.0, false, pal().muted, width));
            }
            if r.clicked() {
                actions.push(Action::Open(c.id));
            }
            match single {
                Some(u) => self.person_menu(&r, u, 0, false, actions),
                None => self.channel_menu(&r, c, actions),
            }
        }
    }

    fn channel_list(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let show_hidden = self.plugins.show_hidden_channels();
        let all = self.store.guild_channels(self.guild);
        let shown = |c: &Channel| show_hidden || self.store.can_view(c);
        for c in &all {
            if c.is_category() {
                if all.iter().any(|x| x.parent == c.id && shown(x)) {
                    let closed = self.toggled.contains(&c.id);
                    ui.add_space(12.0);
                    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), egui::Sense::click());
                    let color = if r.hovered() { pal().strong } else { pal().muted };
                    let g = line(ui, &c.name, 13.0, true, color, rect.width() - 44.0);
                    let end = rect.left() + 16.0 + g.size().x + 10.0;
                    put_line(ui.painter(), rect.left() + 16.0, rect.center().y, g);
                    let arrow = if closed { ic::RIGHT } else { ic::DOWN };
                    paint_icon(ui.painter(), egui::pos2(end, rect.center().y + 1.0), arrow, 8.0, color);
                    if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        actions.push(Action::Toggle(c.id));
                    }
                }
                continue;
            }
            let selected = self.store.open == c.id;
            // Repliée, une catégorie garde visibles le salon ouvert et les non lus.
            let folded = self.toggled.contains(&c.parent) && !selected && !self.store.unread.contains(&c.id);
            if !shown(c) || folded {
                continue;
            }
            self.channel_row(ui, c, selected, actions);
            if c.is_voice() {
                self.voice_members(ui, c.id, actions);
            }
        }
    }

    fn channel_row(&self, ui: &mut Ui, c: &Channel, selected: bool, actions: &mut Vec<Action>) {
        let hidden = !self.store.can_view(c);
        let muted = self.store.muted.contains(&c.id);
        let unread = self.store.unread.contains(&c.id) && !muted;
        let (rect, r) = row(ui, 32.0, selected, &c.name);
        if !ui.is_rect_visible(rect) {
            return;
        }
        let color = if unread || selected {
            pal().strong
        } else if hidden || muted {
            pal().muted.lerp_to_gamma(pal().side, 0.4)
        } else {
            pal().muted
        };
        let at = rect.left_center() + vec2(18.0, 0.0);
        let p = ui.painter();
        match (hidden, c.kind) {
            (true, _) => paint_icon(p, at, ic::LOCK, 14.0, color),
            (_, 2 | 13) => paint_icon(p, at, ic::SPEAKER, 15.0, color),
            (_, 5) => paint_icon(p, at, ic::NEWS, 15.0, color),
            (_, 15 | 16) => paint_icon(p, at, ic::FORUM, 15.0, color),
            _ => {
                p.text(at, egui::Align2::CENTER_CENTER, "#", egui::FontId::proportional(20.0), color);
            }
        }
        if unread {
            p.circle_filled(egui::pos2(rect.left() - 8.0, rect.center().y), 4.0, pal().strong);
        }
        let mut width = rect.width() - 44.0;
        if let Some(n) = self.store.mentions.get(&c.id) {
            width -= count(p, rect.right_center() - vec2(8.0, 0.0), *n, None) + 8.0;
        }
        put_line(p, rect.left() + 34.0, rect.center().y, line(ui, &c.name, 15.0, unread, color, width));
        if r.clicked() {
            actions.push(Action::Open(c.id));
        }
        self.channel_menu(&r, c, actions);
    }
}

/// Emplacement de 44 px dans la colonne, avec barre de sélection et pastille.
fn slot(
    ui: &mut Ui,
    selected: bool,
    unread: bool,
    mentions: u64,
    paint: impl FnOnce(&mut Ui, Rect, bool),
) -> (Rect, egui::Response) {
    let (full, r) = ui.allocate_exact_size(vec2(72.0, 44.0), egui::Sense::click());
    let rect = Rect::from_center_size(full.center(), vec2(44.0, 44.0));
    if ui.is_rect_visible(full) {
        paint(ui, rect, selected || r.hovered());
        let height = match (selected, r.hovered(), unread) {
            (true, ..) => 40.0,
            (_, true, _) => 20.0,
            (.., true) => 8.0,
            _ => 0.0,
        };
        if height > 0.0 {
            let bar = Rect::from_center_size(egui::pos2(full.left(), full.center().y), vec2(8.0, height));
            ui.painter().rect_filled(bar, 4.0, pal().strong);
        }
        if mentions > 0 {
            count(ui.painter(), rect.right_bottom() + vec2(3.0, -5.0), mentions, Some(pal().rail));
        }
    }
    (rect, r.on_hover_cursor(egui::CursorIcon::PointingHand))
}

pub fn guild_icon(ui: &mut Ui, rect: Rect, g: &Guild, active: bool) {
    let radius = (rect.width() * 0.32) as u8;
    match g.icon_url() {
        Some(url) => {
            ui.painter().rect_filled(rect, radius, pal().select);
            egui::Image::new(url).corner_radius(radius).show_loading_spinner(false).paint_at(ui, rect);
        }
        None => {
            ui.painter().rect_filled(rect, radius, if active { ACCENT } else { pal().select });
            let initials: String = g.name.split_whitespace().filter_map(|w| w.chars().next()).take(3).collect();
            let color = if active { Color32::WHITE } else { pal().text };
            let font = egui::FontId::proportional(rect.width() * 0.36);
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, initials, font, color);
        }
    }
}
