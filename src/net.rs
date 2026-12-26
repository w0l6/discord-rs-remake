//! Réseau : tourne sur son propre thread et dialogue avec l'interface par canaux.
use crate::{
    journal::log,
    model::*,
    plugins::Outgoing,
    upload::{upload, Upload},
    voice::{self, CallView, Hub, VoiceCmd},
};
use base64::{engine::general_purpose as b64, Engine};
use eframe::egui;
use futures_util::{SinkExt, StreamExt};
use rsa::{pkcs8::EncodePublicKey, sha2::Sha256, Oaep, RsaPrivateKey};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering::Relaxed},
        mpsc, Arc,
    },
    time::Duration,
};
use tokio::{
    sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender},
    task::JoinHandle,
    time::{interval_at, sleep, timeout, Instant},
};
use tokio_tungstenite::{
    connect_async, connect_async_with_config,
    tungstenite::{client::IntoClientRequest, protocol::WebSocketConfig, Message as Ws},
};

const API: &str = "https://discord.com/api/v9";
const GATEWAY: &str = "wss://gateway.discord.gg/?v=9&encoding=json";
const REMOTE_AUTH: &str = "wss://remote-auth-gateway.discord.gg/?v=2";

#[derive(Clone)]
pub enum Relate {
    /// Demande d'ami par nom d'utilisateur.
    Ask(String),
    /// Accepte la demande reçue, ou en envoie une.
    Accept(Id),
    /// Retire l'ami, refuse ou annule la demande, ou débloque.
    Remove(Id),
    Block(Id),
    Ignore(Id, bool),
}
/// Action de modération.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mod {
    Mute(bool),
    Deafen(bool),
    Disconnect,
    /// Durée en secondes ; `None` lève l'exclusion.
    Timeout(Option<u64>),
    Kick,
    /// Secondes de messages à effacer.
    Ban(u64),
}
impl Mod {
    /// (méthode, adresse, corps, phrase de succès)
    fn request(self, guild: Id, user: Id, name: &str) -> (&'static str, String, Option<Value>, String) {
        let member = format!("/guilds/{guild}/members/{user}");
        let edit = |body: Value, done: &str| ("PATCH", member.clone(), Some(body), format!("{name} {done}."));
        match self {
            Self::Mute(on) => edit(json!({ "mute": on }), if on { "n'a plus la parole sur le serveur" } else { "peut de nouveau parler" }),
            Self::Deafen(on) => edit(json!({ "deaf": on }), if on { "n'entend plus rien sur le serveur" } else { "entend de nouveau" }),
            Self::Disconnect => edit(json!({ "channel_id": null }), "a quitté le vocal"),
            Self::Timeout(None) => edit(json!({ "communication_disabled_until": null }), "peut de nouveau participer"),
            Self::Timeout(Some(s)) => {
                let end = (chrono::Utc::now() + chrono::Duration::seconds(s as i64)).to_rfc3339();
                edit(json!({ "communication_disabled_until": end }), "ne peut plus participer pour le moment")
            }
            Self::Kick => ("DELETE", member, None, format!("Expulsion faite : {name}.")),
            Self::Ban(delete) => {
                let body = json!({ "delete_message_seconds": delete });
                ("PUT", format!("/guilds/{guild}/bans/{user}"), Some(body), format!("Bannissement fait : {name}."))
            }
        }
    }
}
#[derive(Clone, Copy, PartialEq)]
pub enum QuestOp {
    Accept,
    /// Récupère la récompense pour cette plateforme.
    Claim(u64),
    Code,
}
/// Écran « Quêtes » de l'application, d'où vient l'action.
const QUEST_HOME: u64 = 11;

pub enum Cmd {
    Moderate { guild: Id, user: Id, name: String, op: Mod, reason: String },
    /// Marque comme lus : (salon, dernier message).
    AckAll(Vec<(Id, Id)>),
    Invite(String),
    /// Accepte une invitation.
    Join(String),
    Relate(Relate),
    OpenDm(Id),
    /// Notre profil général, sans celui d'un serveur.
    MyProfile(Id),
    /// Champs modifiés de `/users/@me` et `/users/@me/profile` ; vides s'il n'y a rien à changer.
    SaveProfile { user: Value, profile: Value },
    /// Statut : réglage à enregistrer.
    SaveStatus(String),
    /// Message brut pour la gateway.
    Gateway(Value),
    Quests,
    Quest(Id, QuestOp),
    StartQr,
    Login { email: String, password: String },
    /// Code à 6 chiffres demandé après le mot de passe.
    Mfa { ticket: String, instance: String, code: String },
    Connect(String),
    Logout,
    Subscribe(Id),
    /// Suit des tranches de la liste des membres : (serveur, salon, tranches).
    WatchMembers((Id, Id, Vec<(usize, usize)>)),
    Profile { user: Id, guild: Id },
    /// Pseudos et rôles des auteurs affichés.
    Members { guild: Id, users: Vec<Id> },
    /// Récupère un éventuel appel privé déjà en cours.
    CallState(Id),
    History { channel: Id, before: Option<Id> },
    /// `job` suit l'envoi des fichiers ; ignoré s'il n'y en a pas.
    Send { guild: Id, channel: Id, msg: Outgoing, files: Vec<Upload>, job: u64 },
    CancelUpload(u64),
    Edit { channel: Id, message: Id, content: String },
    Delete { channel: Id, message: Id },
    /// Ajoute (`on`) ou retire notre réaction.
    React { channel: Id, message: Id, emoji: Emoji, on: bool },
    Ack { channel: Id, message: Id },
    Typing(Id),
    /// Faire sonner un appel privé, ou refuser le sien.
    Ring(Id),
    StopRinging(Id),
    Voice(VoiceCmd),
}

pub enum Ev {
    /// Résultat d'une action, à annoncer.
    Done(Result<String, String>),
    Invite(String, Result<Value, String>),
    Joined(String, Result<Value, String>),
    /// Nom à qui la demande d'ami est partie.
    Asked(Result<String, String>),
    DmOpened(Value),
    MyProfile(Result<Value, String>),
    ProfileSaved(Result<Value, String>),
    StatusSaved(Result<String, String>),
    Quests(Result<Value, String>),
    Quest { quest: Id, op: QuestOp, result: Result<Value, String> },
    /// Lien à afficher en QR code, à scanner avec l'application mobile.
    Qr(String),
    QrScanned,
    QrFailed(String),
    Token(String),
    MfaNeeded { ticket: String, instance: String },
    LoginFailed(String),
    Voice(Option<CallView>),
    Dispatch(String, Value),
    Status(String),
    AuthFailed,
    Profile { user: Id, data: Result<Value, String> },
    History { channel: Id, before: Option<Id>, msgs: Vec<Value> },
    HistoryFailed { channel: Id, error: String },
    /// Octets déjà envoyés.
    Uploaded { job: u64, done: u64 },
    UploadEnd { job: u64, result: Result<(), String> },
    SendFailed { channel: Id, content: String, error: String },
    Error(String),
}

#[derive(Clone)]
struct Out(mpsc::Sender<Ev>, egui::Context);
impl Out {
    fn send(&self, e: Ev) {
        let _ = self.0.send(e);
        self.1.request_repaint();
    }
}

pub fn spawn(ctx: egui::Context, hub: Arc<Hub>) -> (UnboundedSender<Cmd>, mpsc::Receiver<Ev>) {
    let (cmd_tx, cmd_rx) = unbounded_channel();
    let (ev_tx, ev_rx) = mpsc::channel();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("démarrage de tokio")
            .block_on(run(cmd_rx, Out(ev_tx, ctx), hub));
    });
    (cmd_tx, ev_rx)
}

async fn run(mut rx: UnboundedReceiver<Cmd>, out: Out, hub: Arc<Hub>) {
    let (voice, voice_rx) = unbounded_channel();
    let report = out.clone();
    tokio::spawn(voice::Manager::run(hub, voice_rx, move |v| report.send(Ev::Voice(v))));
    let http = reqwest::Client::builder()
        .user_agent(concat!("FaultCord/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(30))
        .build()
        .expect("client HTTP");
    let mut token = String::new();
    let mut jobs: HashMap<u64, JoinHandle<()>> = HashMap::new();
    let mut qr: Option<JoinHandle<()>> = None;
    let mut gateway: Option<(JoinHandle<()>, UnboundedSender<Value>)> = None;

    while let Some(cmd) = rx.recv().await {
        let rest = Rest { http: http.clone(), token: token.clone(), api: API.into() };
        let o = out.clone();
        match cmd {
            Cmd::StartQr => {
                if let Some(t) = qr.take() {
                    t.abort();
                }
                qr = Some(tokio::spawn(async move {
                    match remote_auth(&rest, &o).await {
                        Ok(t) => o.send(Ev::Token(t)),
                        Err(e) => o.send(Ev::QrFailed(e)),
                    }
                }));
            }
            Cmd::Login { email, password } => {
                tokio::spawn(async move {
                    let body = json!({"login": email, "password": password, "undelete": false,
                                      "login_source": null, "gift_code_sku_id": null});
                    o.send(match rest.call("POST", "/auth/login", Some(body)).await {
                        Ok(v) if v["token"].is_string() => Ev::Token(text(&v["token"])),
                        Ok(v) if v["totp"].as_bool() == Some(false) => Ev::LoginFailed(
                            "Ce compte utilise une double authentification que FaultCord ne gère pas : passe par le QR code.".into(),
                        ),
                        Ok(v) if v["ticket"].is_string() => {
                            Ev::MfaNeeded { ticket: text(&v["ticket"]), instance: text(&v["login_instance_id"]) }
                        }
                        Ok(_) => Ev::LoginFailed("Réponse inattendue de Discord : passe par le QR code.".into()),
                        Err(e) => Ev::LoginFailed(e),
                    });
                });
            }
            Cmd::Mfa { ticket, instance, code } => {
                tokio::spawn(async move {
                    let body = json!({"code": code, "ticket": ticket, "login_instance_id": instance,
                                      "login_source": null, "gift_code_sku_id": null});
                    o.send(match rest.call("POST", "/auth/mfa/totp", Some(body)).await {
                        Ok(v) if v["token"].is_string() => Ev::Token(text(&v["token"])),
                        Ok(_) => Ev::LoginFailed("Réponse inattendue de Discord.".into()),
                        Err(e) => Ev::LoginFailed(e),
                    });
                });
            }
            Cmd::Invite(code) => {
                tokio::spawn(async move {
                    let r = rest.call("GET", &format!("/invites/{code}?with_counts=true"), None).await;
                    o.send(Ev::Invite(code, r));
                });
            }
            Cmd::Join(code) => {
                tokio::spawn(async move {
                    let r = rest.call("POST", &format!("/invites/{code}"), Some(json!({}))).await;
                    o.send(Ev::Joined(code, r));
                });
            }
            Cmd::Moderate { guild, user, name, op, reason } => {
                tokio::spawn(async move {
                    let (method, path, body, done) = op.request(guild, user, &name);
                    let r = rest.call_with(method, &path, body, &reason).await;
                    o.send(Ev::Done(r.map(|_| done).map_err(|e| format!("Action refusée : {e}"))));
                });
            }
            Cmd::AckAll(all) => {
                let one = |(c, m): &(Id, Id)| json!({"channel_id": c.to_string(), "message_id": m.to_string(), "read_state_type": 0});
                let all: Vec<Value> = all.iter().map(one).collect();
                rest.fire(o, "POST", "/read-states/ack-bulk".into(), Some(json!({ "read_states": all })));
            }
            Cmd::Relate(r) => {
                tokio::spawn(async move {
                    let path = |u: &Id| format!("/users/@me/relationships/{u}");
                    let result = match &r {
                        Relate::Ask(name) => {
                            let body = json!({"username": name, "discriminator": null});
                            rest.call("POST", "/users/@me/relationships", Some(body)).await
                        }
                        Relate::Accept(u) => rest.call("PUT", &path(u), Some(json!({}))).await,
                        Relate::Block(u) => rest.call("PUT", &path(u), Some(json!({"type": 2}))).await,
                        Relate::Remove(u) => rest.call("DELETE", &path(u), None).await,
                        Relate::Ignore(u, on) => {
                            rest.call(if *on { "PUT" } else { "DELETE" }, &format!("{}/ignore", path(u)), None).await
                        }
                    };
                    match (r, result) {
                        (Relate::Ask(name), result) => o.send(Ev::Asked(result.map(|_| name))),
                        (_, Err(e)) => o.send(Ev::Error(e)),
                        _ => {}
                    }
                });
            }
            Cmd::OpenDm(user) => {
                tokio::spawn(async move {
                    let body = json!({"recipients": [user.to_string()]});
                    o.send(match rest.call("POST", "/users/@me/channels", Some(body)).await {
                        Ok(v) => Ev::DmOpened(v),
                        Err(e) => Ev::Error(format!("Conversation non ouverte : {e}")),
                    });
                });
            }
            Cmd::MyProfile(me) => {
                tokio::spawn(async move {
                    o.send(Ev::MyProfile(rest.call("GET", &format!("/users/{me}/profile"), None).await));
                });
            }
            Cmd::SaveProfile { user, profile } => {
                tokio::spawn(async move {
                    let some = |v: &Value| v.as_object().is_some_and(|o| !o.is_empty());
                    let mut saved = Value::Null;
                    if some(&user) {
                        match rest.call("PATCH", "/users/@me", Some(user)).await {
                            Ok(v) => saved = v,
                            Err(e) => return o.send(Ev::ProfileSaved(Err(e))),
                        }
                        // Discord peut renouveler la session à cette occasion.
                        let token = text(&saved["token"]);
                        if !token.is_empty() && token != rest.token {
                            o.send(Ev::Token(token.clone()));
                        }
                    }
                    if some(&profile) {
                        let token = Some(text(&saved["token"])).filter(|t| !t.is_empty());
                        let rest = Rest { token: token.unwrap_or(rest.token), ..rest };
                        if let Err(e) = rest.call("PATCH", "/users/@me/profile", Some(profile)).await {
                            return o.send(Ev::ProfileSaved(Err(e)));
                        }
                    }
                    o.send(Ev::ProfileSaved(Ok(saved)));
                });
            }
            Cmd::SaveStatus(settings) => {
                tokio::spawn(async move {
                    let body = json!({ "settings": settings });
                    let r = rest.call("PATCH", "/users/@me/settings-proto/1", Some(body)).await;
                    o.send(Ev::StatusSaved(r.map(|_| settings)));
                });
            }
            Cmd::Gateway(v) => {
                if let Some((_, tx)) = &gateway {
                    let _ = tx.send(v);
                }
            }
            Cmd::Quests => {
                tokio::spawn(async move { o.send(Ev::Quests(rest.call("GET", "/quests/@me", None).await)) });
            }
            Cmd::Quest(quest, op) => {
                tokio::spawn(async move {
                    let at = |end: &str| format!("/quests/{quest}/{end}");
                    let result = match op {
                        QuestOp::Accept => {
                            rest.call("POST", &at("enroll"), Some(json!({"location": QUEST_HOME}))).await
                        }
                        QuestOp::Claim(platform) => {
                            let body = json!({"location": QUEST_HOME, "platform": platform});
                            rest.call("POST", &at("claim-reward"), Some(body)).await
                        }
                        QuestOp::Code => rest.call("GET", &at("reward-code"), None).await,
                    };
                    o.send(Ev::Quest { quest, op, result });
                });
            }
            Cmd::Voice(c) => {
                let _ = voice.send(voice::In::Cmd(c));
            }
            Cmd::Ring(c) => rest.fire(o, "POST", format!("/channels/{c}/call/ring"), Some(json!({"recipients": null}))),
            Cmd::StopRinging(c) => rest.fire(o, "POST", format!("/channels/{c}/call/stop-ringing"), Some(json!({}))),
            Cmd::Connect(t) => {
                if let Some(t) = qr.take() {
                    t.abort();
                }
                if let Some((g, _)) = gateway.take() {
                    g.abort();
                }
                token = t.clone();
                let (tx, rx) = unbounded_channel();
                let _ = voice.send(voice::In::Gateway(tx.clone()));
                gateway = Some((tokio::spawn(gateway_loop(t, rx, o, voice.clone())), tx));
            }
            Cmd::Logout => {
                let _ = voice.send(voice::In::Logout);
                if let Some((g, _)) = gateway.take() {
                    g.abort();
                }
                token.clear();
            }
            Cmd::Subscribe(guild) => {
                // Sans cet abonnement, les gros serveurs n'envoient pas leurs messages.
                if let Some((_, tx)) = &gateway {
                    let sub = json!({"typing": true, "activities": true, "threads": true});
                    let _ = tx.send(json!({"op": 37, "d": {"subscriptions": {guild.to_string(): sub}}}));
                }
            }
            Cmd::WatchMembers((guild, channel, ranges)) => {
                if let Some((_, tx)) = &gateway {
                    let sub = json!({"typing": true, "activities": true, "threads": true,
                        "channels": {channel.to_string(): ranges}});
                    let _ = tx.send(json!({"op": 37, "d": {"subscriptions": {guild.to_string(): sub}}}));
                }
            }
            Cmd::Members { guild, users } => {
                if let Some((_, tx)) = &gateway {
                    let users: Vec<String> = users.iter().map(Id::to_string).collect();
                    let _ = tx.send(json!({"op": 8, "d": {"guild_id": [guild.to_string()], "user_ids": users,
                        "presences": true}}));
                }
            }
            Cmd::CallState(channel) => {
                if let Some((_, tx)) = &gateway {
                    let _ = tx.send(json!({"op": 13, "d": {"channel_id": channel.to_string()}}));
                }
            }
            Cmd::Profile { user, guild } => {
                tokio::spawn(async move {
                    let mut path = format!(
                        "/users/{user}/profile?type=popout&with_mutual_guilds=true&with_mutual_friends_count=true"
                    );
                    if guild != 0 {
                        path += &format!("&guild_id={guild}");
                    }
                    o.send(Ev::Profile { user, data: rest.call("GET", &path, None).await });
                });
            }
            Cmd::History { channel, before } => {
                tokio::spawn(async move {
                    let mut path = format!("/channels/{channel}/messages?limit=50");
                    if let Some(b) = before {
                        path += &format!("&before={b}");
                    }
                    match rest.call("GET", &path, None).await {
                        Ok(v) => o.send(Ev::History { channel, before, msgs: list(&v).to_vec() }),
                        Err(error) => o.send(Ev::HistoryFailed { channel, error }),
                    }
                });
            }
            Cmd::React { channel, message, emoji, on } => {
                tokio::spawn(async move {
                    let method = if on { "PUT" } else { "DELETE" };
                    let path = format!("/channels/{channel}/messages/{message}/reactions/{}/@me", emoji.path());
                    if let Err(e) = rest.call(method, &path, None).await {
                        o.send(Ev::Error(format!("Réaction refusée : {e}")));
                    }
                });
            }
            Cmd::CancelUpload(job) => {
                if let Some(t) = jobs.remove(&job) {
                    t.abort();
                }
            }
            Cmd::Send { guild, channel, msg, files, job } => {
                let task = tokio::spawn(async move {
                    let attachments = if files.is_empty() {
                        None
                    } else {
                        let (done, report) = (Arc::new(AtomicU64::new(0)), o.clone());
                        let sent = move |n| {
                            let done = done.fetch_add(n, Relaxed) + n;
                            report.send(Ev::Uploaded { job, done });
                        };
                        match upload(&rest, channel, &files, sent).await {
                            Ok(a) => Some(a),
                            Err(e) => return o.send(Ev::UploadEnd { job, result: Err(e) }),
                        }
                    };
                    let nonce = (chrono::Utc::now().timestamp_millis() - 1_420_070_400_000) << 22;
                    let mut body = json!({"content": msg.content, "nonce": nonce.to_string(), "tts": false});
                    if let Some(r) = msg.reply_to {
                        body["message_reference"] =
                            json!({"channel_id": channel.to_string(), "message_id": r.to_string()});
                        if guild != 0 {
                            body["message_reference"]["guild_id"] = json!(guild.to_string());
                        }
                        body["allowed_mentions"] =
                            json!({"parse": ["users", "roles", "everyone"], "replied_user": msg.ping_reply});
                    }
                    let with_files = attachments.is_some();
                    if let Some(a) = attachments {
                        body["attachments"] = a;
                    }
                    let result = rest.call("POST", &format!("/channels/{channel}/messages"), Some(body)).await;
                    if with_files {
                        o.send(Ev::UploadEnd { job, result: result.map(drop) });
                    } else if let Err(error) = result {
                        o.send(Ev::SendFailed { channel, content: msg.content, error });
                    }
                });
                jobs.retain(|_, t| !t.is_finished());
                if job != 0 {
                    jobs.insert(job, task);
                }
            }
            Cmd::Edit { channel, message, content } => rest.fire(
                o,
                "PATCH",
                format!("/channels/{channel}/messages/{message}"),
                Some(json!({ "content": content })),
            ),
            Cmd::Delete { channel, message } => {
                rest.fire(o, "DELETE", format!("/channels/{channel}/messages/{message}"), None)
            }
            Cmd::Ack { channel, message } => rest.fire(
                o,
                "POST",
                format!("/channels/{channel}/messages/{message}/ack"),
                Some(json!({"token": null})),
            ),
            Cmd::Typing(channel) => {
                tokio::spawn(async move {
                    // Sans importance si ça échoue.
                    let _ = rest.call("POST", &format!("/channels/{channel}/typing"), None).await;
                });
            }
        }
    }
}

pub struct Rest {
    pub http: reqwest::Client,
    pub token: String,
    pub api: String,
}
impl Rest {
    fn fire(self, out: Out, method: &'static str, path: String, body: Option<Value>) {
        tokio::spawn(async move {
            if let Err(e) = self.call(method, &path, body).await {
                out.send(Ev::Error(e));
            }
        });
    }

    pub async fn call(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
        self.call_with(method, path, body, "").await
    }
    /// `reason` : raison écrite dans le journal du serveur.
    async fn call_with(&self, method: &str, path: &str, body: Option<Value>, reason: &str) -> Result<Value, String> {
        let r = self.request(method, path, body, reason).await;
        if let Err(e) = &r {
            log(&format!("REST {method} {path} : {e}"));
        }
        r
    }
    async fn request(&self, method: &str, path: &str, body: Option<Value>, reason: &str) -> Result<Value, String> {
        for _ in 0..3 {
            let mut req =
                self.http.request(method.parse().expect("méthode HTTP"), format!("{}{path}", self.api));
            if !self.token.is_empty() {
                req = req.header("Authorization", &self.token);
            }
            if !reason.trim().is_empty() {
                req = req.header("X-Audit-Log-Reason", escape(reason.trim()));
            }
            req = match &body {
                Some(b) => req.json(b),
                None if matches!(method, "POST" | "PUT") => req.header("Content-Length", "0"),
                None => req,
            };
            let res = req.send().await.map_err(|e| format!("Réseau : {}", e.without_url()))?;
            let status = res.status();
            let raw = res.bytes().await.map_err(|e| format!("Réponse coupée : {}", e.without_url()))?;
            let v: Value = match serde_json::from_slice(&raw) {
                Ok(v) => v,
                Err(_) if raw.is_empty() || !status.is_success() => Value::Null,
                Err(e) => return Err(format!("Réponse illisible : {e}")),
            };
            if status.as_u16() == 429 {
                let wait = v["retry_after"].as_f64().unwrap_or(2.0).clamp(0.1, 60.0);
                sleep(Duration::from_secs_f64(wait)).await;
                continue;
            }
            if status.is_success() {
                return Ok(v);
            }
            if v["captcha_key"].is_array() {
                let other = if path.starts_with("/auth") {
                    "Passe par le QR code."
                } else {
                    "Fais cette action dans l'application officielle."
                };
                return Err(format!("Discord demande un captcha, que FaultCord ne gère pas. {other}"));
            }
            if let Some(m) = first_error(&v["errors"]) {
                return Err(m);
            }
            return Err(match v["message"].as_str() {
                Some(m) => format!("{m} ({})", status.as_u16()),
                None => format!("Erreur Discord {}", status.as_u16()),
            });
        }
        Err("Discord limite les requêtes, réessaie dans un instant.".into())
    }
}

/// Premier message lisible dans l'arbre d'erreurs de validation de Discord.
fn first_error(v: &Value) -> Option<String> {
    if let Some(m) = v["_errors"][0]["message"].as_str() {
        return Some(m.to_owned());
    }
    v.as_object()?.values().find_map(first_error)
}

/// Connexion par QR code : le mot de passe ne passe jamais par FaultCord.
async fn remote_auth(rest: &Rest, out: &Out) -> Result<String, String> {
    fn err(e: impl std::fmt::Display) -> String {
        format!("Connexion par QR impossible : {e}")
    }
    let key = tokio::task::spawn_blocking(|| RsaPrivateKey::new(&mut rand::thread_rng(), 2048))
        .await
        .map_err(err)?
        .map_err(err)?;
    let public = key.to_public_key().to_public_key_der().map_err(err)?;
    let decrypt = |s: &str| -> Result<Vec<u8>, String> {
        key.decrypt(Oaep::new::<Sha256>(), &b64::STANDARD.decode(s).map_err(err)?).map_err(err)
    };

    let mut req = REMOTE_AUTH.into_client_request().map_err(err)?;
    // Ce serveur refuse les connexions sans origine.
    req.headers_mut().insert("Origin", "https://discord.com".parse().map_err(err)?);
    let (mut ws, _) = connect_async(req).await.map_err(err)?;
    let mut beat = interval_at(Instant::now() + Duration::from_secs(40), Duration::from_secs(40));
    loop {
        let msg = tokio::select! {
            _ = beat.tick() => {
                ws.send(Ws::text(r#"{"op":"heartbeat"}"#)).await.map_err(err)?;
                continue;
            }
            m = ws.next() => m,
        };
        let v: Value = match msg {
            Some(Ok(Ws::Text(t))) => serde_json::from_str(&t).map_err(err)?,
            Some(Ok(Ws::Close(_))) | None => return Err("Le QR code a expiré.".into()),
            Some(Ok(_)) => continue,
            Some(Err(e)) => return Err(err(e)),
        };
        match v["op"].as_str().unwrap_or_default() {
            "hello" => {
                let ms = v["heartbeat_interval"].as_u64().unwrap_or(40_000).max(1000);
                let d = Duration::from_millis(ms);
                beat = interval_at(Instant::now() + d, d);
                let init = json!({"op": "init", "encoded_public_key": b64::STANDARD.encode(public.as_bytes())});
                ws.send(Ws::text(init.to_string())).await.map_err(err)?;
            }
            "nonce_proof" => {
                let nonce = decrypt(&text(&v["encrypted_nonce"]))?;
                let proof = json!({"op": "nonce_proof", "nonce": b64::URL_SAFE_NO_PAD.encode(nonce)});
                ws.send(Ws::text(proof.to_string())).await.map_err(err)?;
            }
            "pending_remote_init" => {
                out.send(Ev::Qr(format!("https://discord.com/ra/{}", text(&v["fingerprint"]))));
            }
            "pending_ticket" => out.send(Ev::QrScanned),
            "pending_login" => {
                let r = rest
                    .call("POST", "/users/@me/remote-auth/login", Some(json!({"ticket": v["ticket"]})))
                    .await?;
                return String::from_utf8(decrypt(&text(&r["encrypted_token"]))?).map_err(err);
            }
            "cancel" => return Err("Connexion annulée sur le téléphone.".into()),
            _ => {}
        }
    }
}

#[derive(Default)]
struct Session {
    id: String,
    url: String,
    seq: Option<u64>,
}
enum End {
    Retry,
    AuthFailed,
}

async fn gateway_loop(
    token: String,
    mut rx: UnboundedReceiver<Value>,
    out: Out,
    voice: UnboundedSender<voice::In>,
) {
    let mut session = Session::default();
    let mut delay = 1;
    loop {
        out.send(Ev::Status("Connexion…".into()));
        let started = Instant::now();
        if let End::AuthFailed = gateway_once(&token, &mut session, &mut rx, &out, &voice).await {
            return out.send(Ev::AuthFailed);
        }
        delay = if started.elapsed().as_secs() > 60 { 1 } else { (delay * 2).min(60) };
        out.send(Ev::Status("Connexion perdue, nouvelle tentative…".into()));
        sleep(Duration::from_secs(delay)).await;
    }
}

/// Ce que contient READY, en nombres seulement.
fn shape(d: &Value) -> String {
    let guilds = list(&d["guilds"]);
    let count = |f: &dyn Fn(&&Value) -> bool| guilds.iter().filter(f).count();
    format!(
        "READY : {} serveurs ({} indisponibles, {} avec salons, {} avec membres), {} conversations, {} utilisateurs, \
         {} listes de membres, réglages proto {}, anciens réglages {}",
        guilds.len(),
        count(&|g| g["unavailable"].as_bool() == Some(true)),
        count(&|g| !list(&g["channels"]).is_empty()),
        count(&|g| !list(&g["members"]).is_empty()),
        list(&d["private_channels"]).len(),
        list(&d["users"]).len(),
        list(&d["merged_members"]).len(),
        d["user_settings_proto"].as_str().map_or(0, str::len),
        d["user_settings"].is_object(),
    )
}

async fn gateway_once(
    token: &str,
    s: &mut Session,
    rx: &mut UnboundedReceiver<Value>,
    out: &Out,
    voice: &UnboundedSender<voice::In>,
) -> End {
    let url = if s.id.is_empty() { GATEWAY.into() } else { format!("{}/?v=9&encoding=json", s.url) };
    // Le READY d'un compte avec beaucoup de serveurs pèse plusieurs Mo.
    let cfg = WebSocketConfig::default().max_message_size(None).max_frame_size(None);
    let connect = connect_async_with_config(url, Some(cfg), false);
    let Ok(Ok((mut ws, _))) = timeout(Duration::from_secs(20), connect).await else {
        *s = Session::default();
        return End::Retry;
    };
    let mut beat = interval_at(Instant::now() + Duration::from_secs(41), Duration::from_secs(41));
    let mut acked = true;
    loop {
        let msg = tokio::select! {
            _ = beat.tick() => {
                // Pas de réponse au battement précédent : connexion morte.
                if !acked || ws.send(Ws::text(json!({"op": 1, "d": s.seq}).to_string())).await.is_err() {
                    return End::Retry;
                }
                acked = false;
                continue;
            }
            Some(v) = rx.recv() => {
                if ws.send(Ws::text(v.to_string())).await.is_err() {
                    return End::Retry;
                }
                continue;
            }
            m = ws.next() => m,
        };
        let v: Value = match msg {
            Some(Ok(Ws::Text(t))) => match serde_json::from_str(&t) {
                Ok(v) => v,
                Err(_) => continue,
            },
            Some(Ok(Ws::Close(frame))) => {
                let code = frame.map(|f| u16::from(f.code));
                log(&format!("gateway fermée par Discord, code {code:?}"));
                match code {
                    Some(4004) => return End::AuthFailed,
                    Some(4007 | 4009) => *s = Session::default(),
                    _ => {}
                }
                return End::Retry;
            }
            Some(Ok(_)) => continue,
            Some(Err(e)) => {
                log(&format!("gateway : {e}"));
                return End::Retry;
            }
            None => return End::Retry,
        };
        if let Some(n) = v["s"].as_u64() {
            s.seq = Some(n);
        }
        let reply = match v["op"].as_u64() {
            Some(10) => {
                let ms = v["d"]["heartbeat_interval"].as_u64().unwrap_or(41_250).max(1000);
                beat = interval_at(
                    Instant::now() + Duration::from_millis((ms as f64 * rand::random::<f64>()) as u64),
                    Duration::from_millis(ms),
                );
                if s.id.is_empty() {
                    json!({"op": 2, "d": {"token": token, "capabilities": 0, "compress": false,
                        "properties": {"os": std::env::consts::OS, "browser": "FaultCord", "device": "FaultCord"}}})
                } else {
                    json!({"op": 6, "d": {"token": token, "session_id": s.id, "seq": s.seq}})
                }
            }
            Some(1) => json!({"op": 1, "d": s.seq}),
            Some(11) => {
                acked = true;
                continue;
            }
            Some(7) => return End::Retry,
            Some(9) => {
                if v["d"].as_bool() != Some(true) {
                    *s = Session::default();
                }
                return End::Retry;
            }
            Some(0) => {
                let t = text(&v["t"]);
                if t == "READY" {
                    log(&shape(&v["d"]));
                    s.id = text(&v["d"]["session_id"]);
                    s.url = text(&v["d"]["resume_gateway_url"]);
                    if s.url.is_empty() {
                        s.url = "wss://gateway.discord.gg".into();
                    }
                }
                if t == "READY" || t == "RESUMED" {
                    out.send(Ev::Status(String::new()));
                }
                let mut v = v;
                if t == "READY" {
                    let d = json!({"user": {"id": v["d"]["user"]["id"]}, "session_id": s.id});
                    let _ = voice.send(voice::In::Dispatch(t.clone(), d));
                } else if t.starts_with("VOICE_S") || t == "VOICE_CHANNEL_EFFECT_SEND" || t.starts_with("STREAM_") {
                    let _ = voice.send(voice::In::Dispatch(t.clone(), v["d"].clone()));
                }
                out.send(Ev::Dispatch(t, v["d"].take()));
                continue;
            }
            _ => continue,
        };
        if ws.send(Ws::text(reply.to_string())).await.is_err() {
            return End::Retry;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Contacte réellement Discord : `cargo test -- --ignored`
    #[test]
    #[ignore]
    fn discord_gives_a_qr_code() {
        let (tx, rx) = spawn(egui::Context::default(), Hub::new(Default::default(), voice::Config::load(None)));
        tx.send(Cmd::StartQr).ok().unwrap();
        match rx.recv_timeout(Duration::from_secs(60)).unwrap() {
            Ev::Qr(u) => assert!(u.len() > "https://discord.com/ra/".len()),
            Ev::QrFailed(e) => panic!("{e}"),
            _ => panic!("événement inattendu"),
        }
    }

    #[test]
    fn validation_errors_are_readable() {
        let v = json!({"login": {"_errors": [{"code": "X", "message": "Identifiants invalides"}]}});
        assert_eq!(first_error(&v).as_deref(), Some("Identifiants invalides"));
        assert_eq!(first_error(&Value::Null), None);
    }

    /// Un jeton bidon doit être refusé proprement par la vraie gateway.
    #[test]
    #[ignore]
    fn bad_token_is_rejected() {
        let (tx, rx) = spawn(egui::Context::default(), Hub::new(Default::default(), voice::Config::load(None)));
        tx.send(Cmd::Connect("invalide".into())).ok().unwrap();
        loop {
            match rx.recv_timeout(Duration::from_secs(30)).unwrap() {
                Ev::AuthFailed => break,
                Ev::Status(s) => assert!(!s.contains("perdue"), "{s}"),
                _ => {}
            }
        }
    }
}
