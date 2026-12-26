use super::{markdown::Seg, *};

impl App {
    pub(super) fn chat(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let channel = self.store.channels.get(&self.store.open).cloned();
        let frame = egui::Frame::new().fill(MAIN);
        let Some(c) = channel else {
            egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
                ui.centered_and_justified(|ui| ui.label(RichText::new("Choisis une conversation").color(MUTED)));
            });
            return;
        };
        egui::TopBottomPanel::top("titre").frame(frame.inner_margin(12)).show(ctx, |ui| {
            ui.horizontal(|ui| {
                let sign = if c.guild == 0 { "@" } else { "#" };
                ui.label(RichText::new(sign).size(18.0).color(MUTED));
                ui.label(RichText::new(&c.name).size(16.0).family(bold()).color(Color32::WHITE));
                if c.guild == 0 && self.call.as_ref().is_none_or(|v| v.channel != c.id) {
                    let ongoing = self.store.calls.contains_key(&c.id);
                    if ui.button(if ongoing { "📞 Rejoindre l'appel" } else { "📞 Appeler" }).clicked() {
                        actions.push(Action::Call(c.id));
                    }
                }
                if !c.topic.is_empty() {
                    ui.separator();
                    let topic = c.topic.replace('\n', " ");
                    ui.add(egui::Label::new(RichText::new(topic).color(MUTED)).truncate());
                }
            });
        });
        if !self.store.can_view(&c) {
            egui::CentralPanel::default().frame(frame).show(ctx, |ui| self.hidden_channel(ui, &c));
            return;
        }
        if c.is_voice() {
            egui::CentralPanel::default().frame(frame.inner_margin(16)).show(ctx, |ui| self.call_grid(ui, &c, actions));
            return;
        }
        if self.call.as_ref().is_some_and(|v| v.channel == c.id) {
            egui::TopBottomPanel::top("appel")
                .resizable(true)
                .default_height(300.0)
                .height_range(140.0..=ctx.screen_rect().height() * 0.7)
                .frame(egui::Frame::new().fill(DARK).inner_margin(12))
                .show(ctx, |ui| self.call_grid(ui, &c, actions));
        }
        if !c.is_text() {
            egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
                ui.centered_and_justified(|ui| {
                    ui.label(RichText::new("Ce type de salon (forum…) n'est pas encore pris en charge.").color(MUTED));
                });
            });
            return;
        }
        egui::TopBottomPanel::bottom("saisie")
            .show_separator_line(false)
            .frame(frame.inner_margin(egui::Margin { left: 16, right: 16, top: 4, bottom: 16 }))
            .show(ctx, |ui| self.composer(ui, &c, actions));
        egui::CentralPanel::default()
            .frame(frame.inner_margin(egui::Margin { left: 16, right: 4, top: 0, bottom: 0 }))
            .show(ctx, |ui| self.messages(ui, &c, actions));
    }

    fn hidden_channel(&self, ui: &mut Ui, c: &Channel) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.28);
            ui.label(RichText::new("🔒").size(44.0));
            ui.label(RichText::new("Salon caché").size(22.0).family(bold()).color(Color32::WHITE));
            ui.label(RichText::new("Tu n'y as pas accès : Discord n'envoie pas ses messages.").color(MUTED));
            ui.add_space(12.0);
            if c.last_message != 0 {
                ui.label(format!("Dernier message : {}", date(c.last_message, "%d/%m/%Y à %H:%M")));
            }
            let roles: Vec<&str> = self
                .store
                .guilds
                .get(&c.guild)
                .map(|g| {
                    c.overwrites
                        .iter()
                        .filter(|o| o.allow & VIEW_CHANNEL != 0)
                        .filter_map(|o| g.roles.get(&o.id))
                        .map(|r| r.name.as_str())
                        .collect()
                })
                .unwrap_or_default();
            if !roles.is_empty() {
                ui.label(format!("Rôles autorisés : {}", roles.join(", ")));
            }
        });
    }

    fn composer(&mut self, ui: &mut Ui, c: &Channel, actions: &mut Vec<Action>) {
        let target = self.composer.edit.or(self.composer.reply);
        if let Some(m) = target {
            let editing = self.composer.edit.is_some();
            let author = self.store.messages.get(&c.id).and_then(|x| x.get(&m)).map(|m| m.author_name().to_owned());
            let cancel = ui
                .horizontal(|ui| {
                    ui.label(RichText::new(if editing {
                        "Modification du message".into()
                    } else {
                        format!("Réponse à {}", author.unwrap_or_default())
                    }).color(MUTED));
                    ui.small_button("Annuler").clicked()
                })
                .inner;
            if cancel || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.composer.reply = None;
                if self.composer.edit.take().is_some() {
                    self.composer.text.clear();
                }
            }
        }
        egui::Frame::new().fill(FIELD).corner_radius(8).inner_margin(egui::Margin::symmetric(14, 11)).show(ui, |ui| {
            let newline = egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, egui::Key::Enter);
            let r = egui::ScrollArea::vertical()
                .max_height(180.0)
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut self.composer.text)
                            .hint_text(format!("Envoyer un message dans {}", c.name))
                            .desired_rows(1)
                            .desired_width(f32::INFINITY)
                            .frame(false)
                            .return_key(newline),
                    )
                })
                .inner;
            if std::mem::take(&mut self.composer.focus) {
                r.request_focus();
            }
            if r.changed() && !self.composer.text.is_empty() && self.composer.edit.is_none() {
                actions.push(Action::Typing);
            }
            if r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift) {
                actions.push(Action::Send);
            }
        });
    }

    fn messages(&self, ui: &mut Ui, c: &Channel, actions: &mut Vec<Action>) {
        egui::ScrollArea::vertical()
            .id_salt(c.id)
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add_space(12.0);
                if let Some(e) = self.history_error.get(&c.id) {
                    ui.horizontal(|ui| {
                        ui.colored_label(RED, format!("Messages non chargés : {e}"));
                        if ui.button("Réessayer").clicked() {
                            actions.push(Action::Open(c.id));
                        }
                    });
                }
                let Some(msgs) = self.store.messages.get(&c.id) else {
                    if self.loading.contains(&c.id) {
                        ui.spinner();
                    }
                    return;
                };
                if self.loading.contains(&c.id) {
                    ui.spinner();
                } else if !self.demo && !self.at_start.contains(&c.id) {
                    if let Some(first) = msgs.keys().next() {
                        if ui.button("Charger les messages plus anciens").clicked() {
                            actions.push(Action::Older(*first));
                        }
                    }
                }
                let mut prev: Option<&Message> = None;
                for m in msgs.values() {
                    // Messages rapprochés du même auteur : un seul en-tête.
                    let grouped = m.reply.is_none()
                        && prev.is_some_and(|p| {
                            p.author.id == m.author.id && snowflake_ms(m.id) - snowflake_ms(p.id) < 420_000
                        });
                    self.message(ui, m, grouped, actions);
                    prev = Some(m);
                }
                ui.add_space(12.0);
            });
    }

    fn message(&self, ui: &mut Ui, m: &Message, grouped: bool, actions: &mut Vec<Action>) {
        if !grouped {
            ui.add_space(12.0);
        }
        let tint = m.deleted.then_some(RED);
        let fill = if m.deleted { Color32::from_rgb(72, 44, 49) } else { Color32::TRANSPARENT };
        let r = egui::Frame::new()
            .fill(fill)
            .corner_radius(4)
            .inner_margin(egui::Margin::symmetric(4, 1))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if let Some((who, what)) = &m.reply {
                    ui.horizontal(|ui| {
                        ui.add_space(48.0);
                        let line = format!("↪ {who} : {}", what.replace('\n', " "));
                        ui.add(egui::Label::new(RichText::new(line).size(13.0).color(MUTED)).truncate());
                    });
                }
                ui.horizontal_top(|ui| {
                    if grouped {
                        ui.add_space(48.0);
                    } else if avatar(ui, &m.author, 40.0).clicked() {
                        actions.push(Action::Profile(m.author.clone()));
                    }
                    ui.vertical(|ui| {
                        if !grouped {
                            self.header(ui, m, actions);
                        }
                        self.body(ui, m, tint);
                    });
                });
            })
            .response;
        // Pas de clic capté sur toute la ligne : il volerait ceux des liens et avatars.
        let r = ui.interact(r.rect, ui.id().with(m.id), egui::Sense::hover());
        let open = r.contains_pointer() && ui.input(|i| i.pointer.secondary_clicked());
        let menu = egui::Popup::menu(&r)
            .open_memory(open.then_some(egui::SetOpenCommand::Bool(true)))
            .at_pointer_fixed();
        menu.show(|ui| {
            let mine = m.author.id == self.store.me.id;
            let mut item = |ui: &mut Ui, label: &str, a: Action| {
                if ui.button(label).clicked() {
                    actions.push(a);
                    ui.close();
                }
            };
            if m.deleted {
                item(ui, "Retirer de l'affichage", Action::Forget(m.id));
            } else {
                item(ui, "Répondre", Action::Reply(m.id));
                if mine {
                    item(ui, "Modifier", Action::StartEdit(m.id));
                }
                if mine {
                    item(ui, "Supprimer", Action::Delete(m.id));
                }
            }
            if ui.button("Copier le texte").clicked() {
                ui.ctx().copy_text(m.content.clone());
                ui.close();
            }
        });
    }

    fn header(&self, ui: &mut Ui, m: &Message, actions: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            let name = self.plugins.display_name(&m.author, m.author_name());
            let label = egui::Label::new(RichText::new(name).family(bold()).color(Color32::WHITE))
                .sense(egui::Sense::click());
            if ui.add(label).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                actions.push(Action::Profile(m.author.clone()));
            }
            if m.author.bot {
                ui.label(RichText::new(" APP ").size(11.0).color(Color32::WHITE).background_color(ACCENT));
            }
            for b in self.plugins.badges(&m.author, self.store.me.id) {
                ui.add(egui::Image::new(b.icon).fit_to_exact_size(egui::vec2(16.0, 16.0))).on_hover_text(b.name);
            }
            ui.label(RichText::new(date(m.id, "%d/%m/%Y %H:%M")).size(12.0).color(MUTED));
        });
    }

    fn body(&self, ui: &mut Ui, m: &Message, tint: Option<Color32>) {
        let name = |s: &Seg| match s {
            Seg::User(u) => {
                let known = m.mentions.get(u).map(String::as_str);
                let me = (*u == self.store.me.id).then(|| self.store.me.display());
                format!("@{}", known.or(me).unwrap_or("inconnu"))
            }
            Seg::Channel(c) => {
                format!("#{}", self.store.channels.get(c).map_or("inconnu", |c| c.name.as_str()))
            }
            _ => "@rôle".into(),
        };
        for old in &m.history {
            ui.label(RichText::new(format!("{old}  (avant modification)")).size(13.5).color(MUTED).strikethrough());
        }
        if !m.content.is_empty() {
            markdown::show(ui, &m.content, tint, name);
        } else if !matches!(m.kind, 0 | 19 | 20) {
            ui.label(RichText::new("Message système").italics().color(MUTED));
        }
        if m.deleted {
            ui.label(RichText::new("supprimé").size(12.0).color(RED));
        } else if m.edited {
            ui.label(RichText::new("(modifié)").size(12.0).color(MUTED));
        }
        for a in &m.attachments {
            match a.size {
                Some((w, h)) if w > 0.0 && h > 0.0 => {
                    let k = (400.0 / w).min(300.0 / h).min(1.0);
                    // Le CDN réduit l'image : moins de mémoire utilisée.
                    let sep = if a.preview.contains('?') { '&' } else { '?' };
                    let url = format!("{}{sep}width={}&height={}", a.preview, (w * k) as u32, (h * k) as u32);
                    let img = egui::Image::new(url)
                        .fit_to_exact_size(egui::vec2(w * k, h * k))
                        .corner_radius(6)
                        .sense(egui::Sense::click());
                    if ui.add(img).on_hover_text(&a.name).clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(&a.url));
                    }
                }
                _ => {
                    ui.hyperlink_to(&a.name, &a.url);
                }
            }
        }
        for (title, desc) in &m.embeds {
            egui::Frame::new().fill(SIDE).corner_radius(4).inner_margin(10).show(ui, |ui| {
                ui.set_max_width(480.0);
                if !title.is_empty() {
                    ui.label(RichText::new(title).family(bold()));
                }
                if !desc.is_empty() {
                    markdown::show(ui, desc, None, name);
                }
            });
        }
    }
}
