mod call;
mod chat;
mod login;
mod markdown;
mod settings;
mod sidebar;

use crate::{
    demo,
    model::*,
    net::{self, Cmd, Ev},
    plugins::{Outgoing, Plugins},
    store::Store,
    voice::{self, CallView, Hub, VoiceCmd},
};
use eframe::egui::{self, Color32, FontFamily, RichText, Ui};
use std::{
    collections::{HashMap, HashSet},
    sync::{mpsc, Arc},
    time::Instant,
};
use tokio::sync::mpsc::UnboundedSender;

pub const DARK: Color32 = Color32::from_rgb(30, 31, 34);
pub const SIDE: Color32 = Color32::from_rgb(43, 45, 49);
pub const MAIN: Color32 = Color32::from_rgb(49, 51, 56);
pub const FIELD: Color32 = Color32::from_rgb(56, 58, 64);
pub const TEXT: Color32 = Color32::from_rgb(219, 222, 225);
pub const MUTED: Color32 = Color32::from_rgb(148, 155, 164);
pub const ACCENT: Color32 = Color32::from_rgb(88, 101, 242);
pub const RED: Color32 = Color32::from_rgb(240, 98, 98);

pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Account,
    Extensions,
    Voice,
    About,
}

/// Actions demandées par l'affichage, appliquées une fois l'image dessinée.
enum Action {
    Guild(Id),
    Open(Id),
    Older(Id),
    Send,
    Reply(Id),
    StartEdit(Id),
    Delete(Id),
    Forget(Id),
    Profile(User),
    Settings(Option<Tab>),
    Typing,
    Logout,
    Voice(VoiceCmd),
    /// Appeler une conversation privée.
    Call(Id),
    Decline(Id),
    Mute,
    Deafen,
    PickShare,
}

#[derive(Default)]
struct Composer {
    text: String,
    reply: Option<Id>,
    edit: Option<Id>,
    focus: bool,
}

pub struct App {
    store: Store,
    plugins: Plugins,
    cmd: UnboundedSender<Cmd>,
    events: mpsc::Receiver<Ev>,
    demo: bool,
    login: login::Login,
    connecting: bool,
    status: String,
    error: Option<(String, Instant)>,
    guild: Id,
    last_channel: HashMap<Id, Id>,
    composer: Composer,
    history_error: HashMap<Id, String>,
    loading: HashSet<Id>,
    at_start: HashSet<Id>,
    last_typing: Option<Instant>,
    profile: Option<User>,
    settings: Option<Tab>,
    search: String,
    hub: Arc<Hub>,
    voice_path: Option<std::path::PathBuf>,
    call: Option<CallView>,
    call_ui: call::CallUi,
    #[cfg(debug_assertions)]
    shot: Option<(String, Instant, bool)>,
    #[cfg(debug_assertions)]
    click_step: u32,
}

fn keychain() -> Option<keyring::Entry> {
    keyring::Entry::new("FaultCord", "discord").ok()
}

impl App {
    pub fn new(cc: &eframe::CreationContext, demo: bool) -> Self {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        theme(&cc.egui_ctx);
        let dir = dirs::config_dir().map(|d| d.join("FaultCord")).filter(|_| !demo);
        let voice_path = dir.as_ref().map(|d| d.join("voice.json"));
        let hub = Hub::new(cc.egui_ctx.clone(), voice::Config::load(voice_path.as_ref()));
        let (cmd, events) = net::spawn(cc.egui_ctx.clone(), hub.clone());
        let config = dir.map(|d| d.join("extensions.json"));
        let mut app = Self {
            store: Store::default(),
            plugins: Plugins::new(config),
            cmd,
            events,
            demo,
            login: Default::default(),
            connecting: false,
            status: String::new(),
            error: None,
            guild: 0,
            last_channel: HashMap::new(),
            composer: Composer::default(),
            history_error: HashMap::new(),
            loading: HashSet::new(),
            at_start: HashSet::new(),
            last_typing: None,
            profile: None,
            settings: None,
            search: String::new(),
            hub,
            voice_path,
            call: None,
            call_ui: Default::default(),
            #[cfg(debug_assertions)]
            shot: std::env::var("FAULTCORD_SHOT").ok().map(|p| (p, Instant::now(), false)),
            #[cfg(debug_assertions)]
            click_step: 0,
        };
        if demo {
            app.start_demo();
        } else if let Some(t) = keychain().and_then(|k| k.get_password().ok()) {
            app.connect(t);
        } else {
            app.send(Cmd::StartQr);
        }
        app
    }

    fn start_demo(&mut self) {
        self.store.handle("READY", &demo::ready(), &self.plugins);
        self.store.add_history(demo::GENERAL, &demo::history());
        self.store.loaded.extend(self.store.channels.keys().copied());
        self.guild = demo::GUILD;
        self.open(demo::GENERAL);
        for (e, d) in demo::live_events() {
            self.store.handle(e, &d, &self.plugins);
        }
        #[cfg(debug_assertions)]
        for e in &mut self.plugins.entries {
            if e.plugin.name() == "FakeBadges" {
                e.plugin.load(&serde_json::json!({"chosen": ["Nitro", "Staff Discord"]}));
            }
        }
        #[cfg(debug_assertions)]
        match std::env::var("FAULTCORD_VIEW").as_deref() {
            Ok("extensions") => self.settings = Some(Tab::Extensions),
            Ok("profil") => self.profile = Some(self.store.me.clone()),
            Ok("cache") => self.open(demo::STAFF),
            Ok("voix") => self.settings = Some(Tab::Voice),
            Ok("appel") => self.demo_call(),
            _ => {}
        }
    }

    fn send(&self, c: Cmd) {
        if !self.demo {
            let _ = self.cmd.send(c);
        }
    }
    fn connect(&mut self, token: String) {
        self.connecting = true;
        self.send(Cmd::Connect(token));
    }
    fn fail(&mut self, e: String) {
        self.error = Some((e, Instant::now()));
    }
    fn save_plugins(&mut self) {
        if let Err(e) = self.plugins.save() {
            self.fail(format!("Réglages non enregistrés : {e}"));
        }
    }

    fn poll(&mut self) {
        for w in self.hub.take_warnings() {
            self.fail(w);
        }
        while let Ok(e) = self.events.try_recv() {
            match e {
                Ev::Qr(url) => self.login.set_qr(&url),
                Ev::QrScanned => self.login.scanned(),
                Ev::QrFailed(e) => self.login.fail(e),
                Ev::Token(t) => {
                    if keychain().is_none_or(|k| k.set_password(&t).is_err()) {
                        self.fail("Session non enregistrée : il faudra te reconnecter la prochaine fois.".into());
                    }
                    self.connect(t);
                }
                Ev::MfaNeeded { ticket, instance } => self.login.ask_code(ticket, instance),
                Ev::LoginFailed(e) => self.login.refused(e),
                Ev::Voice(v) => self.call = v,
                Ev::AuthFailed => {
                    self.logout();
                    self.login.fail("Discord a refusé cette session. Reconnecte-toi.".into());
                }
                Ev::Dispatch(t, d) => {
                    self.store.handle(&t, &d, &self.plugins);
                    if t == "READY" {
                        self.connecting = false;
                        self.at_start.clear();
                        self.loading.clear();
                        if self.guild != 0 {
                            self.send(Cmd::Subscribe(self.guild));
                        }
                        // Rouvrir un salon vocal y ferait entrer sans demande.
                        let open = self.store.open;
                        if self.store.channels.get(&open).is_some_and(Channel::is_text) {
                            self.open(open);
                        }
                    } else if t == "MESSAGE_CREATE" && id(&d["channel_id"]) == self.store.open {
                        self.ack();
                    }
                }
                Ev::Status(s) => self.status = s,
                Ev::History { channel, before, msgs } => {
                    self.loading.remove(&channel);
                    if msgs.len() < 50 {
                        self.at_start.insert(channel);
                    }
                    self.store.add_history(channel, &msgs);
                    if before.is_none() {
                        self.store.loaded.insert(channel);
                        if channel == self.store.open {
                            self.ack();
                        }
                    }
                }
                Ev::HistoryFailed { channel, error } => {
                    self.loading.remove(&channel);
                    self.history_error.insert(channel, error);
                }
                Ev::SendFailed { channel, content, error } => {
                    // On rend le texte pour ne pas le perdre.
                    if channel == self.store.open && self.composer.text.is_empty() {
                        self.composer.text = content;
                    }
                    self.fail(format!("Message non envoyé : {error}"));
                }
                Ev::Error(e) => self.fail(e),
            }
        }
    }

    fn ack(&mut self) {
        let c = self.store.open;
        self.store.unread.remove(&c);
        if let Some(m) = self.store.messages.get(&c).and_then(|m| m.keys().next_back()) {
            self.send(Cmd::Ack { channel: c, message: *m });
        }
    }

    fn open(&mut self, c: Id) {
        let Some(ch) = self.store.channels.get(&c) else { return };
        if ch.is_voice() && self.store.can_view(ch) {
            self.send(Cmd::Voice(VoiceCmd::Join { guild: ch.guild, channel: c }));
        }
        let readable = ch.is_text() && self.store.can_view(ch);
        self.last_channel.insert(ch.guild, c);
        if self.store.open != c {
            self.composer = Composer { focus: true, ..Default::default() };
        }
        self.store.open = c;
        self.history_error.remove(&c);
        if !readable {
            return;
        }
        if self.store.loaded.contains(&c) {
            self.ack();
        } else if self.loading.insert(c) {
            self.send(Cmd::History { channel: c, before: None });
        }
    }

    fn logout(&mut self) {
        self.send(Cmd::Logout);
        if !self.demo {
            if let Some(k) = keychain() {
                let _ = k.delete_credential();
            }
        }
        self.store = Store::default();
        self.composer = Composer::default();
        self.last_channel.clear();
        self.loading.clear();
        self.at_start.clear();
        self.history_error.clear();
        self.connecting = false;
        self.settings = None;
        self.profile = None;
        self.guild = 0;
        self.status.clear();
        self.login = Default::default();
        self.call = None;
        self.send(Cmd::StartQr);
    }

    fn apply(&mut self, a: Action) {
        let channel = self.store.open;
        match a {
            Action::Guild(g) => {
                self.guild = g;
                if g != 0 {
                    self.send(Cmd::Subscribe(g));
                }
                let c = self.last_channel.get(&g).copied().or_else(|| {
                    if g == 0 {
                        return None;
                    }
                    let all = self.store.guild_channels(g);
                    // Jamais un salon vocal : l'ouvrir ferait entrer dans l'appel.
                    all.iter().find(|c| c.is_text() && self.store.can_view(c)).map(|c| c.id)
                });
                match c {
                    Some(c) => self.open(c),
                    None => self.store.open = 0,
                }
            }
            Action::Open(c) => self.open(c),
            Action::Older(before) => {
                if self.loading.insert(channel) {
                    self.send(Cmd::History { channel, before: Some(before) });
                }
            }
            Action::Send => self.submit(),
            Action::Reply(m) => {
                self.composer.reply = Some(m);
                self.composer.edit = None;
                self.composer.focus = true;
            }
            Action::StartEdit(m) => {
                if let Some(msg) = self.store.messages.get(&channel).and_then(|c| c.get(&m)) {
                    self.composer =
                        Composer { text: msg.content.clone(), edit: Some(m), reply: None, focus: true };
                }
            }
            Action::Delete(message) => {
                if self.demo {
                    let d = serde_json::json!({"id": message.to_string(), "channel_id": channel.to_string()});
                    self.store.handle("MESSAGE_DELETE", &d, &self.plugins);
                }
                self.send(Cmd::Delete { channel, message });
            }
            Action::Forget(m) => {
                if let Some(c) = self.store.messages.get_mut(&channel) {
                    c.remove(&m);
                }
            }
            Action::Profile(u) => self.profile = Some(u),
            Action::Settings(t) => self.settings = t,
            Action::Typing => {
                if !self.plugins.block_typing()
                    && self.last_typing.is_none_or(|t| t.elapsed().as_secs() >= 8)
                {
                    self.last_typing = Some(Instant::now());
                    self.send(Cmd::Typing(channel));
                }
            }
            Action::Logout => self.logout(),
            Action::Voice(c) => {
                if self.demo && matches!(c, VoiceCmd::Leave) {
                    self.call = None;
                }
                self.send(Cmd::Voice(c));
            }
            Action::Call(c) => {
                self.send(Cmd::Voice(VoiceCmd::Join { guild: 0, channel: c }));
                if !self.store.calls.contains_key(&c) {
                    self.send(Cmd::Ring(c));
                }
            }
            Action::Decline(c) => self.send(Cmd::StopRinging(c)),
            Action::Mute => self.toggle(false),
            Action::Deafen => self.toggle(true),
            Action::PickShare => self.call_ui.open_picker(),
        }
    }

    fn submit(&mut self) {
        let content = self.composer.text.trim().to_owned();
        if content.is_empty() {
            return;
        }
        let channel = self.store.open;
        let mut msg = Outgoing { content, reply_to: self.composer.reply, ping_reply: true };
        self.plugins.before_send(&mut msg);
        let edit = self.composer.edit;
        self.composer = Composer { focus: true, ..Default::default() };
        self.last_typing = None;
        if self.demo {
            self.demo_send(edit, &msg);
        } else if let Some(message) = edit {
            self.send(Cmd::Edit { channel, message, content: msg.content });
        } else {
            let guild = self.store.channels.get(&channel).map_or(0, |c| c.guild);
            self.send(Cmd::Send { guild, channel, msg });
        }
    }

    fn demo_send(&mut self, edit: Option<Id>, msg: &Outgoing) {
        let now = ((chrono::Utc::now().timestamp_millis() - 1_420_070_400_000) as u64) << 22;
        let me = &self.store.me;
        let d = serde_json::json!({
            "id": edit.unwrap_or(now).to_string(), "channel_id": self.store.open.to_string(),
            "type": 0, "content": msg.content,
            "author": {"id": me.id.to_string(), "username": me.username, "global_name": me.global_name},
        });
        let event = if edit.is_some() { "MESSAGE_UPDATE" } else { "MESSAGE_CREATE" };
        self.store.handle(event, &d, &self.plugins);
    }

    fn profile_window(&mut self, ctx: &egui::Context) {
        let Some(u) = self.profile.clone() else { return };
        let modal = egui::Modal::new("profil".into())
            .frame(egui::Frame::new().fill(DARK).corner_radius(10).inner_margin(20))
            .show(ctx, |ui| {
                ui.set_width(300.0);
                avatar(ui, &u, 80.0);
                ui.add_space(8.0);
                ui.label(RichText::new(u.display()).size(20.0).family(bold()).color(Color32::WHITE));
                ui.label(RichText::new(&u.username).color(MUTED));
                ui.add_space(6.0);
                badges(ui, &self.plugins, &u, self.store.me.id, 24.0);
                ui.add_space(6.0);
                ui.label(RichText::new(format!("Compte créé le {}", date(u.id, "%d/%m/%Y"))).color(MUTED));
            });
        if modal.should_close() {
            self.profile = None;
        }
    }

    #[cfg(debug_assertions)]
    fn screenshot(&mut self, ctx: &egui::Context) {
        let Some((path, start, asked)) = &mut self.shot else { return };
        ctx.request_repaint();
        if !*asked && start.elapsed().as_secs() >= 5 {
            *asked = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
        }
        let img = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(img) = img {
            let (w, h) = (img.size[0] as u32, img.size[1] as u32);
            image::save_buffer(path, img.as_raw(), w, h, image::ColorType::Rgba8).expect("capture");
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

impl eframe::App for App {
    /// Essais automatisés : `FAULTCORD_CLICK=x,y,left|right` clique après 2 s.
    #[cfg(debug_assertions)]
    fn raw_input_hook(&mut self, _: &egui::Context, raw: &mut egui::RawInput) {
        let Some((_, start, _)) = &self.shot else { return };
        let Ok(click) = std::env::var("FAULTCORD_CLICK") else { return };
        let p: Vec<&str> = click.split(',').collect();
        let pos = egui::pos2(p[0].parse().unwrap(), p[1].parse().unwrap());
        let button =
            if p[2] == "right" { egui::PointerButton::Secondary } else { egui::PointerButton::Primary };
        if start.elapsed().as_millis() < 2000 {
            return;
        }
        self.click_step += 1;
        if self.click_step == 1 {
            raw.events.push(egui::Event::PointerMoved(pos));
        } else if self.click_step == 4 || self.click_step == 6 {
            let (pressed, modifiers) = (self.click_step == 4, Default::default());
            raw.events.push(egui::Event::PointerButton { pos, button, pressed, modifiers });
        }
    }

    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.poll();
        #[cfg(debug_assertions)]
        self.screenshot(ctx);
        if !self.store.ready {
            return self.login_screen(ctx);
        }
        let mut actions = vec![];
        if !self.status.is_empty() {
            egui::TopBottomPanel::top("etat")
                .frame(egui::Frame::new().fill(Color32::from_rgb(150, 100, 20)).inner_margin(6))
                .show(ctx, |ui| ui.vertical_centered(|ui| ui.colored_label(Color32::WHITE, &self.status)));
        }
        if self.settings.is_some() {
            self.settings_screen(ctx, &mut actions);
        } else {
            self.sidebar(ctx, &mut actions);
            self.chat(ctx, &mut actions);
        }
        self.profile_window(ctx);
        self.call_windows(ctx, &mut actions);
        if let Some((e, at)) = &self.error {
            egui::Area::new("erreur".into())
                .anchor(egui::Align2::CENTER_TOP, [0.0, 16.0])
                .order(egui::Order::Tooltip)
                .show(ctx, |ui| {
                    egui::Frame::new()
                        .fill(Color32::from_rgb(140, 40, 45))
                        .corner_radius(6)
                        .inner_margin(10)
                        .show(ui, |ui| ui.colored_label(Color32::WHITE, e));
                });
            if at.elapsed().as_secs() >= 6 {
                self.error = None;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs(1));
            }
        }
        actions.into_iter().for_each(|a| self.apply(a));
    }
}

fn avatar(ui: &mut Ui, u: &User, size: f32) -> egui::Response {
    ui.add(
        egui::Image::new(u.avatar_url())
            .fit_to_exact_size(egui::vec2(size, size))
            .corner_radius((size / 2.0) as u8)
            .show_loading_spinner(false)
            .sense(egui::Sense::click()),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn badges(ui: &mut Ui, plugins: &Plugins, u: &User, me: Id, size: f32) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for b in plugins.badges(u, me) {
            ui.add(egui::Image::new(b.icon).fit_to_exact_size(egui::vec2(size, size))).on_hover_text(b.name);
        }
    });
}

fn date(id: Id, format: &str) -> String {
    chrono::DateTime::from_timestamp_millis(snowflake_ms(id))
        .map(|d| d.with_timezone(&chrono::Local).format(format).to_string())
        .unwrap_or_default()
}

fn theme(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    let mut fonts = egui::FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    let mut heavy = fallback.clone();
    for (name, file) in [("segoe", "segoeui.ttf"), ("segoe-bold", "seguisb.ttf"), ("symboles", "seguisym.ttf")] {
        let path = std::path::Path::new(r"C:\Windows\Fonts").join(file);
        let Ok(bytes) = std::fs::read(path) else { continue };
        fonts.font_data.insert(name.into(), Arc::new(egui::FontData::from_owned(bytes)));
        let normal = fonts.families.get_mut(&FontFamily::Proportional).unwrap();
        match name {
            "segoe" => normal.insert(0, name.into()),
            "segoe-bold" => heavy.insert(0, name.into()),
            _ => {
                normal.push(name.into());
                heavy.push(name.into());
            }
        }
    }
    fonts.families.insert(bold(), heavy);
    ctx.set_fonts(fonts);
    ctx.all_styles_mut(|s| {
        for (k, f) in s.text_styles.iter_mut() {
            f.size = match k {
                egui::TextStyle::Small => 12.0,
                egui::TextStyle::Heading => 20.0,
                _ => 15.0,
            };
        }
        let v = &mut s.visuals;
        v.panel_fill = MAIN;
        v.window_fill = DARK;
        v.extreme_bg_color = DARK;
        v.override_text_color = None;
        v.widgets.noninteractive.fg_stroke.color = TEXT;
        v.widgets.inactive.fg_stroke.color = TEXT;
        v.hyperlink_color = Color32::from_rgb(0, 168, 252);
        v.selection.bg_fill = Color32::from_rgb(68, 71, 84);
        v.selection.stroke.color = Color32::WHITE;
        s.spacing.button_padding = egui::vec2(10.0, 5.0);
    });
}
