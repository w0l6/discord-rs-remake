use super::*;

impl App {
    pub(super) fn sidebar(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        egui::SidePanel::left("serveurs")
            .exact_width(68.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(DARK).inner_margin(egui::Margin::symmetric(10, 10)))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        if guild_icon(ui, None, "MP", self.guild == 0).on_hover_text("Messages privés").clicked() {
                            actions.push(Action::Guild(0));
                        }
                        ui.separator();
                        for g in self.store.guild_order.iter().filter_map(|g| self.store.guilds.get(g)) {
                            let initials: String =
                                g.name.split_whitespace().filter_map(|w| w.chars().next()).take(3).collect();
                            if guild_icon(ui, g.icon_url(), &initials, self.guild == g.id)
                                .on_hover_text(&g.name)
                                .clicked()
                            {
                                actions.push(Action::Guild(g.id));
                            }
                        }
                    });
            });

        egui::SidePanel::left("salons")
            .default_width(240.0)
            .width_range(180.0..=360.0)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(SIDE))
            .show(ctx, |ui| {
                egui::TopBottomPanel::bottom("moi")
                    .show_separator_line(false)
                    .frame(egui::Frame::new().fill(Color32::from_rgb(35, 36, 40)).inner_margin(8))
                    .show_inside(ui, |ui| {
                        self.call_bar(ui, actions);
                        self.me_bar(ui, actions);
                    });
                egui::Frame::new().inner_margin(8).show(ui, |ui| {
                    let title = self.store.guilds.get(&self.guild).map_or("Messages privés", |g| &g.name);
                    ui.add(egui::Label::new(RichText::new(title).size(16.0).family(bold()).color(Color32::WHITE)).truncate());
                    ui.add_space(6.0);
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        if self.guild == 0 {
                            self.dm_list(ui, actions);
                        } else {
                            self.channel_list(ui, actions);
                        }
                    });
                });
            });
    }

    fn me_bar(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let me = &self.store.me;
        ui.horizontal(|ui| {
            if avatar(ui, me, 32.0).on_hover_text("Voir mon profil").clicked() {
                actions.push(Action::Profile(me.clone()));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.mic_buttons(ui, actions);
                if ui.button("⚙").on_hover_text("Paramètres et extensions").clicked() {
                    actions.push(Action::Settings(Some(Tab::Extensions)));
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(me.display()).family(bold())).truncate());
                });
            });
        });
    }

    fn dm_list(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        for c in self.store.dms() {
            let unread = self.store.unread.contains(&c.id);
            let mut b = match c.recipients.first() {
                Some(u) => {
                    let img = egui::Image::new(u.avatar_url())
                        .fit_to_exact_size(egui::vec2(28.0, 28.0))
                        .corner_radius(14)
                        .show_loading_spinner(false);
                    egui::Button::image_and_text(img, channel_text(&c.name, unread, false))
                }
                None => egui::Button::new(channel_text(&c.name, unread, false)),
            };
            let selected = self.store.open == c.id;
            b = b.selected(selected).frame_when_inactive(selected).truncate();
            if ui.add_sized([ui.available_width(), 38.0], left(b)).clicked() {
                actions.push(Action::Open(c.id));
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
                    ui.add_space(8.0);
                    ui.label(RichText::new(&c.name).size(12.5).family(bold()).color(MUTED));
                }
                continue;
            }
            if !shown(c) {
                continue;
            }
            let hidden = !self.store.can_view(c);
            let icon = match (hidden, c.is_voice(), c.kind) {
                (true, ..) => "🔒",
                (_, true, _) => "🔊",
                (.., 15 | 16) => "💬",
                _ => "#",
            };
            let unread = self.store.unread.contains(&c.id);
            let b = egui::Button::new(channel_text(&format!("{icon}  {}", c.name), unread, hidden))
                .selected(self.store.open == c.id)
                .frame_when_inactive(self.store.open == c.id)
                .truncate();
            if ui.add_sized([ui.available_width(), 30.0], left(b)).clicked() {
                actions.push(Action::Open(c.id));
            }
            if c.is_voice() {
                self.voice_members(ui, c.id, actions);
            }
        }
    }
}

/// `add_sized` centre le contenu ; cet espace élastique le ramène à gauche.
fn left(b: egui::Button) -> egui::Button {
    b.right_text("")
}

fn channel_text(s: &str, unread: bool, hidden: bool) -> RichText {
    let t = RichText::new(s);
    if hidden {
        t.color(Color32::from_rgb(110, 114, 122))
    } else if unread {
        t.color(Color32::WHITE).family(bold())
    } else {
        t.color(Color32::from_rgb(170, 175, 183))
    }
}

fn guild_icon(ui: &mut Ui, icon: Option<String>, initials: &str, selected: bool) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(egui::vec2(48.0, 48.0), egui::Sense::click());
    let active = selected || r.hovered();
    let radius = if active { 14 } else { 24 };
    ui.painter().rect_filled(rect, radius, if active { ACCENT } else { MAIN });
    match icon {
        Some(url) => egui::Image::new(url).corner_radius(radius).show_loading_spinner(false).paint_at(ui, rect),
        None => {
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                initials,
                egui::FontId::proportional(16.0),
                Color32::WHITE,
            );
        }
    }
    if selected {
        let bar = egui::Rect::from_min_size(rect.left_top() + egui::vec2(-12.0, 8.0), egui::vec2(5.0, 32.0));
        ui.painter().rect_filled(bar, 3.0, Color32::WHITE);
    }
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}
