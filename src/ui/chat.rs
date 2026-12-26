use super::{markdown::Seg, *};

impl App {
    pub(super) fn chat(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let channel = self.store.channels.get(&self.store.open).cloned();
        let frame = egui::Frame::new().fill(pal().main);
        let Some(c) = channel else {
            egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
                ui.centered_and_justified(|ui| ui.label(RichText::new("Choisis une conversation").color(pal().muted)));
            });
            return;
        };
        egui::TopBottomPanel::top("titre").show_separator_line(false).exact_height(48.0).frame(frame).show(ctx, |ui| {
            self.title_bar(ui, &c, actions);
        });
        let single = c.recipients.first().filter(|_| c.kind == 1).cloned();
        if let Some(u) = single.filter(|_| ctx.screen_rect().width() >= 1100.0) {
            self.profile_side(ctx, &u, actions);
        }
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
                .frame(egui::Frame::new().fill(pal().rail).inner_margin(12))
                .show(ctx, |ui| self.call_grid(ui, &c, actions));
        }
        if !c.is_text() {
            egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
                ui.centered_and_justified(|ui| {
                    ui.label(RichText::new("Ce type de salon (forum…) n'est pas encore pris en charge.").color(pal().muted));
                });
            });
            return;
        }
        self.members_side(ctx, &c, actions);
        egui::TopBottomPanel::bottom("saisie")
            .show_separator_line(false)
            .frame(frame.inner_margin(egui::Margin { left: 12, right: 12, top: 4, bottom: 12 }))
            .show(ctx, |ui| self.composer(ui, &c, actions));
        egui::CentralPanel::default()
            .frame(frame)
            .show(ctx, |ui| self.messages(ui, &c, actions));
    }

    fn title_bar(&self, ui: &mut Ui, c: &Channel, actions: &mut Vec<Action>) {
        let bar = ui.max_rect();
        ui.painter().hline(bar.x_range(), bar.bottom(), (1.0, pal().line));
        ui.horizontal_centered(|ui| {
            ui.add_space(16.0);
            match c.recipients.first().filter(|_| c.kind == 1) {
                Some(u) => {
                    let (rect, r) = ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::click());
                    paint_avatar_status(ui, rect, u, self.store.status(u.id), pal().main);
                    if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        actions.push(Action::Profile(u.clone()));
                    }
                }
                None if c.guild == 0 => {
                    ui.label(icon(ic::CHAT, 18.0).color(pal().muted));
                }
                None if c.is_voice() => {
                    ui.label(icon(ic::SPEAKER, 18.0).color(pal().muted));
                }
                None => {
                    ui.label(RichText::new("#").size(22.0).color(pal().muted));
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(12.0);
                if icon_button(ui, ic::SEARCH, pal().muted, false, "Aller à… (Ctrl+K)").clicked() {
                    actions.push(Action::Search);
                }
                if self.has_members(c) && ui.ctx().screen_rect().width() >= members::MEMBERS_MIN_WIDTH {
                    let (tip, color) = if self.hide_members {
                        ("Afficher les membres", pal().muted)
                    } else {
                        ("Masquer les membres", pal().strong)
                    };
                    if icon_button(ui, ic::PEOPLE, color, false, tip).clicked() {
                        actions.push(Action::ToggleMembers);
                    }
                }
                if c.guild == 0 && self.call.as_ref().is_none_or(|v| v.channel != c.id) {
                    let ongoing = self.store.calls.contains_key(&c.id);
                    let (tip, color) =
                        if ongoing { ("Rejoindre l'appel", GREEN) } else { ("Appeler", pal().text) };
                    if icon_button(ui, ic::PHONE, color, false, tip).clicked() {
                        actions.push(Action::Call(c.id));
                    }
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let name = RichText::new(&c.name).size(16.0).family(bold()).color(pal().strong);
                    ui.add(egui::Label::new(name).truncate());
                    if !c.topic.is_empty() {
                        ui.label(RichText::new("•").color(pal().muted));
                        let topic = RichText::new(c.topic.replace('\n', " ")).size(14.0).color(pal().muted);
                        ui.add(egui::Label::new(topic).truncate()).on_hover_text(&c.topic);
                    }
                });
            });
        });
    }

    /// Début d'une conversation.
    fn welcome(&self, ui: &mut Ui, c: &Channel) {
        egui::Frame::new().inner_margin(16).show(ui, |ui| {
            match c.recipients.first().filter(|_| c.kind == 1) {
                Some(u) => {
                    avatar(ui, u, 80.0);
                    ui.label(RichText::new(u.display()).size(28.0).family(bold()).color(pal().strong));
                    ui.label(RichText::new(format!("Début de ta conversation avec {}.", u.display())).color(pal().muted));
                }
                None => {
                    let title = format!("Bienvenue dans {}{}", if c.guild == 0 { "" } else { "#" }, c.name);
                    ui.label(RichText::new(title).size(28.0).family(bold()).color(pal().strong));
                    ui.label(RichText::new("C'est le tout début de ce salon.").color(pal().muted));
                }
            }
        });
    }

    fn hidden_channel(&self, ui: &mut Ui, c: &Channel) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.28);
            ui.label(icon(ic::LOCK, 44.0));
            ui.label(RichText::new("Salon caché").size(22.0).family(bold()).color(pal().strong));
            ui.label(RichText::new("Tu n'y as pas accès : Discord n'envoie pas ses messages.").color(pal().muted));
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
        self.sending_bars(ui, c.id, actions);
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
                    }).color(pal().muted));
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
        egui::Frame::new().fill(pal().field).stroke((1.0, pal().line)).corner_radius(8).inner_margin(10).show(ui, |ui| {
            self.attached(ui);
            ui.horizontal_top(|ui| {
            if self.can_attach() {
                self.attach_button(ui);
            } else {
                ui.add_space(6.0);
            }
            let newline = egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, egui::Key::Enter);
            let r = egui::ScrollArea::vertical()
                .max_height(180.0)
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut self.composer.text)
                            .hint_text(if c.guild == 0 { format!("Envoyer un message à @{}", c.name) } else { format!("Envoyer un message dans #{}", c.name) })
                            .desired_rows(1)
                            .desired_width(f32::INFINITY)
                            .frame(false)
                            .margin(egui::Margin::symmetric(0, 6))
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
        });
    }

    fn messages(&self, ui: &mut Ui, c: &Channel, actions: &mut Vec<Action>) {
        egui::ScrollArea::vertical()
            .id_salt(c.id)
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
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
                        ui.vertical_centered(|ui| {
                            ui.add_space(40.0);
                            ui.add(egui::Spinner::new().size(28.0));
                            ui.label(RichText::new("Chargement des messages…").color(pal().muted));
                        });
                    }
                    return;
                };
                if self.loading.contains(&c.id) {
                    ui.vertical_centered(|ui| ui.spinner());
                } else if self.demo || self.at_start.contains(&c.id) {
                    self.welcome(ui, c);
                } else {
                    if let Some(first) = msgs.keys().next() {
                        ui.vertical_centered(|ui| {
                            if ui.button("Charger les messages plus anciens").clicked() {
                                actions.push(Action::Older(*first));
                            }
                        });
                    }
                }
                let masked = |m: &Message| self.store.is_masked(m.author.id) && !self.toggled.contains(&m.id);
                let mut prev: Option<&Message> = None;
                for m in msgs.values() {
                    let new_day = prev.is_none_or(|p| local(p.id).date_naive() != local(m.id).date_naive());
                    if new_day {
                        day(ui, m.id);
                    }
                    if masked(m) {
                        ui.horizontal(|ui| {
                            ui.add_space(72.0);
                            ui.label(RichText::new("Message masqué").size(13.0).color(pal().muted));
                            if ui.link(RichText::new("Afficher").size(13.0)).clicked() {
                                actions.push(Action::Toggle(m.id));
                            }
                        });
                        prev = Some(m);
                        continue;
                    }
                    // Messages rapprochés du même auteur : un seul en-tête.
                    let grouped = !new_day
                        && m.reply.is_none()
                        && prev.is_some_and(|p| system_text(p.kind).is_none() && !masked(p))
                        && system_text(m.kind).is_none()
                        && prev.is_some_and(|p| {
                            p.author.id == m.author.id && snowflake_ms(m.id) - snowflake_ms(p.id) < 420_000
                        });
                    self.message(ui, m, c.guild, grouped, actions);
                    prev = Some(m);
                }
                ui.add_space(12.0);
            });
    }

    fn message(&self, ui: &mut Ui, m: &Message, guild: Id, grouped: bool, actions: &mut Vec<Action>) {
        if !grouped {
            ui.add_space(14.0);
        }
        let mine = m.author.id == self.store.me.id;
        let tint = m.deleted.then_some(RED);
        let (name, color) = self.store.look(guild, &m.author);
        let name = m.nick.clone().unwrap_or(name);
        // Le clic droit sur la photo ou le pseudo ouvre le menu de la personne, pas celui du message.
        let on_person = std::cell::Cell::new(false);
        let back = ui.painter().add(egui::Shape::Noop);
        let system = system_text(m.kind);
        let inner = egui::Frame::new()
            .inner_margin(egui::Margin { left: 16, right: 48, top: 2, bottom: 2 })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if let Some(what) = system {
                    ui.horizontal(|ui| {
                        ui.add_space(48.0);
                        ui.label(RichText::new(&name).family(bold()).color(pal().strong));
                        ui.label(RichText::new(what).color(pal().muted));
                        ui.label(RichText::new(when(m.id)).size(12.0).color(pal().muted));
                    });
                    return;
                }
                if let Some((who, what)) = &m.reply {
                    ui.horizontal(|ui| {
                        ui.add_space(20.0);
                        // Petit coude reliant la réponse à l'avatar.
                        let (r, _) = ui.allocate_exact_size(egui::vec2(20.0, 18.0), egui::Sense::hover());
                        let pen = egui::Stroke::new(2.0, pal().line);
                        ui.painter().vline(r.left(), r.center().y..=r.bottom() + 4.0, pen);
                        ui.painter().hline(r.left()..=r.right(), r.center().y, pen);
                        ui.label(RichText::new(who).size(13.5).family(bold()).color(pal().muted));
                        let what = if what.is_empty() { "Pièce jointe".into() } else { what.replace('\n', " ") };
                        ui.add(egui::Label::new(RichText::new(what).size(13.5).color(pal().muted)).truncate());
                    });
                }
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 16.0;
                    if grouped {
                        ui.add_space(56.0);
                    } else {
                        let r = avatar(ui, &m.author, 40.0);
                        on_person.set(on_person.get() || r.contains_pointer());
                        self.person_menu(&r, &m.author, guild, false, actions);
                        if r.clicked() {
                            actions.push(Action::Profile(m.author.clone()));
                        }
                    }
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6.0, 3.0);
                        if !grouped {
                            let on_name = self.header(ui, m, &name, color, guild, actions);
                            on_person.set(on_person.get() || on_name);
                        }
                        self.body(ui, m, tint, actions);
                        self.reactions(ui, m, actions);
                    });
                });
            });
        let r = inner.response;
        let pings = m.mentions.contains_key(&self.store.me.id) && !mine;
        let hovered = ui.rect_contains_pointer(r.rect);
        let fill = if m.deleted {
            Some(RED.gamma_multiply(0.14))
        } else if pings {
            Some(YELLOW.gamma_multiply(0.12))
        } else {
            hovered.then_some(if pal().light { pal().side } else { pal().hover.lerp_to_gamma(pal().field, 0.5) })
        };
        if let Some(f) = fill {
            ui.painter().set(back, egui::Shape::rect_filled(r.rect, 0.0, f));
        }
        if pings || m.deleted {
            let bar = egui::Rect::from_min_size(r.rect.min, egui::vec2(3.0, r.rect.height()));
            ui.painter().rect_filled(bar, 0.0, if m.deleted { RED } else { YELLOW });
        }
        if hovered && system.is_none() {
            if grouped {
                let at = egui::pos2(r.rect.left() + 36.0, r.rect.top() + 12.0);
                let font = egui::FontId::proportional(11.0);
                ui.painter().text(at, egui::Align2::CENTER_CENTER, date(m.id, "%H:%M"), font, pal().muted);
            }
            self.toolbar(ui, r.rect, m, mine, actions);
        }
        // Pas de clic capté sur toute la ligne : il volerait ceux des liens et avatars.
        let r = ui.interact(r.rect, ui.id().with(m.id), egui::Sense::hover());
        let open = r.contains_pointer() && !on_person.get() && ui.input(|i| i.pointer.secondary_clicked());
        let menu = egui::Popup::menu(&r)
            .open_memory(open.then_some(egui::SetOpenCommand::Bool(true)))
            .at_pointer_fixed();
        menu.show(|ui| {
            ui.set_width(210.0);
            ui.spacing_mut().button_padding.y = 4.0;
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
            if menu::item(ui, "Copier le texte") {
                ui.ctx().copy_text(m.content.clone());
            }
            if menu::item(ui, "Copier le lien du message") {
                let place = if guild == 0 { "@me".to_owned() } else { guild.to_string() };
                ui.ctx().copy_text(format!("https://discord.com/channels/{place}/{}/{}", m.channel, m.id));
            }
            if menu::item(ui, "Copier l'identifiant") {
                ui.ctx().copy_text(m.id.to_string());
            }
        });
    }

    /// Boutons rapides au survol d'un message.
    fn toolbar(&self, ui: &mut Ui, msg: egui::Rect, m: &Message, mine: bool, actions: &mut Vec<Action>) {
        let mut all = vec![];
        if m.deleted {
            all.push((ic::CLOSE, "Retirer de l'affichage", Action::Forget(m.id)));
        } else {
            if self.can_react(m) {
                all.push((ic::SMILE, "Ajouter une réaction", Action::PickEmoji(m.id, msg.right_top())));
            }
            all.push((ic::REPLY, "Répondre", Action::Reply(m.id)));
            if mine {
                all.push((ic::EDIT, "Modifier", Action::StartEdit(m.id)));
                all.push((ic::DELETE, "Supprimer", Action::Delete(m.id)));
            }
        }
        let size = egui::vec2(all.len() as f32 * 32.0 + 4.0, 32.0);
        // Reste dans la ligne du message, sinon le survol se perdrait en route.
        let bar = egui::Rect::from_min_size(egui::pos2(msg.right() - size.x - 16.0, msg.top() - 6.0), size);
        ui.painter().rect(bar, 8.0, pal().card, (1.0, pal().line), egui::StrokeKind::Inside);
        for (i, (glyph, tip, action)) in all.into_iter().enumerate() {
            let b = egui::Rect::from_min_size(bar.min + egui::vec2(2.0 + i as f32 * 32.0, 2.0), egui::vec2(32.0, 28.0));
            let r = ui.interact(b, ui.id().with((m.id, tip)), egui::Sense::click());
            if r.hovered() {
                ui.painter().rect_filled(b, 6.0, pal().select);
            }
            let color = if glyph == ic::DELETE { RED } else { pal().text };
            paint_icon(ui.painter(), b.center(), glyph, 14.0, color);
            if r.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                actions.push(action);
            }
        }
    }

    /// Renvoie vrai si la souris est sur le pseudo.
    fn header(&self, ui: &mut Ui, m: &Message, name: &str, color: Option<u32>, guild: Id, actions: &mut Vec<Action>) -> bool {
        ui.horizontal(|ui| {
            let name = self.plugins.display_name(&m.author, name);
            let color = color.map_or(pal().strong, readable);
            let label = egui::Label::new(RichText::new(name).family(bold()).color(color)).sense(egui::Sense::click());
            let r = ui.add(label).on_hover_cursor(egui::CursorIcon::PointingHand);
            if r.clicked() {
                actions.push(Action::Profile(m.author.clone()));
            }
            self.person_menu(&r, &m.author, guild, false, actions);
            guild_tag(ui, &m.author);
            if m.author.bot {
                ui.label(RichText::new(" APP ").size(11.0).color(Color32::WHITE).background_color(ACCENT));
            }
            ui.label(RichText::new(when(m.id)).size(12.0).color(pal().muted));
            r.contains_pointer()
        })
        .inner
    }

    /// Texte affiché pour une mention.
    pub(super) fn mention(&self, s: &Seg, m: Option<&Message>) -> String {
        match s {
            Seg::User(u) => {
                let near = m.and_then(|m| m.mentions.get(u)).map(String::as_str);
                let me = (*u == self.store.me.id).then(|| self.store.me.display());
                let known = self.store.users.get(u).map(User::display);
                format!("@{}", near.or(me).or(known).unwrap_or("inconnu"))
            }
            Seg::Channel(c) => {
                format!("#{}", self.store.channels.get(c).map_or("inconnu", |c| c.name.as_str()))
            }
            _ => "@rôle".into(),
        }
    }

    fn body(&self, ui: &mut Ui, m: &Message, tint: Option<Color32>, actions: &mut Vec<Action>) {
        let name = |s: &Seg| self.mention(s, Some(m));
        for old in &m.history {
            ui.label(RichText::new(format!("{old}  (avant modification)")).size(13.5).color(pal().muted).strikethrough());
        }
        if !m.content.is_empty() {
            markdown::show(ui, &m.content, tint, name);
        }
        self.invite_cards(ui, &m.content, actions);
        if m.deleted {
            ui.label(RichText::new("supprimé").size(12.0).color(RED));
        } else if m.edited {
            ui.label(RichText::new("(modifié)").size(12.0).color(pal().muted));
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
            egui::Frame::new().fill(pal().card).stroke((1.0, pal().line)).corner_radius(6).inner_margin(12).show(ui, |ui| {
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

/// Trait et date entre deux journées.
fn day(ui: &mut Ui, id: Id) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), egui::Sense::hover());
    let y = rect.center().y + 6.0;
    let g = line(ui, &long_date(id), 12.0, true, pal().muted, 300.0);
    let half = g.size().x / 2.0 + 8.0;
    ui.painter().hline(rect.left() + 16.0..=rect.center().x - half, y, (1.0, pal().line));
    ui.painter().hline(rect.center().x + half..=rect.right() - 16.0, y, (1.0, pal().line));
    put_line(ui.painter(), rect.center().x - half + 8.0, y, g);
}

/// Phrase des messages générés par Discord ; `None` pour un message normal.
fn system_text(kind: u64) -> Option<&'static str> {
    Some(match kind {
        0 | 19 | 20 | 23 => return None,
        1 => "a ajouté quelqu'un au groupe.",
        2 => "a quitté le groupe ou retiré quelqu'un.",
        3 => "a lancé un appel.",
        4 => "a changé le nom du groupe.",
        5 => "a changé l'icône du groupe.",
        6 => "a épinglé un message.",
        7 => "a rejoint le serveur.",
        8..=11 => "a boosté le serveur !",
        18 => "a créé un fil.",
        _ => "a déclenché un message système.",
    })
}
