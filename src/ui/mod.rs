mod call;
mod chat;
mod edit;
mod files;
mod friends;
mod invite;
mod login;
mod markdown;
mod members;
mod menu;
mod profile;
mod quests;
mod reactions;
mod search;
mod settings;
mod share;
mod sidebar;
mod widgets;

use crate::{
    demo,
    model::*,
    net::{self, Cmd, Ev, Mod, QuestOp, Relate},
    plugins::{Badge, Outgoing, Plugins},
    store::Store,
    upload::Upload,
    voice::{self, CallView, Hub, VoiceCmd},
};
use eframe::egui::{self, Color32, FontFamily, RichText, Ui};
use std::{
    collections::{HashMap, HashSet},
    sync::{mpsc, Arc},
    time::Instant,
};
use tokio::sync::mpsc::UnboundedSender;
use widgets::*;

pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Account,
    Profile,
    Extensions,
    Voice,
    About,
}

/// Pages affichées à la place d'une conversation.
#[derive(PartialEq, Clone, Copy)]
enum Page {
    Friends,
    Quests,
}

/// Actions demandées par l'affichage, appliquées une fois l'image dessinée.
enum Action {
    Ask(menu::Ask),
    Moderate { guild: Id, user: User, op: Mod, reason: String },
    Mention(Id),
    MarkRead(Vec<Id>),
    SaveVoice,
    LoadInvite(String),
    Join(String),
    Page(Page),
    Search,
    /// Va à l'endroit choisi, quel que soit son serveur.
    Go(search::Target),
    Relate(Relate),
    LoadQuests,
    Quest(Id, QuestOp),
    SaveProfile { user: serde_json::Value, profile: serde_json::Value },
    /// Statut, puis texte personnalisé.
    Status(String, String),
    Guild(Id),
    Open(Id),
    /// Ouvre un dossier de serveurs ou replie une catégorie.
    Toggle(Id),
    Older(Id),
    Send,
    Reply(Id),
    StartEdit(Id),
    Delete(Id),
    Forget(Id),
    ToggleMembers,
    Resend(u64),
    CancelUpload(u64),
    React(Id, Emoji, bool),
    /// Ouvre le choix d'emoji pour ce message, à cet endroit.
    PickEmoji(Id, egui::Pos2),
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
    files: Vec<Upload>,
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
    /// Message en haut de l'écran ; vrai pour une bonne nouvelle.
    notice: Option<(String, Instant, bool)>,
    page: Option<Page>,
    find: Option<search::Search>,
    friends: friends::Friends,
    invites: invite::Invites,
    ask: Option<menu::Ask>,
    quests: quests::Quests,
    edit: edit::Edit,
    guild: Id,
    last_channel: HashMap<Id, Id>,
    composer: Composer,
    history_error: HashMap<Id, String>,
    loading: HashSet<Id>,
    at_start: HashSet<Id>,
    last_typing: Option<Instant>,
    profile: Option<User>,
    /// Endroit du clic qui a ouvert le profil.
    profile_at: egui::Pos2,
    /// Bord droit de la liste des salons.
    side_right: f32,
    profile_asked: HashSet<Id>,
    profile_error: HashMap<Id, String>,
    toggled: HashSet<Id>,
    emoji_pick: Option<reactions::Picker>,
    hide_members: bool,
    watched: Option<members::Watched>,
    want: Option<(members::Watched, Instant)>,
    inbox: files::Inbox,
    sending: Vec<files::Sending>,
    next_job: u64,
    theme: u64,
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
        setup_style(&cc.egui_ctx);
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
            notice: None,
            page: None,
            find: None,
            friends: Default::default(),
            invites: Default::default(),
            ask: None,
            quests: Default::default(),
            edit: Default::default(),
            guild: 0,
            last_channel: HashMap::new(),
            composer: Composer::default(),
            history_error: HashMap::new(),
            loading: HashSet::new(),
            at_start: HashSet::new(),
            last_typing: None,
            profile: None,
            profile_at: egui::Pos2::ZERO,
            side_right: 0.0,
            profile_asked: HashSet::new(),
            profile_error: HashMap::new(),
            toggled: HashSet::new(),
            emoji_pick: None,
            hide_members: false,
            watched: None,
            want: None,
            inbox: Default::default(),
            sending: vec![],
            next_job: 0,
            theme: 0,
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
            app.start_demo(&cc.egui_ctx);
        } else if let Some(t) = keychain().and_then(|k| k.get_password().ok()) {
            app.connect(t);
        } else {
            app.send(Cmd::StartQr);
        }
        app
    }

    fn start_demo(&mut self, #[allow(unused)] ctx: &egui::Context) {
        self.store.handle("READY", &demo::ready(), &self.plugins);
        self.store.add_history(demo::GENERAL, &demo::history());
        for v in demo::profiles() {
            let p = Profile::parse(&v);
            self.store.profiles.insert(p.user.id, p);
        }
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
        if let Some(t) = std::env::var("FAULTCORD_THEME").ok().and_then(|t| t.parse().ok()) {
            self.store.settings.theme = t;
        }
        #[cfg(debug_assertions)]
        match std::env::var("FAULTCORD_VIEW").as_deref() {
            Ok("amis") => self.apply(ctx, Action::Page(Page::Friends)),
            Ok("attente") => {
                self.apply(ctx, Action::Page(Page::Friends));
                self.friends.view = friends::View::Pending;
            }
            Ok("quetes") => self.apply(ctx, Action::Page(Page::Quests)),
            Ok("recherche") => self.find = Some(Default::default()),
            Ok("monprofil") => self.settings = Some(Tab::Profile),
            Ok("extensions") => self.settings = Some(Tab::Extensions),
            Ok("profil") => self.profile = Some(self.store.me.clone()),
            Ok("fichiers") => self.demo_files(),
            Ok("prive") => self.apply(ctx, Action::Guild(0)),
            Ok("cache") => self.open(demo::STAFF),
            Ok("voix") => self.settings = Some(Tab::Voice),
            Ok("appel") => self.demo_call(),
            Ok("monpartage") => self.demo_call(),
            Ok("partage" | "ecrans") => {
                self.demo_call();
                self.apply(ctx, Action::PickShare);
            }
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
        self.notice = Some((e, Instant::now(), false));
    }
    fn say(&mut self, s: String) {
        self.notice = Some((s, Instant::now(), true));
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
                Ev::Voice(v) => {
                    let id = |c: &Option<CallView>| c.as_ref().filter(|c| c.connected).map(|c| c.channel);
                    if id(&self.call) != id(&v) {
                        self.call_ui.since = id(&v).map(|_| Instant::now());
                    }
                    self.call = v;
                }
                Ev::Done(r) => match r {
                    Ok(s) => self.say(s),
                    Err(e) => self.fail(e),
                },
                Ev::AuthFailed => {
                    self.logout();
                    self.login.fail("Discord a refusé cette session. Reconnecte-toi.".into());
                }
                Ev::Dispatch(t, d) => {
                    self.store.handle(&t, &d, &self.plugins);
                    if t == "READY" {
                        self.connecting = false;
                        self.announce();
                        self.profile_asked.clear();
                        // Nouvelle session : Discord a oublié ce que l'on suivait.
                        self.watched = None;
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
                    } else if t == "GUILD_CREATE" {
                        self.finish_join();
                    } else if t == "QUESTS_USER_STATUS_UPDATE" {
                        let s = &d["user_status"];
                        self.quest_state(id(&s["quest_id"]), s);
                    } else if t == "MESSAGE_CREATE" && id(&d["channel_id"]) == self.store.open {
                        self.ack();
                    }
                }
                Ev::Status(s) => self.status = s,
                Ev::Invite(code, r) => self.invite_loaded(code, r),
                Ev::Joined(code, r) => self.joined(code, r),
                Ev::Asked(r) => self.asked(r),
                Ev::DmOpened(v) => {
                    self.store.handle("CHANNEL_CREATE", &v, &self.plugins);
                    self.go(search::Target::Channel(id(&v["id"])));
                }
                Ev::MyProfile(r) => self.my_profile(r.map(|v| Profile::parse(&v))),
                Ev::ProfileSaved(r) => self.profile_saved(r),
                Ev::StatusSaved(r) => self.status_saved(r),
                Ev::Quests(r) => {
                    self.quests.loading = false;
                    self.quests.all = Some(r.map(|v| crate::quests::Quest::list(&v)));
                }
                Ev::Quest { quest, op, result } => self.quest_done(quest, op, result),
                Ev::Profile { user, data: Ok(v) } => {
                    self.store.profiles.insert(user, Profile::parse(&v));
                }
                Ev::Profile { user, data: Err(e) } => {
                    self.profile_error.insert(user, e);
                }
                Ev::History { channel, before, msgs } => {
                    self.loading.remove(&channel);
                    if msgs.len() < 50 {
                        self.at_start.insert(channel);
                    }
                    self.store.add_history(channel, &msgs);
                    self.ask_members(channel);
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
                Ev::Uploaded { job, done } => {
                    if let Some(s) = self.sending.iter_mut().find(|s| s.job == job) {
                        s.done = done;
                    }
                }
                Ev::UploadEnd { job, result: Ok(()) } => self.sending.retain(|s| s.job != job),
                Ev::UploadEnd { job, result: Err(e) } => {
                    if let Some(s) = self.sending.iter_mut().find(|s| s.job == job) {
                        s.error = Some(e);
                    }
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

    /// Pseudos et couleurs des auteurs que l'on ne connaît pas encore.
    fn ask_members(&self, channel: Id) {
        let guild = self.store.channels.get(&channel).map_or(0, |c| c.guild);
        let Some(msgs) = self.store.messages.get(&channel).filter(|_| guild != 0) else { return };
        let unknown = |u: &Id| !self.store.members.contains_key(&(guild, *u));
        let users: HashSet<Id> = msgs.values().map(|m| m.author.id).filter(unknown).collect();
        if !users.is_empty() {
            self.send(Cmd::Members { guild, users: users.into_iter().take(100).collect() });
        }
    }

    fn ack(&mut self) {
        let c = self.store.open;
        // Rien de nouveau : inutile d'écrire à Discord à chaque ouverture.
        if !self.store.unread.remove(&c) && !self.store.mentions.contains_key(&c) {
            return;
        }
        self.store.mentions.remove(&c);
        if let Some(m) = self.store.messages.get(&c).and_then(|m| m.keys().next_back()) {
            self.send(Cmd::Ack { channel: c, message: *m });
        }
    }

    fn open(&mut self, c: Id) {
        let Some(ch) = self.store.channels.get(&c) else { return };
        self.page = None;
        if ch.is_voice() && self.store.can_view(ch) {
            self.send(Cmd::Voice(VoiceCmd::Join { guild: ch.guild, channel: c }));
        }
        let ch_private = ch.guild == 0;
        let readable = ch.is_text() && self.store.can_view(ch);
        self.last_channel.insert(ch.guild, c);
        if self.store.open != c {
            self.composer = Composer { focus: true, ..Default::default() };
        }
        self.store.open = c;
        if ch_private {
            self.send(Cmd::CallState(c));
        }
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
        for s in std::mem::take(&mut self.sending) {
            self.send(Cmd::CancelUpload(s.job));
        }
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
        self.profile_asked.clear();
        self.profile_error.clear();
        self.toggled.clear();
        self.guild = 0;
        self.status.clear();
        self.login = Default::default();
        self.page = None;
        self.find = None;
        self.friends = Default::default();
        self.invites = Default::default();
        self.ask = None;
        self.quests = Default::default();
        self.edit = Default::default();
        self.call = None;
        self.send(Cmd::StartQr);
    }

    /// Change de serveur (0 : messages privés) sans ouvrir de salon.
    fn enter(&mut self, g: Id) {
        if self.guild != g {
            self.watched = None;
        }
        self.guild = g;
        self.page = None;
        if g != 0 {
            self.send(Cmd::Subscribe(g));
        }
    }
    /// Affiche un serveur sur son dernier salon ouvert.
    fn show_guild(&mut self, g: Id) {
        self.enter(g);
        let c = self.last_channel.get(&g).copied().or_else(|| {
            if g == 0 {
                return self.store.dms().first().map(|c| c.id);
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
    fn go(&mut self, t: search::Target) {
        self.find = None;
        self.settings = None;
        self.profile = None;
        match t {
            search::Target::Guild(g) => self.show_guild(g),
            search::Target::Channel(c) => {
                let Some(guild) = self.store.channels.get(&c).map(|c| c.guild) else { return };
                self.enter(guild);
                self.open(c);
            }
            search::Target::User(u) => match self.store.dm_with(u) {
                Some(c) => self.go(search::Target::Channel(c)),
                None if self.demo => self.say("Mode démo : la conversation n'est pas créée.".into()),
                None => self.send(Cmd::OpenDm(u)),
            },
        }
    }

    fn apply(&mut self, ctx: &egui::Context, a: Action) {
        let channel = self.store.open;
        match a {
            Action::Guild(g) => self.show_guild(g),
            Action::Page(p) => {
                self.enter(0);
                self.store.open = 0;
                self.composer = Composer::default();
                self.page = Some(p);
                if p == Page::Quests {
                    self.load_quests();
                }
            }
            Action::Search => self.find = Some(Default::default()),
            Action::Go(t) => self.go(t),
            Action::LoadInvite(code) => self.load_invite(&code),
            Action::Join(code) => self.join(code),
            Action::Relate(r) => self.relate(r),
            Action::LoadQuests => self.load_quests(),
            Action::Quest(q, op) => self.quest_op(q, op),
            Action::SaveProfile { user, profile } => self.save_profile(user, profile),
            Action::Status(status, text) => self.set_status(&status, &text),
            Action::Open(c) => self.open(c),
            Action::Toggle(k) => {
                if !self.toggled.remove(&k) {
                    self.toggled.insert(k);
                }
            }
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
                        Composer { text: msg.content.clone(), edit: Some(m), focus: true, ..Default::default() };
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
            Action::ToggleMembers => self.hide_members ^= true,
            Action::Resend(job) => self.run_job(job),
            Action::CancelUpload(job) => self.cancel_job(job),
            Action::React(message, emoji, on) => {
                if self.demo {
                    let event = if on { "MESSAGE_REACTION_ADD" } else { "MESSAGE_REACTION_REMOVE" };
                    let id = (emoji.id != 0).then(|| emoji.id.to_string());
                    let d = serde_json::json!({"user_id": self.store.me.id.to_string(), "channel_id": channel.to_string(),
                        "message_id": message.to_string(), "emoji": {"id": id, "name": emoji.name}});
                    self.store.handle(event, &d, &self.plugins);
                }
                self.send(Cmd::React { channel, message, emoji, on });
            }
            Action::PickEmoji(message, at) => self.emoji_pick = Some(reactions::Picker::new(channel, message, at)),
            Action::Profile(u) => {
                // Une erreur passée ne doit pas empêcher de réessayer.
                if self.profile_error.contains_key(&u.id) {
                    self.profile_asked.remove(&u.id);
                }
                self.fetch_profile(u.id);
                self.profile = Some(u);
            }
            Action::Settings(t) => {
                self.settings = t;
                self.profile = None;
            }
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
            Action::PickShare => self.call_ui.picker = Some(share::Picker::open(ctx, self.demo)),
            Action::Ask(a) => self.ask = Some(a),
            Action::Moderate { guild, user, op, reason } => self.moderate(guild, user, op, reason),
            Action::Mention(u) => {
                let t = &mut self.composer.text;
                if !t.is_empty() && !t.ends_with(' ') {
                    t.push(' ');
                }
                t.push_str(&format!("<@{u}> "));
                self.composer.focus = true;
            }
            Action::MarkRead(all) => self.mark_read(all),
            Action::SaveVoice => self.save_voice(),
        }
    }

    fn submit(&mut self) {
        let content = self.composer.text.trim().to_owned();
        if content.is_empty() && self.composer.files.is_empty() {
            return;
        }
        let channel = self.store.open;
        let mut msg = Outgoing { content, reply_to: self.composer.reply, ping_reply: true };
        self.plugins.before_send(&mut msg);
        let edit = self.composer.edit;
        let files = std::mem::take(&mut self.composer.files);
        self.composer = Composer { focus: true, ..Default::default() };
        self.last_typing = None;
        if self.demo {
            self.demo_send(edit, &msg, &files);
        } else if let Some(message) = edit {
            self.send(Cmd::Edit { channel, message, content: msg.content });
        } else {
            let guild = self.store.channels.get(&channel).map_or(0, |c| c.guild);
            if files.is_empty() {
                self.send(Cmd::Send { guild, channel, msg, files, job: 0 });
            } else {
                self.start_sending(guild, channel, msg, files);
            }
        }
    }

    fn demo_send(&mut self, edit: Option<Id>, msg: &Outgoing, files: &[Upload]) {
        let files: Vec<_> = files.iter().map(|f| serde_json::json!({"filename": f.name})).collect();
        let now = ((chrono::Utc::now().timestamp_millis() - 1_420_070_400_000) as u64) << 22;
        let me = &self.store.me;
        let d = serde_json::json!({
            "id": edit.unwrap_or(now).to_string(), "channel_id": self.store.open.to_string(),
            "type": 0, "content": msg.content, "attachments": files,
            "author": {"id": me.id.to_string(), "username": me.username, "global_name": me.global_name},
        });
        let event = if edit.is_some() { "MESSAGE_UPDATE" } else { "MESSAGE_CREATE" };
        self.store.handle(event, &d, &self.plugins);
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
        if start.elapsed().as_millis() < 2000 {
            return;
        }
        self.click_step += 1;
        // Plusieurs clics séparés par « ; », toutes les 40 images ; `move` survole seulement.
        for (i, one) in click.split(';').enumerate() {
            let step = self.click_step.wrapping_sub(i as u32 * 40);
            let p: Vec<&str> = one.split(',').collect();
            let pos = egui::pos2(p[0].parse().unwrap(), p[1].parse().unwrap());
            let button =
                if p[2] == "right" { egui::PointerButton::Secondary } else { egui::PointerButton::Primary };
            if step == 1 {
                raw.events.push(egui::Event::PointerMoved(pos));
            } else if (step == 4 || step == 6) && p[2] != "move" {
                let (pressed, modifiers) = (step == 4, Default::default());
                raw.events.push(egui::Event::PointerButton { pos, button, pressed, modifiers });
            }
        }
        // `FAULTCORD_TYPE=texte` : Ctrl+K, le texte, puis Entrée.
        let Ok(typed) = std::env::var("FAULTCORD_TYPE") else { return };
        let mut key = |key, modifiers| {
            raw.events.push(egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers })
        };
        match self.click_step {
            10 => key(egui::Key::K, egui::Modifiers { ctrl: true, command: true, ..Default::default() }),
            14 => raw.events.push(egui::Event::Text(typed)),
            18 => key(egui::Key::Enter, Default::default()),
            _ => {}
        }
    }

    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.poll();
        #[cfg(debug_assertions)]
        self.screenshot(ctx);
        if self.theme != self.store.settings.theme {
            self.theme = self.store.settings.theme;
            set_theme(ctx, self.theme);
        }
        if !self.store.ready {
            return self.login_screen(ctx);
        }
        let mut actions = vec![];
        self.search_keys(ctx, &mut actions);
        if !self.status.is_empty() {
            egui::TopBottomPanel::top("etat")
                .frame(egui::Frame::new().fill(Color32::from_rgb(150, 100, 20)).inner_margin(6))
                .show(ctx, |ui| ui.vertical_centered(|ui| ui.colored_label(Color32::WHITE, &self.status)));
        }
        if self.settings.is_some() {
            self.settings_screen(ctx, &mut actions);
        } else {
            self.collect_files(ctx);
            self.sidebar(ctx, &mut actions);
            match self.page {
                Some(Page::Friends) => self.friends_page(ctx, &mut actions),
                Some(Page::Quests) => self.quests_page(ctx, &mut actions),
                None => self.chat(ctx, &mut actions),
            }
        }
        self.profile_window(ctx, &mut actions);
        self.emoji_window(ctx, &mut actions);
        self.call_windows(ctx, &mut actions);
        self.search_window(ctx, &mut actions);
        self.catch_links(ctx);
        self.invite_window(ctx, &mut actions);
        self.ask_window(ctx, &mut actions);
        if let Some((e, at, good)) = &self.notice {
            egui::Area::new("erreur".into())
                .anchor(egui::Align2::CENTER_TOP, [0.0, 16.0])
                .order(egui::Order::Tooltip)
                .show(ctx, |ui| {
                    egui::Frame::new()
                        .fill(if *good { Color32::from_rgb(30, 110, 65) } else { Color32::from_rgb(140, 40, 45) })
                        .corner_radius(6)
                        .inner_margin(10)
                        .show(ui, |ui| ui.colored_label(Color32::WHITE, e));
                });
            if at.elapsed().as_secs() >= 6 {
                self.notice = None;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs(1));
            }
        }
        if actions.iter().any(|a| matches!(a, Action::Profile(_))) {
            self.profile_at = ctx.input(|i| i.pointer.latest_pos()).unwrap_or_default();
        }
        actions.into_iter().for_each(|a| self.apply(ctx, a));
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

fn badges(ui: &mut Ui, all: Vec<Badge>, size: f32) {
    if all.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for b in all {
            let img = egui::Image::new(b.icon).show_loading_spinner(false);
            ui.add(img.fit_to_exact_size(egui::vec2(size, size))).on_hover_text(b.name);
        }
    });
}

fn local(id: Id) -> chrono::DateTime<chrono::Local> {
    chrono::DateTime::from_timestamp_millis(snowflake_ms(id)).unwrap_or_default().with_timezone(&chrono::Local)
}
/// « 8 mars 2026 »
fn long_date(id: Id) -> String {
    use chrono::Datelike;
    const MONTHS: [&str; 12] = [
        "janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre",
        "décembre",
    ];
    let d = local(id);
    format!("{} {} {}", d.day(), MONTHS[d.month0() as usize], d.year())
}
/// « Aujourd'hui à 14:02 »
fn when(id: Id) -> String {
    let d = local(id);
    match (chrono::Local::now().date_naive() - d.date_naive()).num_days() {
        0 => d.format("Aujourd'hui à %H:%M"),
        1 => d.format("Hier à %H:%M"),
        _ => d.format("%d/%m/%Y %H:%M"),
    }
    .to_string()
}

fn date(id: Id, format: &str) -> String {
    local(id).format(format).to_string()
}

fn setup_style(ctx: &egui::Context) {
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
    // Windows 11, sinon Windows 10 : mêmes codes dans les deux polices.
    let mut symbols = vec![];
    for file in ["SegoeIcons.ttf", "segmdl2.ttf"] {
        if let Ok(bytes) = std::fs::read(std::path::Path::new(r"C:\Windows\Fonts").join(file)) {
            fonts.font_data.insert(file.into(), Arc::new(egui::FontData::from_owned(bytes)));
            symbols.push(file.to_owned());
        }
    }
    symbols.extend(heavy.iter().cloned());
    fonts.families.insert(icons(), symbols);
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
        s.spacing.button_padding = egui::vec2(10.0, 5.0);
    });
    set_theme(ctx, 0);
}
