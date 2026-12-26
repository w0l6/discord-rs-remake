//! Pièces jointes : choix, dépôt, collage, aperçu et progression.
use super::*;
use crate::upload::{human, Data, MAX_FILES};
use egui::vec2;

/// Message avec fichiers en route, ou dont l'envoi a échoué.
pub struct Sending {
    pub job: u64,
    pub guild: Id,
    pub channel: Id,
    pub msg: Outgoing,
    pub files: Vec<Upload>,
    pub done: u64,
    pub error: Option<String>,
}
impl Sending {
    fn total(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }
}

type Found = Vec<Result<Upload, String>>;
/// Reçoit les fichiers trouvés par les fenêtres et le presse-papiers.
pub struct Inbox(mpsc::Sender<Found>, mpsc::Receiver<Found>);
impl Default for Inbox {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self(tx, rx)
    }
}

impl App {
    pub(super) fn can_attach(&self) -> bool {
        let c = self.store.channels.get(&self.store.open);
        self.composer.edit.is_none() && c.is_some_and(|c| c.is_text() && self.store.can_attach(c))
    }

    /// Exécute `find` à part : une fenêtre de choix bloquerait l'affichage.
    fn find_files(&self, ctx: &egui::Context, find: impl FnOnce() -> Found + Send + 'static) {
        let (tx, ctx) = (self.inbox.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(find());
            ctx.request_repaint();
        });
    }

    fn attach(&mut self, found: Found) {
        if found.is_empty() {
            return;
        }
        if !self.can_attach() {
            return self.fail("Impossible de joindre un fichier ici.".into());
        }
        for f in found {
            match f {
                Ok(_) if self.composer.files.len() >= MAX_FILES => {
                    return self.fail(format!("{MAX_FILES} fichiers au maximum par message."));
                }
                Ok(f) => self.composer.files.push(f),
                Err(e) => self.fail(e),
            }
        }
        self.composer.focus = true;
    }

    /// Fichiers déposés, collés ou choisis depuis la dernière image.
    pub(super) fn collect_files(&mut self, ctx: &egui::Context) {
        while let Ok(found) = self.inbox.1.try_recv() {
            self.attach(found);
        }
        if self.settings.is_some() || self.find.is_some() {
            return;
        }
        let dropped: Vec<_> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        self.attach(dropped.into_iter().map(Upload::from_path).collect());
        // L'appui sur Ctrl+V est absorbé quand il n'y a pas de texte : on se fie au relâchement.
        let pasted = ctx.input(|i| {
            i.events.iter().any(|e| {
                matches!(e, egui::Event::Key { key: egui::Key::V, pressed: false, modifiers, .. } if modifiers.command)
            })
        });
        if pasted && self.can_attach() && self.emoji_pick.is_none() {
            self.find_files(ctx, Upload::from_clipboard);
        }
        if ctx.input(|i| !i.raw.hovered_files.is_empty()) && self.can_attach() {
            let layer = egui::LayerId::new(egui::Order::Foreground, "depot".into());
            let (p, all) = (ctx.layer_painter(layer), ctx.screen_rect());
            p.rect_filled(all, 0.0, Color32::from_black_alpha(170));
            let font = egui::FontId::new(24.0, bold());
            p.text(all.center(), egui::Align2::CENTER_CENTER, "Dépose tes fichiers ici", font, Color32::WHITE);
        }
    }

    pub(super) fn attach_button(&self, ui: &mut Ui) {
        if icon_button(ui, ic::ADD, pal().muted, false, "Joindre des fichiers").clicked() {
            self.find_files(ui.ctx(), || {
                let files = rfd::FileDialog::new().set_title("Joindre des fichiers").pick_files();
                files.unwrap_or_default().into_iter().map(Upload::from_path).collect()
            });
        }
    }

    /// Vignettes des fichiers prêts à partir.
    pub(super) fn attached(&mut self, ui: &mut Ui) {
        if self.composer.files.is_empty() {
            return;
        }
        let mut removed = None;
        egui::ScrollArea::horizontal().id_salt("fichiers").auto_shrink([false, true]).show(ui, |ui| {
            ui.horizontal(|ui| {
                for (i, f) in self.composer.files.iter().enumerate() {
                    let (rect, _) = ui.allocate_exact_size(vec2(148.0, 142.0), egui::Sense::hover());
                    ui.painter().rect(rect, 8.0, pal().card, (1.0, pal().line), egui::StrokeKind::Inside);
                    let view = egui::Rect::from_min_size(rect.min + vec2(8.0, 8.0), vec2(132.0, 86.0));
                    match preview(f) {
                        Some(img) => {
                            let img = img.show_loading_spinner(false).corner_radius(4);
                            let size = img.load_and_calc_size(ui, view.size()).unwrap_or(view.size());
                            img.paint_at(ui, egui::Rect::from_center_size(view.center(), size));
                        }
                        None => paint_icon(ui.painter(), view.center(), ic::FILE, 36.0, pal().muted),
                    }
                    let x = view.left();
                    put_line(ui.painter(), x, rect.top() + 107.0, line(ui, &f.name, 13.0, false, pal().text, 132.0));
                    let size = line(ui, &human(f.size), 11.5, false, pal().muted, 132.0);
                    put_line(ui.painter(), x, rect.top() + 126.0, size);
                    let b = egui::Rect::from_min_size(rect.right_top() + vec2(-32.0, 4.0), vec2(28.0, 28.0));
                    let r = ui.interact(b, ui.id().with(("retirer", i)), egui::Sense::click());
                    ui.painter().rect_filled(b, 6.0, if r.hovered() { pal().select } else { pal().card });
                    paint_icon(ui.painter(), b.center(), ic::DELETE, 14.0, RED);
                    if r.on_hover_text("Retirer").on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        removed = Some(i);
                    }
                }
            });
        });
        ui.add_space(8.0);
        if let Some(i) = removed {
            self.composer.files.remove(i);
        }
    }

    /// Envois en cours ou échoués dans ce salon, au-dessus de la saisie.
    pub(super) fn sending_bars(&self, ui: &mut Ui, channel: Id, actions: &mut Vec<Action>) {
        for s in self.sending.iter().filter(|s| s.channel == channel) {
            egui::Frame::new().fill(pal().card).stroke((1.0, pal().line)).corner_radius(8).inner_margin(10).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let what = match s.files.as_slice() {
                        [f] => f.name.clone(),
                        all => format!("{} fichiers", all.len()),
                    };
                    let (done, total) = (s.done.min(s.total()), s.total());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if s.error.is_some() {
                            if ui.button("Réessayer").clicked() {
                                actions.push(Action::Resend(s.job));
                            }
                            if ui.button("Abandonner").clicked() {
                                actions.push(Action::CancelUpload(s.job));
                            }
                        } else if done < total && ui.button("Annuler").clicked() {
                            // Une fois tout déposé, le message part : il serait trop tard.
                            actions.push(Action::CancelUpload(s.job));
                        }
                        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| match &s.error {
                            Some(e) => {
                                ui.add(egui::Label::new(RichText::new(format!("{what} : {e}")).color(RED)).wrap());
                            }
                            None => {
                                let text = format!("{what}  •  {} sur {}", human(done), human(total));
                                ui.add(egui::Label::new(RichText::new(text).size(13.5)).truncate());
                                let part = done as f32 / total.max(1) as f32;
                                ui.add(egui::ProgressBar::new(part).desired_height(6.0).fill(ACCENT));
                            }
                        });
                    });
                });
            });
            ui.add_space(6.0);
        }
    }

    pub(super) fn start_sending(&mut self, guild: Id, channel: Id, msg: Outgoing, files: Vec<Upload>) {
        self.next_job += 1;
        self.sending.push(Sending { job: self.next_job, guild, channel, msg, files, done: 0, error: None });
        self.run_job(self.next_job);
    }
    pub(super) fn run_job(&mut self, job: u64) {
        let Some(s) = self.sending.iter_mut().find(|s| s.job == job) else { return };
        (s.done, s.error) = (0, None);
        let c = Cmd::Send { guild: s.guild, channel: s.channel, msg: s.msg.clone(), files: s.files.clone(), job };
        self.send(c);
    }
    pub(super) fn cancel_job(&mut self, job: u64) {
        self.send(Cmd::CancelUpload(job));
        let Some(i) = self.sending.iter().position(|s| s.job == job) else { return };
        let s = self.sending.remove(i);
        // Rien de perdu : tout revient dans la saisie si elle est libre.
        let free = self.composer.text.is_empty() && self.composer.files.is_empty() && self.composer.edit.is_none();
        if free && s.error.is_none() && s.channel == self.store.open {
            self.composer =
                Composer { text: s.msg.content, reply: s.msg.reply_to, files: s.files, focus: true, ..Default::default() };
        }
    }

    #[cfg(debug_assertions)]
    pub(super) fn demo_files(&mut self) {
        let make = |name: &str, size| Upload { name: name.into(), size, data: Data::File("README.md".into()) };
        let mut png = std::io::Cursor::new(vec![]);
        let rgb = image::RgbImage::from_fn(320, 180, |x, y| image::Rgb([(x * 255 / 320) as u8, 120, y as u8]));
        rgb.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let png: Arc<[u8]> = png.into_inner().into();
        let shot = Upload { name: "capture.png".into(), size: png.len() as u64, data: Data::Memory(png) };
        self.composer.files = vec![shot, make("un nom de fichier vraiment long.pdf", 3_565_158)];
        for (done, error) in [(4 << 20, None), (0, Some("fichier trop lourd pour ton compte (10 Mo sans Nitro).".to_owned()))] {
            self.next_job += 1;
            let files = vec![make("vidéo.mp4", 9 << 20)];
            let (guild, channel) = (demo::GUILD, demo::GENERAL);
            self.sending.push(Sending { job: self.next_job, guild, channel, msg: Outgoing::default(), files, done, error });
        }
    }
}

fn preview(f: &Upload) -> Option<egui::Image<'static>> {
    // Au-delà, décoder l'image figerait l'affichage.
    if !f.is_image() || f.size > 20 << 20 {
        return None;
    }
    Some(match &f.data {
        Data::File(p) => egui::Image::new(format!("file://{}", p.display())),
        Data::Memory(b) => egui::Image::from_bytes(format!("bytes://{}", f.name), egui::load::Bytes::Shared(b.clone())),
    })
}
