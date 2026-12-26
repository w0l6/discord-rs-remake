//! Une connexion au serveur vocal : l'appel lui-même, ou un partage d'écran.
use super::{audio::Track, rtp::*, video, Hub, Key};
use crate::model::{id, list, text, Id};
use davey::{Codec, DaveSession, MediaType, ProposalsOperationType, OPUS_SILENCE_PACKET};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    num::NonZeroU16,
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc, Arc,
    },
    time::Duration,
};
use tokio::{
    net::{TcpStream, UdpSocket},
    sync::mpsc::{UnboundedReceiver, UnboundedSender},
    time::{interval, interval_at, timeout, Instant},
};
use tokio_tungstenite::{connect_async, tungstenite::Message as Ws, MaybeTlsStream, WebSocketStream};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Role {
    Call,
    /// Notre partage d'écran.
    Share,
    /// Partage d'écran de quelqu'un d'autre.
    Watch,
}

pub struct Params {
    /// Identifiant local, pour distinguer les connexions.
    pub conn: u64,
    /// `wss://hôte` (ou `ws://` dans les tests).
    pub url: String,
    pub server: Id,
    /// Identifiant du groupe de chiffrement DAVE.
    pub group: Id,
    pub user: Id,
    pub session: String,
    pub token: String,
    pub role: Role,
    pub force_key: Arc<AtomicBool>,
}

/// Ordres et médias envoyés à la connexion.
pub enum Ctl {
    /// `clock` : position dans la prise de son, en échantillons ; `at` : heure de réception.
    Audio { opus: Vec<u8>, clock: u32, at: std::time::Instant },
    AudioEnd,
    VideoOn { w: usize, h: usize, bitrate: u32, fps: u32 },
    Video(Vec<u8>),
    VideoOff,
    SourceEnded,
}

pub enum ConnEv {
    Ready,
    /// Chiffrement de bout en bout actif ou non.
    Private(bool),
    SourceEnded,
    Ended { code: u16, reason: String },
}

/// Au-delà, un paquet audio n'est plus du direct.
const MAX_AGE: Duration = Duration::from_millis(200);

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

fn fail(e: impl std::fmt::Display) -> (u16, String) {
    (0, e.to_string())
}

pub async fn run(
    p: Params,
    hub: Arc<Hub>,
    ctl: UnboundedReceiver<Ctl>,
    out: UnboundedSender<(u64, ConnEv)>,
) {
    let conn = p.conn;
    let (code, reason) = match open(p, hub.clone(), out.clone()).await {
        Ok(c) => {
            let _ = out.send((conn, ConnEv::Ready));
            c.serve(ctl).await
        }
        Err(e) => e,
    };
    hub.mixer.lock().unwrap().remove_conn(conn);
    let _ = out.send((conn, ConnEv::Ended { code, reason }));
}

struct Dave {
    session: Option<DaveSession>,
    version: u16,
    downgrades: HashMap<u16, u16>,
}

struct RemoteVideo {
    user: Id,
    asm: Assembler,
    waiting_key: bool,
    frames: mpsc::Sender<Vec<u8>>,
    need_key: Arc<AtomicBool>,
    asked_key: Option<Instant>,
}

/// Compteurs d'un flux sortant.
#[derive(Default)]
struct Sent {
    ssrc: u32,
    seq: u16,
    ts: u32,
    packets: u32,
    bytes: u32,
}

struct Conn {
    p: Params,
    hub: Arc<Hub>,
    out: UnboundedSender<(u64, ConnEv)>,
    ws: Socket,
    udp: UdpSocket,
    crypto: Crypto,
    seq_ack: i64,
    dave: Dave,
    private: Option<bool>,
    known: HashSet<Id>,
    audio: Sent,
    video: Sent,
    rtx: Sent,
    video_on: bool,
    speaking: bool,
    video_epoch: Instant,
    /// Décalage entre l'horloge du micro et celle du flux, fixé au premier paquet.
    clock_base: Option<u32>,
    /// Heure de réception du dernier paquet audio.
    audio_at: std::time::Instant,
    /// Pire retard entre micro et envoi, paquets jetés, aller-retour du serveur.
    worst: Duration,
    stale: u32,
    beat_at: Instant,
    ping: Duration,
    queue: VecDeque<Packet>,
    history: VecDeque<Packet>,
    users: HashMap<u32, Id>,
    tracks: HashMap<u32, Track>,
    videos: HashMap<u32, RemoteVideo>,
    rtx_of: HashMap<u32, u32>,
}

fn close_info(m: Option<Result<Ws, tokio_tungstenite::tungstenite::Error>>) -> (u16, String) {
    match m {
        Some(Ok(Ws::Close(Some(f)))) => (f.code.into(), f.reason.to_string()),
        Some(Err(e)) => fail(e),
        _ => fail("connexion fermée"),
    }
}

/// Attend un message JSON d'un type donné pendant l'ouverture.
async fn expect(ws: &mut Socket, op: u64, early: &mut Vec<Ws>) -> Result<Value, (u16, String)> {
    let wait = async {
        loop {
            match ws.next().await {
                Some(Ok(Ws::Text(t))) => {
                    let v: Value = serde_json::from_str(&t).map_err(fail)?;
                    if v["op"].as_u64() == Some(op) {
                        return Ok(v);
                    }
                    early.push(Ws::Text(t));
                }
                Some(Ok(b @ Ws::Binary(_))) => early.push(b),
                Some(Ok(Ws::Ping(_) | Ws::Pong(_))) => {}
                other => return Err(close_info(other)),
            }
        }
    };
    timeout(Duration::from_secs(15), wait).await.map_err(|_| fail("pas de réponse du serveur vocal"))?
}

async fn open(
    p: Params,
    hub: Arc<Hub>,
    out: UnboundedSender<(u64, ConnEv)>,
) -> Result<Conn, (u16, String)> {
    let connect = connect_async(format!("{}/?v=8", p.url));
    let (mut ws, _) = timeout(Duration::from_secs(15), connect).await.map_err(fail)?.map_err(fail)?;
    let streams = match p.role {
        Role::Call => json!([{"type": "video", "rid": "100", "quality": 100}]),
        Role::Share => json!([{"type": "screen", "rid": "100", "quality": 100}]),
        Role::Watch => json!([]),
    };
    let identify = json!({"op": 0, "d": {
        "server_id": p.server.to_string(), "user_id": p.user.to_string(), "session_id": p.session,
        "token": p.token, "video": true, "streams": streams,
        "max_dave_protocol_version": davey::DAVE_PROTOCOL_VERSION}});
    ws.send(Ws::text(identify.to_string())).await.map_err(fail)?;

    let mut early = vec![];
    let ready = expect(&mut ws, 2, &mut early).await?;
    let r = &ready["d"];
    let udp = UdpSocket::bind("0.0.0.0:0").await.map_err(fail)?;
    udp.connect((text(&r["ip"]), r["port"].as_u64().unwrap_or(0) as u16)).await.map_err(fail)?;
    let ssrc = r["ssrc"].as_u64().unwrap_or(0) as u32;
    let (address, port) = discover(&udp, ssrc).await?;
    let mode = MODES
        .into_iter()
        .find(|m| list(&r["modes"]).iter().any(|x| x == m))
        .ok_or_else(|| fail("aucun chiffrement commun avec le serveur"))?;
    let select = json!({"op": 1, "d": {
        "protocol": "udp", "data": {"address": address, "port": port, "mode": mode},
        "codecs": [
            {"name": "opus", "type": "audio", "priority": 1000, "payload_type": OPUS_PT},
            {"name": "H264", "type": "video", "priority": 1000, "payload_type": H264_PT,
             "rtx_payload_type": RTX_PT, "encode": true, "decode": true}]}});
    ws.send(Ws::text(select.to_string())).await.map_err(fail)?;
    let desc = expect(&mut ws, 4, &mut early).await?;
    let d = &desc["d"];
    let key: Vec<u8> = list(&d["secret_key"]).iter().filter_map(|b| b.as_u64()).map(|b| b as u8).collect();
    let crypto = Crypto::new(&text(&d["mode"]), &key).ok_or_else(|| fail("clé de session invalide"))?;

    let stream = &r["streams"][0];
    let video_ssrc = stream["ssrc"].as_u64().map_or(ssrc + 1, |s| s as u32);
    let rtx_ssrc = stream["rtx_ssrc"].as_u64().map_or(video_ssrc + 1, |s| s as u32);
    let sent = |ssrc| Sent { ssrc, seq: rand::random(), ts: rand::random(), ..Default::default() };
    let mut c = Conn {
        known: HashSet::from([p.user]),
        dave: Dave { session: None, version: 0, downgrades: HashMap::new() },
        audio: sent(ssrc),
        video: sent(video_ssrc),
        rtx: sent(rtx_ssrc),
        p,
        hub,
        out,
        ws,
        udp,
        crypto,
        seq_ack: -1,
        private: None,
        video_on: false,
        speaking: false,
        video_epoch: Instant::now(),
        clock_base: None,
        audio_at: std::time::Instant::now(),
        worst: Duration::ZERO,
        stale: 0,
        beat_at: Instant::now(),
        ping: Duration::ZERO,
        queue: VecDeque::new(),
        history: VecDeque::new(),
        users: HashMap::new(),
        tracks: HashMap::new(),
        videos: HashMap::new(),
        rtx_of: HashMap::new(),
    };
    for v in [&ready, &desc] {
        c.seq_ack = v["seq"].as_i64().unwrap_or(c.seq_ack);
    }
    for m in early {
        c.on_ws(m).await?;
    }
    c.start_dave(d["dave_protocol_version"].as_u64().unwrap_or(0) as u16).await?;
    c.json(json!({"op": 15, "d": {"any": 100}})).await?;
    Ok(c)
}

/// Demande au serveur notre adresse publique.
async fn discover(udp: &UdpSocket, ssrc: u32) -> Result<(String, u16), (u16, String)> {
    let mut req = [0u8; 74];
    req[..4].copy_from_slice(&[0, 1, 0, 70]);
    req[4..8].copy_from_slice(&ssrc.to_be_bytes());
    let mut buf = [0u8; 1500];
    for _ in 0..5 {
        udp.send(&req).await.map_err(fail)?;
        if let Ok(Ok(n)) = timeout(Duration::from_secs(1), udp.recv(&mut buf)).await {
            if n >= 74 && buf[..2] == [0, 2] {
                let ip = buf[8..72].split(|b| *b == 0).next().unwrap_or_default();
                return Ok((String::from_utf8_lossy(ip).into(), u16::from_be_bytes([buf[72], buf[73]])));
            }
        }
    }
    Err(fail("le trafic UDP semble bloqué (pare-feu ou VPN ?)"))
}

type Step = Result<(), (u16, String)>;

impl Conn {
    async fn json(&mut self, v: Value) -> Step {
        self.ws.send(Ws::text(v.to_string())).await.map_err(fail)
    }
    async fn binary(&mut self, op: u8, parts: &[&[u8]]) -> Step {
        let mut b = vec![op];
        parts.iter().for_each(|p| b.extend(*p));
        self.ws.send(Ws::binary(b)).await.map_err(fail)
    }

    async fn serve(mut self, mut ctl: UnboundedReceiver<Ctl>) -> (u16, String) {
        let mut beat = interval(Duration::from_secs(5));
        let mut tick = interval(Duration::from_millis(20));
        let mut pace = interval(Duration::from_millis(4));
        pace.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let slow_period = Duration::from_secs(5);
        let mut slow = interval_at(Instant::now() + slow_period, slow_period);
        let (mut buf, mut nonce, mut acked) = (vec![0u8; 2048], 0u64, Instant::now());
        loop {
            let step = tokio::select! {
                // La voix passe toujours en premier.
                biased;
                c = ctl.recv() => match c {
                    Some(c) => self.on_ctl(c).await,
                    None => return (1000, String::new()),
                },
                m = self.ws.next() => match m {
                    Some(Ok(m @ (Ws::Text(_) | Ws::Binary(_)))) => {
                        acked = Instant::now();
                        self.on_ws(m).await
                    }
                    Some(Ok(Ws::Ping(_) | Ws::Pong(_) | Ws::Frame(_))) => Ok(()),
                    other => return close_info(other),
                },
                _ = beat.tick() => {
                    if acked.elapsed() > Duration::from_secs(20) {
                        return fail("le serveur vocal ne répond plus");
                    }
                    nonce += 1;
                    self.beat_at = Instant::now();
                    if nonce % 6 == 0 {
                        self.report_delay();
                    }
                    self.json(json!({"op": 3, "d": {"t": nonce, "seq_ack": self.seq_ack}})).await
                }
                _ = pace.tick(), if !self.queue.is_empty() => {
                    for _ in 0..12 {
                        let Some(p) = self.queue.pop_front() else { break };
                        self.send_rtp(&p).await;
                        self.history.push_back(p);
                    }
                    let extra = self.history.len().saturating_sub(1024);
                    self.history.drain(..extra);
                    Ok(())
                }
                _ = tick.tick() => { self.on_tick().await; Ok(()) }
                _ = slow.tick() => { self.keepalive().await; Ok(()) }
                // Une erreur UDP isolée (ICMP) n'est pas fatale.
                r = self.udp.recv(&mut buf) => { if let Ok(n) = r { self.on_udp(&buf[..n]).await; } Ok(()) }
            };
            if let Err(e) = step {
                return e;
            }
        }
    }

    // --- Messages de contrôle ---

    async fn on_ws(&mut self, m: Ws) -> Step {
        match m {
            Ws::Text(t) => {
                let v: Value = serde_json::from_str(&t).unwrap_or_default();
                if let Some(s) = v["seq"].as_i64() {
                    self.seq_ack = s;
                }
                self.on_json(v["op"].as_u64().unwrap_or(999), &v["d"]).await
            }
            Ws::Binary(b) if b.len() >= 3 => {
                self.seq_ack = u16::from_be_bytes([b[0], b[1]]) as i64;
                self.on_mls(b[2], &b[3..]).await
            }
            _ => Ok(()),
        }
    }

    async fn on_json(&mut self, op: u64, d: &Value) -> Step {
        let transition = d["transition_id"].as_u64().unwrap_or(0) as u16;
        match op {
            5 => {
                self.users.insert(d["ssrc"].as_u64().unwrap_or(0) as u32, id(&d["user_id"]));
            }
            6 => self.ping = self.beat_at.elapsed(),
            11 => self.known.extend(list(&d["user_ids"]).iter().map(id)),
            12 => self.on_video_state(d),
            13 => {
                let gone = id(&d["user_id"]);
                self.known.remove(&gone);
                let users = &self.users;
                self.tracks.retain(|s, _| users.get(s) != Some(&gone));
                self.users.retain(|_, u| *u != gone);
                self.videos.retain(|_, v| v.user != gone);
            }
            21 => {
                let version = d["protocol_version"].as_u64().unwrap_or(0) as u16;
                if version == 0 {
                    self.dave.downgrades.insert(transition, 0);
                    if let Some(s) = &mut self.dave.session {
                        s.set_passthrough_mode(true, None);
                    }
                }
                if let Some(s) = &mut self.dave.session {
                    let _ = s.prepare_transition(transition, version);
                }
                if transition == 0 {
                    self.execute(0);
                } else {
                    self.json(json!({"op": 23, "d": {"transition_id": transition}})).await?;
                }
            }
            22 => self.execute(transition),
            24 if d["epoch"].as_u64() == Some(1) => {
                self.start_dave(d["protocol_version"].as_u64().unwrap_or(1) as u16).await?;
            }
            _ => {}
        }
        self.report_privacy();
        Ok(())
    }

    fn execute(&mut self, transition: u16) {
        if let Some(v) = self.dave.downgrades.remove(&transition) {
            self.dave.version = v;
        }
        if let Some(s) = &mut self.dave.session {
            let _ = s.execute_transition(transition);
        }
    }

    /// (Ré)initialise le chiffrement de bout en bout et publie notre clé.
    async fn start_dave(&mut self, version: u16) -> Step {
        self.dave.version = version;
        let Some(v) = NonZeroU16::new(version) else {
            self.report_privacy();
            return Ok(());
        };
        let (user, group) = (self.p.user, self.p.group);
        match &mut self.dave.session {
            Some(s) => s.reinit(v, user, group, None).map_err(fail)?,
            None => self.dave.session = Some(DaveSession::new(v, user, group, None).map_err(fail)?),
        }
        let session = self.dave.session.as_mut().expect("créée juste au-dessus");
        let key = session.create_key_package().map_err(fail)?;
        self.binary(26, &[&key]).await?;
        self.report_privacy();
        Ok(())
    }

    async fn on_mls(&mut self, op: u8, body: &[u8]) -> Step {
        let known: Vec<Id> = self.known.iter().copied().collect();
        let Some(s) = &mut self.dave.session else { return Ok(()) };
        match op {
            25 => {
                let _ = s.set_external_sender(body);
            }
            27 if !body.is_empty() => {
                let kind = if body[0] == 0 { ProposalsOperationType::APPEND } else { ProposalsOperationType::REVOKE };
                if let Ok(Some(c)) = s.process_proposals(kind, &body[1..], Some(&known)) {
                    self.binary(28, &[&c.commit, &c.welcome.unwrap_or_default()]).await?;
                }
            }
            29 | 30 if body.len() > 2 => {
                let transition = u16::from_be_bytes([body[0], body[1]]);
                let done = if op == 29 {
                    s.process_commit(&body[2..]).map_err(|e| e.to_string())
                } else {
                    s.process_welcome(&body[2..], Some(&known)).map(|_| true).map_err(|e| e.to_string())
                };
                match done {
                    Ok(false) => {}
                    Ok(true) => {
                        let version = self.dave.version;
                        let _ = s.prepare_transition(transition, version);
                        if transition != 0 {
                            self.json(json!({"op": 23, "d": {"transition_id": transition}})).await?;
                        }
                    }
                    Err(_) => {
                        // Le serveur nous réinvitera avec la nouvelle clé.
                        self.json(json!({"op": 31, "d": {"transition_id": transition}})).await?;
                        self.start_dave(self.dave.version).await?;
                    }
                }
            }
            _ => {}
        }
        self.report_privacy();
        Ok(())
    }

    fn can_send(&self) -> bool {
        self.dave.version == 0 || self.dave.session.as_ref().is_some_and(DaveSession::can_encrypt)
    }
    fn report_privacy(&mut self) {
        let now = self.dave.version != 0 && self.can_send();
        if self.private != Some(now) {
            self.private = Some(now);
            let _ = self.out.send((self.p.conn, ConnEv::Private(now)));
            if now {
                self.p.force_key.store(true, Relaxed);
            }
        }
    }

    // --- Envoi ---

    fn protect(&mut self, media: MediaType, codec: Codec, data: Vec<u8>) -> Option<Vec<u8>> {
        if self.dave.version == 0 {
            return Some(data);
        }
        // Jamais d'envoi en clair quand le chiffrement est attendu.
        let s = self.dave.session.as_mut()?;
        s.encrypt(media, codec, &data).ok().map(|c| c.into_owned())
    }
    async fn send_rtp(&mut self, p: &Packet) {
        let raw = self.crypto.seal_rtp(p);
        let _ = self.udp.send(&raw).await;
    }

    async fn speak(&mut self, on: bool) -> Step {
        if self.speaking == on {
            return Ok(());
        }
        self.speaking = on;
        let flags = match self.p.role {
            Role::Call => 1,
            _ => 2,
        };
        self.json(json!({"op": 5, "d": {"speaking": if on { flags } else { 0 }, "delay": 0, "ssrc": self.audio.ssrc}}))
            .await
    }

    async fn on_ctl(&mut self, c: Ctl) -> Step {
        match c {
            Ctl::Audio { opus, clock, at } => {
                // Son resté en attente (ouverture de l'appel, réseau bloqué) : l'envoyer retarderait tout le reste.
                if at.elapsed() > MAX_AGE {
                    self.stale += 1;
                    return Ok(());
                }
                if !self.can_send() {
                    return Ok(());
                }
                self.speak(true).await?;
                if self.p.role == Role::Call {
                    self.hub.heard(self.p.user);
                }
                self.send_audio(opus, clock).await;
                self.audio_at = at;
                self.worst = self.worst.max(at.elapsed());
            }
            Ctl::AudioEnd => self.speak(false).await?,
            Ctl::VideoOn { w, h, bitrate, fps } => {
                if self.p.role == Role::Share {
                    self.speak(true).await?;
                }
                self.video_on = true;
                let kind = if self.p.role == Role::Share { "screen" } else { "video" };
                let stream = json!({"type": kind, "rid": "100", "ssrc": self.video.ssrc, "active": true,
                    "quality": 100, "rtx_ssrc": self.rtx.ssrc, "max_bitrate": bitrate, "max_framerate": fps,
                    "max_resolution": {"type": "fixed", "width": w, "height": h}});
                self.json(json!({"op": 12, "d": {"audio_ssrc": self.audio.ssrc, "video_ssrc": self.video.ssrc,
                    "rtx_ssrc": self.rtx.ssrc, "streams": [stream]}}))
                    .await?;
            }
            Ctl::VideoOff => {
                self.video_on = false;
                self.queue.clear();
                self.json(json!({"op": 12, "d": {"audio_ssrc": self.audio.ssrc, "video_ssrc": 0,
                    "rtx_ssrc": 0, "streams": []}}))
                    .await?;
            }
            Ctl::Video(frame) => self.queue_video(frame),
            Ctl::SourceEnded => {
                let _ = self.out.send((self.p.conn, ConnEv::SourceEnded));
            }
        }
        Ok(())
    }

    /// Mesures sans contenu, pour comprendre un retard signalé.
    fn report_delay(&mut self) {
        if self.p.role == Role::Call && self.audio.packets > 0 {
            crate::journal::log(&format!(
                "voix : micro {} ms, {} ms au pire jusqu'à l'envoi, {} paquets trop vieux jetés, serveur à {} ms",
                self.hub.mic_delay.load(Relaxed), self.worst.as_millis(), self.stale, self.ping.as_millis()
            ));
        }
        (self.worst, self.stale) = (Duration::ZERO, 0);
    }

    async fn send_audio(&mut self, opus: Vec<u8>, clock: u32) {
        let Some(payload) = self.protect(MediaType::AUDIO, Codec::OPUS, opus) else { return };
        let a = &mut self.audio;
        a.seq = a.seq.wrapping_add(1);
        let base = *self.clock_base.get_or_insert(a.ts.wrapping_sub(clock));
        a.ts = base.wrapping_add(clock);
        a.packets += 1;
        a.bytes = a.bytes.wrapping_add(payload.len() as u32);
        let p = Packet { pt: OPUS_PT, marker: false, seq: a.seq, ts: a.ts, ssrc: a.ssrc, payload };
        self.send_rtp(&p).await;
    }

    fn video_clock(&self) -> u32 {
        (self.video_epoch.elapsed().as_micros() * 9 / 100) as u32
    }

    fn queue_video(&mut self, frame: Vec<u8>) {
        if !self.video_on || !self.can_send() {
            self.p.force_key.store(true, Relaxed);
            return;
        }
        if self.queue.len() > 1500 {
            // Réseau saturé : on saute des images plutôt que de prendre du retard.
            self.queue.clear();
            self.p.force_key.store(true, Relaxed);
            return;
        }
        let Some(frame) = self.protect(MediaType::VIDEO, Codec::H264, frame) else { return };
        let ts = self.video_clock();
        let parts = packetize(&frame);
        let last = parts.len().saturating_sub(1);
        let v = &mut self.video;
        v.ts = ts;
        for (i, payload) in parts.into_iter().enumerate() {
            v.seq = v.seq.wrapping_add(1);
            v.packets += 1;
            v.bytes = v.bytes.wrapping_add(payload.len() as u32);
            self.queue.push_back(Packet { pt: H264_PT, marker: i == last, seq: v.seq, ts, ssrc: v.ssrc, payload });
        }
    }

    async fn resend(&mut self, seq: u16) {
        let Some(old) = self.history.iter().rev().find(|p| p.seq == seq) else { return };
        self.rtx.seq = self.rtx.seq.wrapping_add(1);
        let payload = [&seq.to_be_bytes()[..], &old.payload].concat();
        let p = Packet { pt: RTX_PT, marker: old.marker, seq: self.rtx.seq, ts: old.ts, ssrc: self.rtx.ssrc, payload };
        self.send_rtp(&p).await;
    }

    async fn rtcp(&mut self, kind: u8, count: u8, sender: u32, body: &[u8]) {
        let raw = self.crypto.seal_rtcp(kind, count, sender, body);
        let _ = self.udp.send(&raw).await;
    }

    async fn keepalive(&mut self) {
        let ping = [0x13, 0x37, 0xCA, 0xFE, 0, 0, 0, 0];
        let _ = self.udp.send(&ping).await;
        // Rapports d'émission : permettent aux autres de caler l'horloge.
        let since_1900 = chrono::Utc::now().timestamp_micros() as f64 / 1e6 + 2_208_988_800.0;
        let ntp = (since_1900 * 4_294_967_296.0) as u64;
        // L'heure du rapport et l'horodatage doivent désigner le même instant : sinon
        // l'application d'en face retarde le son pour le recaler sur l'image.
        let audio_now = self.audio.ts.wrapping_add((self.audio_at.elapsed().as_micros() * 48 / 1000) as u32);
        let video_now = self.video_clock();
        for (s, ts, on) in [(&self.audio, audio_now, true), (&self.video, video_now, self.video_on)] {
            if !on || s.packets == 0 {
                continue;
            }
            let mut body = ntp.to_be_bytes().to_vec();
            for v in [ts, s.packets, s.bytes] {
                body.extend(v.to_be_bytes());
            }
            let raw = self.crypto.seal_rtcp(200, 0, s.ssrc, &body);
            let _ = self.udp.send(&raw).await;
        }
    }

    // --- Réception ---

    fn key(&self, user: Id) -> Key {
        Key { stream: self.p.role != Role::Call, user }
    }

    fn on_video_state(&mut self, d: &Value) {
        let user = id(&d["user_id"]);
        if user == self.p.user {
            return;
        }
        self.users.insert(d["audio_ssrc"].as_u64().unwrap_or(0) as u32, user);
        let mut live = HashSet::new();
        let main = json!([{"ssrc": d["video_ssrc"], "rtx_ssrc": d["rtx_ssrc"]}]);
        let streams = if list(&d["streams"]).is_empty() { &main } else { &d["streams"] };
        for s in list(streams).iter().filter(|s| s["active"].as_bool() != Some(false)) {
            let ssrc = s["ssrc"].as_u64().unwrap_or(0) as u32;
            if ssrc == 0 {
                continue;
            }
            live.insert(ssrc);
            self.users.insert(ssrc, user);
            self.rtx_of.insert(s["rtx_ssrc"].as_u64().map_or(ssrc + 1, |s| s as u32), ssrc);
            if !self.videos.contains_key(&ssrc) {
                let need_key = Arc::new(AtomicBool::new(false));
                let frames = video::decode_thread(self.hub.clone(), self.key(user), need_key.clone());
                let asm = Assembler::default();
                self.videos.insert(ssrc, RemoteVideo { user, asm, waiting_key: true, frames, need_key, asked_key: None });
            }
        }
        self.videos.retain(|s, v| v.user != user || live.contains(s));
    }

    async fn on_udp(&mut self, raw: &[u8]) {
        if is_rtcp(raw) {
            for f in self.crypto.open_rtcp(raw) {
                match f {
                    Feedback::Keyframe => self.p.force_key.store(true, Relaxed),
                    Feedback::Lost(seq) => self.resend(seq).await,
                }
            }
            return;
        }
        let Some(mut p) = self.crypto.open_rtp(raw) else { return };
        match p.pt {
            OPUS_PT => self.on_audio(&p),
            H264_PT => self.on_video(p),
            RTX_PT if p.payload.len() > 2 => {
                if let Some(ssrc) = self.rtx_of.get(&p.ssrc) {
                    p.ssrc = *ssrc;
                    p.seq = u16::from_be_bytes([p.payload[0], p.payload[1]]);
                    p.payload.drain(..2);
                    self.on_video(p);
                }
            }
            _ => {}
        }
    }

    fn reveal(&mut self, user: Id, media: MediaType, data: &[u8]) -> Option<Vec<u8>> {
        match &mut self.dave.session {
            Some(s) if self.dave.version != 0 => s.decrypt(user, media, data).ok(),
            _ => Some(data.to_vec()),
        }
    }

    fn on_audio(&mut self, p: &Packet) {
        let Some(user) = self.users.get(&p.ssrc).copied() else { return };
        let Some(opus) = self.reveal(user, MediaType::AUDIO, &p.payload) else { return };
        if !self.tracks.contains_key(&p.ssrc) {
            let Some(t) = Track::new() else { return };
            self.tracks.insert(p.ssrc, t);
        }
        let track = self.tracks.get_mut(&p.ssrc).expect("insérée juste au-dessus");
        let pcm = track.feed(p.seq, &opus);
        if opus != OPUS_SILENCE_PACKET && self.p.role == Role::Call {
            self.hub.heard(user);
        }
        let volume = self.hub.volume(self.key(user));
        self.hub.mixer.lock().unwrap().push((self.p.conn, p.ssrc), &pcm, volume);
    }

    fn on_video(&mut self, p: Packet) {
        let Some(v) = self.videos.get_mut(&p.ssrc) else { return };
        let user = v.user;
        for frame in v.asm.push(p.seq, p.marker, p.payload) {
            let clear = self.reveal(user, MediaType::VIDEO, &frame);
            let Some(v) = self.videos.get_mut(&p.ssrc) else { return };
            match clear {
                Some(f) if !v.waiting_key || has_keyframe(&f) => {
                    v.waiting_key = false;
                    let _ = v.frames.send(f);
                }
                Some(_) => {}
                None => v.waiting_key = true,
            }
        }
    }

    async fn on_tick(&mut self) {
        let mut feedback = vec![];
        for (ssrc, v) in &mut self.videos {
            let lost = v.asm.tick();
            if !lost.is_empty() {
                let mut body = ssrc.to_be_bytes().to_vec();
                lost.iter().for_each(|s| body.extend([s.to_be_bytes(), [0, 0]].concat()));
                feedback.push((205, body));
            }
            v.waiting_key |= std::mem::take(&mut v.asm.need_key) | v.need_key.swap(false, Relaxed);
            if v.waiting_key && v.asked_key.is_none_or(|t| t.elapsed() > Duration::from_millis(700)) {
                v.asked_key = Some(Instant::now());
                feedback.push((206, ssrc.to_be_bytes().to_vec()));
            }
        }
        for (kind, body) in feedback {
            self.rtcp(kind, 1, self.audio.ssrc, &body).await;
        }
    }
}
