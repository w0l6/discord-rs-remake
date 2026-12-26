//! Appels vocaux, caméra et partage d'écran.
pub mod audio;
pub mod conn;
pub mod loopback;
#[cfg(test)]
mod mock;
pub mod rtp;
mod sounds;
pub mod thumbs;
pub mod video;

use crate::model::{id, text, Id};
use audio::{AudioIo, Mixer};
use conn::{ConnEv, Ctl, Params, Role};
use eframe::egui;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio::{
    sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender},
    task::JoinHandle,
};
use video::{Capture, Mode, Quality, Source};

/// Flux vidéo affichable : caméra ou partage d'écran d'une personne.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Key {
    pub stream: bool,
    pub user: Id,
}
pub struct Frame {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
    pub serial: u64,
}

#[derive(Clone)]
pub struct Config {
    pub input: Option<String>,
    pub output: Option<String>,
    /// Niveau (dB) au-dessus duquel le micro s'ouvre.
    pub gate: f32,
    pub camera: u32,
    pub volumes: HashMap<Id, f32>,
    /// Volume du partage d'écran de chacun, à part de sa voix.
    pub stream_volumes: HashMap<Id, f32>,
    /// Personnes, ou leurs sons du soundboard, rendues muettes ici seulement.
    pub silenced: HashSet<Id>,
    pub no_sounds: HashSet<Id>,
    pub share: Quality,
}
impl Config {
    pub fn load(path: Option<&PathBuf>) -> Self {
        let v: Value = path
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let volumes = |k: &str| {
            let all = v[k].as_object().into_iter().flatten();
            all.filter_map(|(k, v)| Some((k.parse().ok()?, v.as_f64()? as f32))).collect()
        };
        let people = |k: &str| crate::model::list(&v[k]).iter().map(id).collect();
        let base = Quality::default();
        let n = |k: &str, or: u32| v[k].as_u64().map_or(or, |n| n as u32);
        Self {
            share: Quality {
                height: n("share_height", base.height).clamp(480, 1440),
                fps: n("share_fps", base.fps).clamp(5, 60),
                cursor: v["share_cursor"].as_bool().unwrap_or(true),
                sound: v["share_sound"].as_bool().unwrap_or(true),
                mode: match v["share_mode"].as_str() {
                    Some("texte") => Mode::Text,
                    // Un réglage choisi avant l'arrivée des modes est gardé.
                    Some("perso") => Mode::Custom,
                    None if v["share_height"].is_u64() => Mode::Custom,
                    _ => Mode::Game,
                },
            },
            input: v["input"].as_str().map(Into::into),
            output: v["output"].as_str().map(Into::into),
            gate: v["gate"].as_f64().unwrap_or(-50.0) as f32,
            camera: v["camera"].as_u64().unwrap_or(0) as u32,
            volumes: volumes("volumes"),
            stream_volumes: volumes("stream_volumes"),
            silenced: people("silenced"),
            no_sounds: people("no_sounds"),
        }
    }
    pub fn save(&self, path: &PathBuf) -> std::io::Result<()> {
        let volumes = |m: &HashMap<Id, f32>| -> HashMap<String, f32> {
            m.iter().filter(|(_, v)| **v != 1.0).map(|(k, v)| (k.to_string(), *v)).collect()
        };
        let people = |s: &HashSet<Id>| s.iter().map(Id::to_string).collect::<Vec<_>>();
        let mode = match self.share.mode {
            Mode::Game => "jeux",
            Mode::Text => "texte",
            Mode::Custom => "perso",
        };
        let v = json!({"input": self.input, "output": self.output, "gate": self.gate,
                       "camera": self.camera, "volumes": volumes(&self.volumes),
                       "stream_volumes": volumes(&self.stream_volumes), "silenced": people(&self.silenced),
                       "no_sounds": people(&self.no_sounds), "share_mode": mode, "share_sound": self.share.sound,
                       "share_height": self.share.height,
                       "share_fps": self.share.fps, "share_cursor": self.share.cursor});
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(path, serde_json::to_vec_pretty(&v)?)
    }
}

/// État partagé entre l'interface, le son, la vidéo et le réseau.
pub struct Hub {
    ctx: egui::Context,
    pub config: Mutex<Config>,
    pub mixer: Mutex<Mixer>,
    pub frames: Mutex<HashMap<Key, Frame>>,
    talking: Mutex<HashMap<Id, Instant>>,
    pub muted: AtomicBool,
    pub deafened: AtomicBool,
    mic_level: AtomicU32,
    /// Retard annoncé par le micro, en ms.
    pub mic_delay: AtomicU32,
    warnings: Mutex<Vec<String>>,
}
impl Hub {
    pub fn new(ctx: egui::Context, config: Config) -> Arc<Self> {
        Arc::new(Self {
            ctx,
            config: Mutex::new(config),
            mixer: Default::default(),
            frames: Default::default(),
            talking: Default::default(),
            muted: AtomicBool::new(false),
            deafened: AtomicBool::new(false),
            mic_level: AtomicU32::new((-100f32).to_bits()),
            mic_delay: AtomicU32::new(0),
            warnings: Default::default(),
        })
    }
    pub fn warn(&self, e: String) {
        self.warnings.lock().unwrap().push(e);
        self.ctx.request_repaint();
    }
    pub fn take_warnings(&self) -> Vec<String> {
        std::mem::take(&mut self.warnings.lock().unwrap())
    }
    fn heard(&self, user: Id) {
        self.talking.lock().unwrap().insert(user, Instant::now());
    }
    pub fn is_talking(&self, user: Id) -> bool {
        self.talking.lock().unwrap().get(&user).is_some_and(|t| t.elapsed() < Duration::from_millis(300))
    }
    fn volume(&self, key: Key) -> f32 {
        let c = self.config.lock().unwrap();
        if !key.stream && c.silenced.contains(&key.user) {
            return 0.0;
        }
        let all = if key.stream { &c.stream_volumes } else { &c.volumes };
        all.get(&key.user).copied().unwrap_or(1.0)
    }
    fn wants_sound(&self, user: Id) -> bool {
        let c = self.config.lock().unwrap();
        !c.no_sounds.contains(&user) && !c.silenced.contains(&user)
    }
    fn set_mic_level(&self, db: f32) {
        self.mic_level.store(db.to_bits(), Relaxed);
    }
    pub fn mic_level(&self) -> f32 {
        f32::from_bits(self.mic_level.load(Relaxed))
    }
    pub fn show(&self, key: Key, mut f: Frame) {
        let mut all = self.frames.lock().unwrap();
        f.serial = all.get(&key).map_or(1, |o| o.serial + 1);
        all.insert(key, f);
        drop(all);
        self.ctx.request_repaint();
    }
}

pub enum VoiceCmd {
    Join { guild: Id, channel: Id },
    Leave,
    /// Muet, sourdine ou périphérique modifié dans le `Hub`.
    Refresh,
    RestartAudio,
    Camera(Option<Source>),
    Share(Option<Source>),
    /// Réglages du partage modifiés dans le `Hub` : relance la capture sans couper le partage.
    ShareQuality,
    /// Active ou coupe le son du partage, selon le `Hub`.
    ShareSound,
    Watch(Id),
    Unwatch(Id),
}

pub enum In {
    Cmd(VoiceCmd),
    Dispatch(String, Value),
    Gateway(UnboundedSender<Value>),
    Logout,
}

/// Résumé affiché par l'interface.
#[derive(Clone, Default, Debug)]
pub struct CallView {
    pub guild: Id,
    pub channel: Id,
    pub connected: bool,
    pub private: bool,
    pub camera: bool,
    pub sharing: bool,
    pub watching: Vec<Id>,
}

struct Link {
    id: u64,
    tx: UnboundedSender<Ctl>,
    task: JoinHandle<()>,
    force_key: Arc<AtomicBool>,
}
impl Drop for Link {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Call {
    view: CallView,
    link: Option<Link>,
    audio: Option<AudioIo>,
    source: Option<Source>,
    capture: Option<Capture>,
    retries: u32,
    since: Instant,
}
/// Partage d'écran, le nôtre (`source`) ou celui d'un autre.
struct Stream {
    source: Option<Source>,
    rtc: Id,
    server: Option<(String, String)>,
    link: Option<Link>,
    capture: Option<Capture>,
    sound: Option<loopback::Loopback>,
    since: Instant,
}
impl Stream {
    fn start_sound(&mut self, hub: &Arc<Hub>) {
        self.sound = None;
        let on = hub.config.lock().unwrap().share.sound && !cfg!(test);
        // Sans capture d'image, la connexion n'est pas encore prête.
        if let (true, Some(src), Some(l), true) = (on, &self.source, &self.link, self.capture.is_some()) {
            self.sound = loopback::start(hub.clone(), src, l.tx.clone());
        }
    }
    fn new(source: Option<Source>) -> Self {
        Self { source, rtc: 0, server: None, link: None, capture: None, sound: None, since: Instant::now() }
    }
}

pub struct Manager {
    hub: Arc<Hub>,
    report: Box<dyn Fn(Option<CallView>) + Send>,
    gateway: Option<UnboundedSender<Value>>,
    me: Id,
    session: String,
    call: Option<Call>,
    streams: HashMap<String, Stream>,
    events: UnboundedSender<(u64, ConnEv)>,
    next_id: u64,
    sounds: sounds::Sounds,
}

fn owner(key: &str) -> Id {
    key.rsplit(':').next().and_then(|s| s.parse().ok()).unwrap_or(0)
}

impl Manager {
    pub async fn run(
        hub: Arc<Hub>,
        mut rx: UnboundedReceiver<In>,
        report: impl Fn(Option<CallView>) + Send + 'static,
    ) {
        let (events, mut conn_rx) = unbounded_channel();
        let mut m = Self {
            hub,
            report: Box::new(report),
            gateway: None,
            me: 0,
            session: String::new(),
            call: None,
            streams: HashMap::new(),
            events,
            next_id: 0,
            sounds: Default::default(),
        };
        let mut watch = tokio::time::interval(Duration::from_secs(1));
        loop {
            tokio::select! {
                _ = watch.tick() => if !m.expire() { continue },
                i = rx.recv() => match i {
                    Some(In::Cmd(c)) => m.command(c),
                    Some(In::Dispatch(t, d)) => m.dispatch(&t, &d),
                    Some(In::Gateway(g)) => m.gateway = Some(g),
                    Some(In::Logout) => { m.hang_up(); m.gateway = None; }
                    None => return,
                },
                Some((id, e)) = conn_rx.recv() => m.conn_event(id, e).await,
            }
            let view = m.call.as_ref().map(|c| {
                let mut v = c.view.clone();
                v.camera = c.source.is_some();
                v.sharing = m.streams.values().any(|s| s.source.is_some());
                v.watching = m.streams.keys().map(|k| owner(k)).filter(|o| *o != m.me).collect();
                v
            });
            (m.report)(view);
        }
    }

    /// Abandonne ce à quoi Discord n'a pas répondu. Renvoie vrai si l'état change.
    fn expire(&mut self) -> bool {
        const LIMIT: Duration = Duration::from_secs(15);
        let stuck = |link: &Option<Link>, since: Instant| link.is_none() && since.elapsed() > LIMIT;
        if self.call.as_ref().is_some_and(|c| stuck(&c.link, c.since)) {
            self.hub.warn("Discord n'a pas ouvert l'appel (salon plein ou accès refusé ?).".into());
            self.hang_up();
            return true;
        }
        let old: Vec<String> =
            self.streams.iter().filter(|(_, s)| stuck(&s.link, s.since)).map(|(k, _)| k.clone()).collect();
        for k in &old {
            self.streams.remove(k);
            self.gw(19, json!({ "stream_key": k }));
            self.hub.warn("Discord n'a pas ouvert le partage d'écran.".into());
        }
        !old.is_empty()
    }

    fn gw(&self, op: u64, d: Value) {
        if let Some(g) = &self.gateway {
            let _ = g.send(json!({"op": op, "d": d}));
        }
    }
    /// Annonce notre présence vocale à Discord.
    fn announce(&self, joined: bool) {
        let view = self.call.as_ref().map(|c| c.view.clone()).unwrap_or_default();
        let deaf = self.hub.deafened.load(Relaxed);
        self.gw(4, json!({
            "guild_id": (view.guild != 0).then(|| view.guild.to_string()),
            "channel_id": joined.then(|| view.channel.to_string()),
            "self_mute": deaf || self.hub.muted.load(Relaxed), "self_deaf": deaf,
            "self_video": joined && self.call.as_ref().is_some_and(|c| c.source.is_some()), "flags": 2}));
    }
    fn stream_key(&self, owner: Id) -> Option<String> {
        let v = &self.call.as_ref()?.view;
        Some(match v.guild {
            0 => format!("call:{}:{owner}", v.channel),
            g => format!("guild:{g}:{}:{owner}", v.channel),
        })
    }

    fn hang_up(&mut self) {
        let mine = self.stream_key(self.me);
        if let Some(k) = mine.filter(|k| self.streams.contains_key(k)) {
            self.gw(19, json!({ "stream_key": k }));
        }
        self.streams.clear();
        if self.call.is_some() {
            self.announce(false);
            self.call = None;
        }
        self.hub.frames.lock().unwrap().clear();
    }

    fn command(&mut self, c: VoiceCmd) {
        match c {
            VoiceCmd::Join { guild, channel } => {
                if self.call.as_ref().is_some_and(|c| c.view.channel == channel) {
                    return;
                }
                self.hang_up();
                let view = CallView { guild, channel, ..Default::default() };
                self.call = Some(Call { view, link: None, audio: None, source: None, capture: None, retries: 0, since: Instant::now() });
                self.announce(true);
            }
            VoiceCmd::Leave => self.hang_up(),
            VoiceCmd::Refresh if self.call.is_some() => self.announce(true),
            VoiceCmd::RestartAudio => self.start_audio(),
            VoiceCmd::Camera(source) => {
                if let Some(c) = &mut self.call {
                    c.source = source;
                    c.capture = None;
                    if let (None, Some(l)) = (&c.source, &c.link) {
                        let _ = l.tx.send(Ctl::VideoOff);
                    }
                    self.announce(true);
                    self.start_camera();
                }
            }
            VoiceCmd::Share(source) => {
                let (Some(key), Some(c)) = (self.stream_key(self.me), &self.call) else { return };
                let v = &c.view;
                let kind = if v.guild == 0 { "call" } else { "guild" };
                let create = json!({"type": kind, "guild_id": (v.guild != 0).then(|| v.guild.to_string()),
                                    "channel_id": v.channel.to_string(), "preferred_region": null});
                if self.streams.remove(&key).is_some() {
                    self.gw(19, json!({ "stream_key": key }));
                }
                if source.is_some() {
                    self.streams.insert(key, Stream::new(source));
                    self.gw(18, create);
                }
            }
            VoiceCmd::ShareQuality => {
                let Some(s) = self.stream_key(self.me).and_then(|k| self.streams.get_mut(&k)) else { return };
                if let (Some(src), Some(l), Some(old)) = (&s.source, &s.link, s.capture.take()) {
                    drop(old);
                    let k = Key { stream: true, user: self.me };
                    s.capture = Some(video::start(self.hub.clone(), src.clone(), k, l.tx.clone(), l.force_key.clone()));
                }
            }
            VoiceCmd::ShareSound => {
                if let Some(s) = self.stream_key(self.me).and_then(|k| self.streams.get_mut(&k)) {
                    s.start_sound(&self.hub);
                }
            }
            VoiceCmd::Watch(user) => {
                let Some(key) = self.stream_key(user).filter(|k| !self.streams.contains_key(k)) else { return };
                self.gw(20, json!({ "stream_key": key }));
                self.streams.insert(key, Stream::new(None));
            }
            VoiceCmd::Unwatch(user) => {
                if let Some(key) = self.stream_key(user) {
                    if self.streams.remove(&key).is_some() {
                        self.gw(19, json!({ "stream_key": key }));
                    }
                }
            }
            _ => {}
        }
    }

    fn dispatch(&mut self, event: &str, d: &Value) {
        match event {
            "READY" => {
                self.me = id(&d["user"]["id"]);
                self.session = text(&d["session_id"]);
                // Nouvelle session : l'ancienne présence vocale n'existe plus.
                self.streams.clear();
                if let Some(c) = &mut self.call {
                    c.link = None;
                    c.capture = None;
                    c.audio = None;
                    c.since = Instant::now();
                    c.view.connected = false;
                    self.announce(true);
                }
            }
            "VOICE_STATE_UPDATE" if id(&d["user_id"]) == self.me && text(&d["session_id"]) == self.session => {
                let channel = id(&d["channel_id"]);
                if channel == 0 {
                    // Raccroché par Discord ou par un modérateur, sauf si on vient de changer d'appel.
                    if self.call.as_ref().is_some_and(|c| c.link.is_some() && c.view.guild == id(&d["guild_id"])) {
                        self.streams.clear();
                        self.call = None;
                        self.hub.frames.lock().unwrap().clear();
                    }
                } else if let Some(c) = &mut self.call {
                    c.view.channel = channel;
                    c.view.guild = id(&d["guild_id"]);
                }
            }
            "VOICE_CHANNEL_EFFECT_SEND" => {
                let here = self.call.as_ref().is_some_and(|c| c.view.connected && c.view.channel == id(&d["channel_id"]));
                if here && !self.hub.deafened.load(Relaxed) {
                    self.sounds.play(self.hub.clone(), d);
                }
            }
            "VOICE_SERVER_UPDATE" => {
                let (guild, token) = (id(&d["guild_id"]), text(&d["token"]));
                let Some(c) = self.call.as_ref().filter(|c| c.view.guild == guild) else { return };
                let (channel, endpoint) = (c.view.channel, text(&d["endpoint"]));
                if endpoint.is_empty() {
                    return; // Discord change de serveur : un autre message suivra.
                }
                let server = if guild == 0 { channel } else { guild };
                let link = self.connect(endpoint, server, channel, token, Role::Call);
                if let Some(c) = &mut self.call {
                    c.capture = None;
                    c.link = Some(link);
                    c.view.connected = false;
                }
            }
            "STREAM_CREATE" | "STREAM_UPDATE" | "STREAM_SERVER_UPDATE" => {
                let key = text(&d["stream_key"]);
                let Some(s) = self.streams.get_mut(&key) else { return };
                if event == "STREAM_SERVER_UPDATE" {
                    s.server = d["endpoint"].as_str().map(|e| (e.to_owned(), text(&d["token"])));
                } else if d["rtc_server_id"].is_string() {
                    s.rtc = id(&d["rtc_server_id"]);
                }
                if s.link.is_some() || s.rtc == 0 {
                    return;
                }
                let (Some((endpoint, token)), rtc) = (s.server.clone(), s.rtc) else { return };
                let role = if s.source.is_some() { Role::Share } else { Role::Watch };
                let link = self.connect(endpoint, rtc, rtc - 1, token, role);
                if let Some(s) = self.streams.get_mut(&key) {
                    s.link = Some(link);
                }
            }
            "STREAM_DELETE" => {
                let key = text(&d["stream_key"]);
                if self.streams.remove(&key).is_some() {
                    self.hub.frames.lock().unwrap().remove(&Key { stream: true, user: owner(&key) });
                    match d["reason"].as_str() {
                        Some("stream_full") => self.hub.warn("Ce partage d'écran est complet.".into()),
                        Some("unauthorized") => self.hub.warn("Partage d'écran refusé par Discord.".into()),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn connect(&mut self, endpoint: String, server: Id, group: Id, token: String, role: Role) -> Link {
        self.next_id += 1;
        let force_key = Arc::new(AtomicBool::new(false));
        let url = if endpoint.contains("://") { endpoint } else { format!("wss://{endpoint}") };
        let p = Params {
            conn: self.next_id,
            url,
            server,
            group,
            user: self.me,
            session: self.session.clone(),
            token,
            role,
            force_key: force_key.clone(),
        };
        let (tx, rx) = unbounded_channel();
        let task = tokio::spawn(conn::run(p, self.hub.clone(), rx, self.events.clone()));
        Link { id: self.next_id, tx, task, force_key }
    }

    fn start_audio(&mut self) {
        if cfg!(test) {
            return; // Les tests n'ouvrent pas le micro.
        }
        if let Some(c) = &mut self.call {
            // Fermer l'ancien son avant d'ouvrir le nouveau.
            c.audio = None;
            if let (Some(l), true) = (&c.link, c.view.connected) {
                c.audio = Some(audio::start(self.hub.clone(), Some(l.tx.clone())));
            }
        }
    }
    fn start_camera(&mut self) {
        let Some(c) = &mut self.call else { return };
        if let (Some(s), Some(l), true) = (&c.source, &c.link, c.view.connected) {
            let key = Key { stream: false, user: self.me };
            c.capture = Some(video::start(self.hub.clone(), s.clone(), key, l.tx.clone(), l.force_key.clone()));
        }
    }

    async fn conn_event(&mut self, conn: u64, e: ConnEv) {
        let is = |l: &Option<Link>| l.as_ref().is_some_and(|l| l.id == conn);
        if self.call.as_ref().is_some_and(|c| is(&c.link)) {
            let c = self.call.as_mut().expect("vérifié juste au-dessus");
            match e {
                ConnEv::Ready => {
                    c.view.connected = true;
                    c.retries = 0;
                    self.start_audio();
                    self.start_camera();
                }
                ConnEv::Private(p) => c.view.private = p,
                ConnEv::SourceEnded => self.command(VoiceCmd::Camera(None)),
                ConnEv::Ended { code, reason } => {
                    (c.link, c.audio, c.capture, c.view.connected) = (None, None, None, false);
                    c.since = Instant::now();
                    // 4014 et 4022 : déplacé ou exclu, Discord envoie la suite lui-même.
                    if matches!(code, 4014 | 4022) {
                        return;
                    }
                    c.retries += 1;
                    if c.retries > 3 {
                        self.hub.warn(format!("Vocal déconnecté : {reason} ({code})"));
                        return self.hang_up();
                    }
                    self.announce(false);
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    self.announce(true);
                }
            }
            return;
        }
        let Some((key, s)) = self.streams.iter_mut().find(|(_, s)| is(&s.link)) else { return };
        let key = key.clone();
        match e {
            ConnEv::Ready => {
                if let (Some(src), Some(l)) = (&s.source, &s.link) {
                    let k = Key { stream: true, user: self.me };
                    s.capture = Some(video::start(self.hub.clone(), src.clone(), k, l.tx.clone(), l.force_key.clone()));
                    s.start_sound(&self.hub);
                    self.gw(22, json!({"stream_key": key, "paused": false}));
                }
            }
            ConnEv::Private(_) => {}
            ConnEv::SourceEnded => self.command(VoiceCmd::Share(None)),
            ConnEv::Ended { code, reason } => {
                self.streams.remove(&key);
                self.gw(19, json!({ "stream_key": key }));
                self.hub.frames.lock().unwrap().remove(&Key { stream: true, user: owner(&key) });
                if !matches!(code, 1000 | 4014 | 4022) {
                    self.hub.warn(format!("Partage d'écran interrompu : {reason} ({code})"));
                }
            }
        }
    }
}
