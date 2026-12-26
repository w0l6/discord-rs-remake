use super::*;

impl App {
    pub(super) fn settings_screen(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some(tab) = self.settings else { return };
        egui::SidePanel::left("onglets")
            .exact_width(230.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(pal().side).inner_margin(16))
            .show(ctx, |ui| {
                ui.label(RichText::new("Paramètres").size(18.0).family(bold()).color(pal().strong));
                ui.add_space(10.0);
                for (t, name) in
                    [(Tab::Account, "Mon compte"), (Tab::Profile, "Profil"), (Tab::Extensions, "Extensions"), (Tab::Voice, "Voix et vidéo"), (Tab::About, "À propos")]
                {
                    let b = egui::Button::new(name).selected(tab == t).frame_when_inactive(tab == t).right_text("");
                    if ui.add_sized([ui.available_width(), 34.0], b).clicked() {
                        actions.push(Action::Settings(Some(t)));
                    }
                }
                ui.add_space(16.0);
                if ui.button("Fermer (Échap)").clicked() {
                    actions.push(Action::Settings(None));
                }
            });
        if self.profile.is_none() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            actions.push(Action::Settings(None));
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(pal().main).inner_margin(28)).show(ctx, |ui| {
            egui::ScrollArea::vertical().id_salt(tab as u8).auto_shrink([false, false]).show(ui, |ui| {
                ui.set_max_width(if tab == Tab::Profile { 900.0 } else { 720.0 });
                match tab {
                    Tab::Account => self.account(ui, actions),
                    Tab::Profile => self.edit_profile(ui, actions),
                    Tab::Extensions => self.extensions(ui),
                    Tab::Voice => self.voice_settings(ui, actions),
                    Tab::About => about(ui),
                }
            });
        });
    }

    fn account(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        title(ui, "Mon compte");
        let me = &self.store.me;
        ui.horizontal(|ui| {
            avatar(ui, me, 64.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(me.display()).size(18.0).family(bold()).color(pal().strong));
                ui.label(RichText::new(&me.username).color(pal().muted));
                badges(ui, self.plugins.badges(me, me.id), 20.0);
            });
        });
        ui.add_space(12.0);
        if ui.button("Modifier le profil").clicked() {
            actions.push(Action::Settings(Some(Tab::Profile)));
        }
        ui.add_space(20.0);
        if ui.button(RichText::new("Se déconnecter").color(RED)).clicked() {
            actions.push(Action::Logout);
        }
        ui.label(RichText::new("Efface la session enregistrée sur ce PC.").color(pal().muted));
    }

    fn extensions(&mut self, ui: &mut Ui) {
        title(ui, "Extensions");
        ui.add(
            egui::TextEdit::singleline(&mut self.search)
                .hint_text("Rechercher une extension")
                .desired_width(f32::INFINITY)
                .margin(10),
        );
        ui.add_space(10.0);
        let query = self.search.to_lowercase();
        let mut changed = false;
        for e in &mut self.plugins.entries {
            let (name, desc) = (e.plugin.name(), e.plugin.description());
            if !name.to_lowercase().contains(&query) && !desc.to_lowercase().contains(&query) {
                continue;
            }
            egui::Frame::new().fill(pal().card).stroke((1.0, pal().line)).corner_radius(8).inner_margin(14).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(name).size(16.0).family(bold()).color(pal().strong));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        changed |= switch(ui, &mut e.enabled, name);
                    });
                });
                ui.label(RichText::new(desc).color(pal().muted));
                if e.enabled && e.plugin.has_settings() {
                    ui.add_space(4.0);
                    egui::CollapsingHeader::new("Réglages").id_salt(name).default_open(name == "FakeBadges").show(
                        ui,
                        |ui| changed |= e.plugin.settings_ui(ui),
                    );
                }
            });
            ui.add_space(6.0);
        }
        if changed {
            self.save_plugins();
        }
    }
}

fn about(ui: &mut Ui) {
    title(ui, "À propos");
    ui.label(format!("FaultCord {}", env!("CARGO_PKG_VERSION")));
    ui.label("Client Discord natif en Rust, sans Electron. Projet non officiel, sans lien avec Discord Inc.");
}

pub(super) fn title(ui: &mut Ui, s: &str) {
    ui.label(RichText::new(s).size(24.0).family(bold()).color(pal().strong));
    ui.add_space(14.0);
}

fn switch(ui: &mut Ui, on: &mut bool, name: &str) -> bool {
    let (rect, mut r) = ui.allocate_exact_size(egui::vec2(42.0, 24.0), egui::Sense::click());
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, *on, name));
    let t = ui.ctx().animate_bool(r.id, *on);
    let color = if *on { Color32::from_rgb(35, 165, 90) } else { Color32::from_rgb(128, 132, 142) };
    ui.painter().rect_filled(rect, 12.0, color);
    let x = egui::lerp(rect.left() + 12.0..=rect.right() - 12.0, t);
    ui.painter().circle_filled(egui::pos2(x, rect.center().y), 9.0, Color32::WHITE);
    r.on_hover_cursor(egui::CursorIcon::PointingHand).changed()
}
