use super::*;
use qrcode::{Color, QrCode};

#[derive(Default)]
pub struct Login {
    qr: Option<QrCode>,
    scanned: bool,
    error: Option<String>,
    token: String,
    email: String,
    password: String,
    code: String,
    /// Ticket et session du second facteur en cours.
    mfa: Option<(String, String)>,
    busy: bool,
    refused: Option<String>,
}
impl Login {
    pub fn set_qr(&mut self, url: &str) {
        self.qr = QrCode::new(url).ok();
        self.scanned = false;
        self.error = None;
    }
    pub fn ask_code(&mut self, ticket: String, instance: String) {
        self.mfa = Some((ticket, instance));
        self.busy = false;
        self.refused = None;
    }
    pub fn refused(&mut self, e: String) {
        self.busy = false;
        self.refused = Some(e);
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
        let (mut retry, mut manual, mut cancel, mut submit) = (false, None, false, None);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(pal().main)).show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() - 700.0).max(20.0) / 2.0);
                ui.label(RichText::new("FaultCord").size(34.0).family(bold()).color(pal().strong));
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
                ui.scope(|ui| {
                    ui.set_max_width(320.0);
                    submit = l.form(ui);
                    ui.add_space(10.0);
                    ui.collapsing("Se connecter avec un token", |ui| {
                    ui.label(RichText::new("Il donne un accès complet à ton compte : ne le partage jamais.").color(pal().muted));
                    ui.add(egui::TextEdit::singleline(&mut l.token).password(true).desired_width(300.0));
                    if ui.add_enabled(!l.token.trim().is_empty(), egui::Button::new("Se connecter")).clicked() {
                        manual = Some(std::mem::take(&mut l.token).trim().to_owned());
                    }
                    });
                });
                ui.add_space(14.0);
                ui.label(
                    RichText::new("Client non officiel, contraire aux conditions de Discord : ton compte peut être suspendu.")
                        .small()
                        .color(pal().muted),
                );
            });
        });
        if retry {
            self.login = Default::default();
            self.send(Cmd::StartQr);
        }
        if let Some(c) = submit {
            self.send(c);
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

impl Login {
    /// E-mail et mot de passe, puis code de double authentification.
    fn form(&mut self, ui: &mut Ui) -> Option<Cmd> {
        ui.label(RichText::new("ou avec ton e-mail").color(pal().muted));
        let field = |ui: &mut Ui, text: &mut String, hint: &str, secret: bool| {
            ui.add(
                egui::TextEdit::singleline(text)
                    .hint_text(hint)
                    .password(secret)
                    .desired_width(f32::INFINITY)
                    .margin(8),
            );
        };
        if self.mfa.is_some() {
            field(ui, &mut self.code, "Code à 6 chiffres de ton application 2FA", false);
        } else {
            field(ui, &mut self.email, "E-mail ou téléphone", false);
            field(ui, &mut self.password, "Mot de passe", true);
        }
        if let Some(e) = &self.refused {
            ui.colored_label(RED, e);
        }
        let ready = match self.mfa {
            Some(_) => !self.code.trim().is_empty(),
            None => !self.email.trim().is_empty() && !self.password.is_empty(),
        };
        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
        let button = egui::Button::new(RichText::new("Se connecter").color(Color32::WHITE)).fill(ACCENT);
        let clicked = ui.add_enabled(ready && !self.busy, button).clicked();
        if self.mfa.is_some() && ui.small_button("Retour").clicked() {
            self.mfa = None;
            self.code.clear();
            return None;
        }
        if !ready || self.busy || !(clicked || enter) {
            return None;
        }
        self.busy = true;
        self.refused = None;
        Some(match &self.mfa {
            Some((t, i)) => Cmd::Mfa {
                ticket: t.clone(),
                instance: i.clone(),
                code: std::mem::take(&mut self.code).replace(' ', ""),
            },
            None => {
                Cmd::Login { email: self.email.trim().to_owned(), password: std::mem::take(&mut self.password) }
            }
        })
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
