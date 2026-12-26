//! Carte de profil : fenêtre au clic, et colonne de droite en message privé.
use super::*;

impl App {
    /// Demande le profil complet à Discord ; la carte se complète à son arrivée.
    pub(super) fn fetch_profile(&mut self, user: Id) {
        if self.profile_asked.insert(user) {
            self.profile_error.remove(&user);
            self.send(Cmd::Profile { user, guild: self.guild });
        }
    }

    pub(super) fn profile_window(&mut self, ctx: &egui::Context) {
        let Some(u) = self.profile.clone() else { return };
        let screen = ctx.screen_rect().shrink(8.0);
        // À côté de l'endroit cliqué, sans recouvrir la liste des salons.
        let click = self.profile_at;
        let right = click.x.max(self.side_right) + 12.0;
        let x = if right + 340.0 <= screen.right() { right } else { click.x - 340.0 - 24.0 };
        let theme = card_palette(self.store.profiles.get(&u.id).and_then(|p| p.theme));
        let area = egui::Area::new("profil".into())
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(x.max(screen.left()), (click.y - 60.0).max(screen.top())))
            .constrain_to(screen)
            .show(ctx, |ui| {
                with_palette(theme, || {
                    let shadow = egui::Shadow { offset: [0, 6], blur: 24, spread: 0, color: Color32::from_black_alpha(110) };
                    let frame = egui::Frame::new().fill(theme.card).corner_radius(12).stroke((1.0, theme.line)).shadow(shadow);
                    frame.show(ui, |ui| {
                        ui.set_width(340.0);
                        let max = screen.height().min(680.0);
                        let scroll = egui::ScrollArea::vertical().max_height(max).min_scrolled_height(max);
                        scroll.show(ui, |ui| self.profile_card(ui, &u, theme.card));
                    });
                });
            });
        if area.response.clicked_elsewhere() || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.profile = None;
        }
    }

    /// Colonne de droite d'une conversation privée.
    pub(super) fn profile_side(&mut self, ctx: &egui::Context, u: &User) {
        self.fetch_profile(u.id);
        let theme = match self.store.profiles.get(&u.id).and_then(|p| p.theme) {
            Some(t) => card_palette(Some(t)),
            None => Palette { card: pal().foot, ..pal() },
        };
        egui::SidePanel::right("profil-dm")
            .exact_width(320.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(theme.card))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    with_palette(theme, || self.profile_card(ui, u, theme.card));
                });
            });
    }

    fn profile_card(&self, ui: &mut Ui, basic: &User, back: Color32) {
        adopt_palette(ui);
        let full = self.store.profiles.get(&basic.id);
        let u = full.map_or(basic, |p| &p.user);
        let width = ui.available_width();
        let has_banner = full.is_some_and(|p| p.banner.is_some());
        let height = if has_banner { width * 0.4 } else { 90.0 };
        let (banner, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
        let radius = egui::CornerRadius { nw: 12, ne: 12, sw: 0, se: 0 };
        ui.painter().rect_filled(banner, radius, rgb(full.and_then(|p| p.color).unwrap_or(0x5865f2)));
        if let Some(url) = full.and_then(|p| p.banner.clone()) {
            let mut img = egui::Image::new(url).corner_radius(radius).show_loading_spinner(false);
            // Recadre l'image au centre plutôt que de l'étirer.
            if let Some(size) = img.load_for_size(ui.ctx(), banner.size()).ok().and_then(|t| t.size()) {
                let k = (banner.width() / size.x).max(banner.height() / size.y);
                let part = banner.size() / (size * k);
                img = img.uv(egui::Rect::from_center_size(egui::pos2(0.5, 0.5), part));
            }
            img.maintain_aspect_ratio(false).paint_at(ui, banner);
        }
        let face = egui::Rect::from_min_size(banner.left_bottom() + egui::vec2(16.0, -42.0), egui::vec2(80.0, 80.0));
        ui.painter().circle_filled(face.center(), 46.0, back);
        paint_avatar_status(ui, face, u, self.store.status(u.id), back);
        let custom = self.store.presences.get(&u.id).map(|p| p.custom.as_str()).unwrap_or_default();
        if !custom.is_empty() {
            let g = line(ui, custom, 13.5, false, pal().text, width - 150.0);
            let at = banner.left_bottom() + egui::vec2(116.0, 10.0);
            let bubble = egui::Rect::from_min_size(at, g.size() + egui::vec2(20.0, 12.0));
            ui.painter().rect_filled(bubble, 12.0, pal().select);
            ui.painter().galley(at + egui::vec2(10.0, 6.0), g, pal().text);
        }
        ui.add_space(46.0);
        egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 16, top: 0, bottom: 16 }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.label(RichText::new(u.display()).size(20.0).family(bold()).color(pal().strong));
            let mine = self.store.me.id;
            let shown = match full {
                Some(p) => {
                    let real = p.badges.iter().map(|(name, icon)| Badge { name: name.clone(), icon: icon.clone() });
                    self.plugins.with_extra(real.collect(), u, mine)
                }
                None => self.plugins.badges(u, mine),
            };
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(RichText::new(&u.username).size(14.0));
                if let Some(p) = full.filter(|p| !p.pronouns.is_empty()) {
                    ui.label(RichText::new(format!("•  {}", p.pronouns)).size(14.0));
                }
                guild_tag(ui, u);
                // Sur la même ligne que le pseudo, comme Discord.
                for b in shown {
                    let img = egui::Image::new(b.icon).show_loading_spinner(false);
                    ui.add(img.fit_to_exact_size(egui::vec2(20.0, 20.0))).on_hover_text(b.name);
                }
            });
            ui.label(RichText::new(status_name(self.store.status(u.id))).size(13.0).color(pal().muted));
            match (full, self.profile_error.get(&u.id)) {
                (None, Some(e)) => {
                    ui.colored_label(RED, format!("Profil non chargé : {e}"));
                }
                (None, None) => {
                    ui.spinner();
                }
                _ => {}
            }
            if let Some(p) = full.filter(|p| !p.bio.is_empty()) {
                ui.add_space(8.0);
                markdown::show(ui, &p.bio, None, |s| self.mention(s, None));
            }
            heading(ui, "Membre depuis");
            ui.label(RichText::new(long_date(u.id)).size(14.0));
            self.roles(ui, u.id);
            let Some(p) = full else { return };
            if !p.accounts.is_empty() {
                heading(ui, "Comptes connectés");
                for (service, name) in &p.accounts {
                    ui.label(RichText::new(format!("{service} : {name}")).size(14.0));
                }
            }
            if u.id != mine && (p.mutual_friends > 0 || !p.mutual_guilds.is_empty()) {
                heading(ui, "En commun");
                let names: Vec<&str> =
                    p.mutual_guilds.iter().filter_map(|g| self.store.guilds.get(g)).map(|g| g.name.as_str()).collect();
                let s = |n: u64| if n > 1 { "s" } else { "" };
                let (f, g) = (p.mutual_friends, names.len() as u64);
                ui.label(RichText::new(format!("{f} ami{}, {g} serveur{}", s(f), s(g))).size(14.0))
                    .on_hover_text(names.join("\n"));
            }
            ui.add_space(12.0);
            if ui.button("Copier l'identifiant").clicked() {
                ui.ctx().copy_text(u.id.to_string());
            }
        });
    }

    fn roles(&self, ui: &mut Ui, user: Id) {
        let (Some(g), Some(m)) = (self.store.guilds.get(&self.guild), self.store.members.get(&(self.guild, user)))
        else {
            return;
        };
        let mut all: Vec<_> = m.roles.iter().filter_map(|r| g.roles.get(r)).collect();
        if all.is_empty() {
            return;
        }
        all.sort_by_key(|r| std::cmp::Reverse(r.position));
        heading(ui, "Rôles");
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
            for r in all {
                egui::Frame::new().fill(pal().select).corner_radius(6).inner_margin(egui::Margin::symmetric(7, 3)).show(
                    ui,
                    |ui| {
                        ui.horizontal(|ui| {
                            let (dot, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                            let color = if r.color == 0 { pal().muted } else { rgb(r.color) };
                            ui.painter().circle_filled(dot.center(), 5.0, color);
                            ui.label(RichText::new(&r.name).size(12.5));
                        });
                    },
                );
            }
        });
    }
}
