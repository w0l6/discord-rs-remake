use super::*;
use qrcode::{Color, QrCode};

#[derive(Default)]
pub struct Login {
    qr: Option<QrCode>,
    scanned: bool,
    error: Option<String>,
    token: String,
}
impl Login {
    pub fn set_qr(&mut self, url: &str) {
        *self = Self { qr: QrCode::new(url).ok(), token: std::mem::take(&mut self.token), ..Default::default() };
    }
    pub fn scanned(&mut self) {
        self.scanned = true;
    }
    pub fn fail(&mut self, e: String) {
        self.qr = None;
        self.scanned = false;
        self.error = Some(e);
    }
}

impl App {
    pub fn login_screen(&mut self, ctx: &egui::Context) {
        let (mut retry, mut manual, mut cancel) = (false, None, false);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(DARK)).show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() - 560.0).max(20.0) / 2.0);
                ui.label(RichText::new("FaultCord").size(34.0).family(bold()).color(Color32::WHITE));
                ui.add_space(14.0);
                if self.connecting {
                    ui.spinner();
                    ui.label(if self.status.is_empty() { "Connexion…" } else { &self.status });
                    ui.add_space(12.0);
                    cancel = ui.button("Annuler et changer de compte").clicked();
                    return;
                }
                let l = &mut self.login;
                if let Some(e) = &l.error {
                    ui.colored_label(RED, e);
                    ui.add_space(8.0);
                    retry = ui.button("Nouveau QR code").clicked();
                } else if l.scanned {
                    ui.spinner();
                    ui.label("Confirme la connexion sur ton téléphone.");
                } else if let Some(qr) = &l.qr {
                    draw_qr(ui, qr);
                    ui.add_space(10.0);
                    ui.label("Application Discord mobile > Paramètres > Scanner un code QR");
                } else {
                    ui.spinner();
                    ui.label("Préparation du QR code…");
                }
                ui.add_space(18.0);
                ui.collapsing("Se connecter avec un token", |ui| {
                    ui.label(RichText::new("Il donne un accès complet à ton compte : ne le partage jamais.").color(MUTED));
                    ui.add(egui::TextEdit::singleline(&mut l.token).password(true).desired_width(360.0));
                    if ui.add_enabled(!l.token.trim().is_empty(), egui::Button::new("Se connecter")).clicked() {
                        manual = Some(std::mem::take(&mut l.token).trim().to_owned());
                    }
                });
                ui.add_space(14.0);
                ui.label(
                    RichText::new("Client non officiel, contraire aux conditions de Discord : ton compte peut être suspendu.")
                        .small()
                        .color(MUTED),
                );
            });
        });
        if retry {
            self.login = Default::default();
            self.send(Cmd::StartQr);
        }
        if cancel {
            self.logout();
        }
        if let Some(t) = manual {
            if keychain().is_none_or(|k| k.set_password(&t).is_err()) {
                self.fail("Session non enregistrée.".into());
            }
            self.connect(t);
        }
    }
}

fn draw_qr(ui: &mut Ui, qr: &QrCode) {
    const MARGIN: usize = 3;
    let n = qr.width();
    let cell = 5.0;
    let side = (n + 2 * MARGIN) as f32 * cell;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 8.0, Color32::WHITE);
    for (i, c) in qr.to_colors().into_iter().enumerate() {
        if c == Color::Dark {
            let at = egui::vec2((i % n + MARGIN) as f32, (i / n + MARGIN) as f32) * cell;
            p.rect_filled(egui::Rect::from_min_size(rect.min + at, egui::vec2(cell, cell)), 0.0, Color32::BLACK);
        }
    }
}
