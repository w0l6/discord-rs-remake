//! Faux serveur vocal local : relaie les médias entre deux vrais clients et
//! joue le rôle du serveur dans le protocole de chiffrement DAVE.
use super::{audio, conn::*, rtp::*, video, Config, Hub, In, Key, Manager, VoiceCmd};
use futures_util::{SinkExt, StreamExt};
use openmls::prelude::{tls_codec::Serialize, *};
use openmls_basic_credential::SignatureKeyPair;
use openmls_rust_crypto::OpenMlsRustCrypto;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{atomic::AtomicBool, Arc},
    time::{Duration, Instant},
};
use tokio::{
    net::{TcpListener, UdpSocket},
    sync::mpsc::{unbounded_channel, UnboundedSender},
    time::{sleep, timeout},
};
use tokio_tungstenite::tungstenite::Message as Ws;

const GROUP: u64 = 4242;
const KEY: [u8; 32] = [9; 32];

enum Got {
    Join(UnboundedSender<Ws>),
    Json(usize, Value),
    Bin(usize, Vec<u8>),
}

fn bin(op: u8, body: &[u8]) -> Ws {
    Ws::binary([&[0, 1, op], body].concat())
}

/// `users[i]` reçoit les SSRC `100*(i+1)` (audio), +1 (vidéo), +2 (rtx).
async fn server(users: [u64; 2], drop_every: usize) -> String {
    watched_server(users, drop_every, unbounded_channel().0).await
}
async fn watched_server(users: [u64; 2], drop_every: usize, seen: UnboundedSender<(Instant, u32)>) -> String {
    let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", tcp.local_addr().unwrap());
    let udp = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let port = udp.local_addr().unwrap().port();
    let (tx, mut rx) = unbounded_channel();

    tokio::spawn(async move {
        for n in 0..2 {
            let (sock, _) = tcp.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(sock).await.unwrap();
            let (out, mut out_rx) = unbounded_channel();
            tx.send(Got::Join(out)).ok().unwrap();
            let tx = tx.clone();
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        Some(m) = out_rx.recv() => { if ws.send(m).await.is_err() { return } }
                        m = ws.next() => match m {
                            Some(Ok(Ws::Text(t))) => { let _ = tx.send(Got::Json(n, serde_json::from_str(&t).unwrap())); }
                            Some(Ok(Ws::Binary(b))) => { let _ = tx.send(Got::Bin(n, b.to_vec())); }
                            Some(Ok(_)) => {}
                            _ => return,
                        }
                    }
                }
            });
        }
    });

    // Relais média : déchiffre et rechiffre le transport, comme Discord, sans
    // pouvoir lire le contenu protégé par DAVE.
    tokio::spawn(async move {
        let mut peers: HashMap<usize, SocketAddr> = HashMap::new();
        let open = Crypto::new(MODES[0], &KEY).unwrap();
        let mut seal = Crypto::new(MODES[0], &KEY).unwrap();
        let (mut buf, mut count) = ([0u8; 2048], 0);
        loop {
            // Windows signale ici les paquets refusés par un client parti.
            let Ok((n, from)) = udp.recv_from(&mut buf).await else { continue };
            let raw = &buf[..n];
            if n == 74 && raw[1] == 1 {
                let who = u32::from_be_bytes(raw[4..8].try_into().unwrap()) as usize / 100 - 1;
                peers.insert(who, from);
                let mut r = [0u8; 74];
                r[1] = 2;
                r[8..17].copy_from_slice(b"127.0.0.1");
                r[72..].copy_from_slice(&from.port().to_be_bytes());
                udp.send_to(&r, from).await.unwrap();
                continue;
            }
            let Some(other) = peers.iter().find(|(_, a)| **a != from).map(|(_, a)| *a) else { continue };
            let fwd = if is_rtcp(raw) {
                // Même clé des deux côtés : le paquet peut passer tel quel.
                raw.to_vec()
            } else if let Some(p) = open.open_rtp(raw) {
                count += 1;
                if p.pt == OPUS_PT {
                    let _ = seen.send((Instant::now(), p.ts));
                }
                if p.pt == H264_PT && drop_every > 0 && count % drop_every == 0 {
                    continue;
                }
                seal.seal_rtp(&p)
            } else {
                continue;
            };
            let _ = udp.send_to(&fwd, other).await;
        }
    });

    tokio::spawn(async move {
        let suite = Ciphersuite::MLS_128_DHKEMP256_AES128GCM_SHA256_P256;
        let signer = SignatureKeyPair::new(suite.signature_algorithm()).unwrap();
        let sender = ExternalSender::new(signer.public().into(), BasicCredential::new(vec![0, 1]).into());
        let sender = sender.tls_serialize_detached().unwrap();
        let provider = OpenMlsRustCrypto::default();
        let mut out: Vec<UnboundedSender<Ws>> = vec![];
        let (mut ready, mut keys, mut done) = (0, HashMap::new(), false);
        while let Some(g) = rx.recv().await {
            match g {
                Got::Join(o) => out.push(o),
                Got::Json(n, v) => {
                    let ssrc = 100 * (n as u32 + 1);
                    let send = |v: Value| { let _ = out[n].send(Ws::text(v.to_string())); };
                    match v["op"].as_u64().unwrap() {
                        0 => {
                            assert_eq!(v["d"]["user_id"], users[n].to_string());
                            assert_eq!(v["d"]["max_dave_protocol_version"], 1);
                            send(json!({"op": 8, "d": {"heartbeat_interval": 5000}}));
                            send(json!({"op": 2, "d": {"ssrc": ssrc, "ip": "127.0.0.1", "port": port, "modes": MODES,
                                "streams": [{"ssrc": ssrc + 1, "rtx_ssrc": ssrc + 2, "rid": "100"}]}}));
                        }
                        1 => {
                            assert_eq!(v["d"]["data"]["address"], "127.0.0.1");
                            send(json!({"op": 4, "d": {"mode": MODES[0], "secret_key": KEY, "dave_protocol_version": 1}}));
                            send(json!({"op": 11, "d": {"user_ids": users.map(|u| u.to_string())}}));
                            let _ = out[n].send(bin(25, &sender));
                        }
                        op @ (5 | 12) => {
                            let mut d = v["d"].clone();
                            d["user_id"] = json!(users[n].to_string());
                            if let Some(o) = out.get(1 - n) {
                                let _ = o.send(Ws::text(json!({"op": op, "d": d}).to_string()));
                            }
                        }
                        23 => {
                            ready += 1;
                            if ready == 2 {
                                for o in &out {
                                    let _ = o.send(Ws::text(json!({"op": 22, "d": {"transition_id": 7}}).to_string()));
                                }
                            }
                        }
                        3 | 15 => {}
                        op => panic!("message inattendu : {op}"),
                    }
                }
                Got::Bin(n, b) if b[0] == 26 => {
                    keys.insert(n, b[1..].to_vec());
                    if keys.len() == 2 {
                        // Le premier arrivé crée le groupe et y invite le second.
                        sleep(Duration::from_millis(100)).await;
                        let kp = KeyPackageIn::tls_deserialize_exact_bytes(&keys[&1]).unwrap();
                        let kp = kp.validate(provider.crypto(), ProtocolVersion::Mls10).unwrap();
                        let msg = ExternalProposal::new_add::<OpenMlsRustCrypto>(
                            kp, GroupId::from_slice(&GROUP.to_be_bytes()), GroupEpoch::from(0), &signer,
                            SenderExtensionIndex::new(0),
                        )
                        .unwrap();
                        let p = VLBytes::new(msg.tls_serialize_detached().unwrap()).tls_serialize_detached().unwrap();
                        let _ = out[0].send(bin(27, &[&[0], &p[..]].concat()));
                    }
                }
                Got::Bin(0, b) if b[0] == 28 && !done => {
                    done = true;
                    let (_, welcome) = MlsMessageIn::tls_deserialize_bytes(&b[1..]).unwrap();
                    let commit = &b[1..b.len() - welcome.len()];
                    let _ = out[0].send(bin(29, &[&[0, 7], commit].concat()));
                    let _ = out[1].send(bin(30, &[&[0, 7], welcome].concat()));
                }
                Got::Bin(n, b) => panic!("binaire inattendu : {} de {n}", b[0]),
            }
        }
    });
    url
}

struct Client {
    hub: Arc<Hub>,
    ctl: UnboundedSender<Ctl>,
    ev: tokio::sync::mpsc::UnboundedReceiver<(u64, ConnEv)>,
    force_key: Arc<AtomicBool>,
}
fn client(url: &str, user: u64, role: Role) -> Client {
    let hub = Hub::new(Default::default(), Config::load(None));
    let force_key = Arc::new(AtomicBool::new(false));
    let p = Params {
        conn: 1, url: url.into(), server: 1, group: GROUP, user, session: "s".into(), token: "t".into(), role,
        force_key: force_key.clone(),
    };
    let ((ctl, rx), (tx, ev)) = (unbounded_channel(), unbounded_channel());
    tokio::spawn(run(p, hub.clone(), rx, tx));
    Client { hub, ctl, ev, force_key }
}
async fn wait_private(c: &mut Client) {
    let wait = async {
        loop {
            match c.ev.recv().await.expect("connexion fermée").1 {
                ConnEv::Private(true) => return,
                ConnEv::Ended { code, reason } => panic!("{code} {reason}"),
                _ => {}
            }
        }
    };
    timeout(Duration::from_secs(10), wait).await.expect("chiffrement jamais actif");
}

fn speech(enc: &mut audio::Encoder, n: usize) -> Ctl {
    let opus = enc.encode(&audio::tests::tone(n)).unwrap();
    Ctl::Audio { opus, clock: (n * audio::FRAME) as u32, at: Instant::now() }
}

/// Retard que l'application d'en face croit voir : écart entre l'arrivée des
/// paquets et leur horodatage. C'est lui qui règle sa réserve de son.
#[tokio::test(flavor = "multi_thread")]
async fn pauses_do_not_look_like_delay() {
    let (tx, mut seen) = unbounded_channel();
    let url = watched_server([11, 22], 0, tx).await;
    let mut a = client(&url, 11, Role::Call);
    let mut opus = audio::Encoder::new(1).unwrap();
    // Parole captée avant que l'appel soit prêt : elle ne doit pas partir en rafale.
    let old = Instant::now().checked_sub(Duration::from_secs(1)).unwrap();
    for _ in 0..50 {
        a.ctl.send(Ctl::Audio { opus: vec![1, 2, 3], clock: 0, at: old }).ok().unwrap();
    }
    sleep(Duration::from_millis(200)).await;
    let mut b = client(&url, 22, Role::Call);
    wait_private(&mut a).await;
    wait_private(&mut b).await;
    let start = Instant::now();
    for n in (0..25).chain(125..150) {
        sleep((Duration::from_millis(20) * n as u32).saturating_sub(start.elapsed())).await;
        a.ctl.send(speech(&mut opus, n)).ok().unwrap();
    }
    sleep(Duration::from_millis(100)).await;
    let mut late = vec![];
    let mut first = None;
    while let Ok((at, ts)) = seen.try_recv() {
        let (t0, ts0) = *first.get_or_insert((at, ts));
        late.push((at - t0).as_secs_f64() * 1000.0 - ts.wrapping_sub(ts0) as i32 as f64 / 48.0);
    }
    assert!(late.len() == 50, "{} paquets reçus", late.len());
    let spread = late.iter().fold(f64::MIN, |a, b| a.max(*b)) - late.iter().fold(f64::MAX, |a, b| a.min(*b));
    println!("retard apparent après 2 s de pause : {spread:.0} ms");
    assert!(spread < 100.0, "{spread:.0} ms");
}

async fn exchange(role: Role, viewer: Role, drop_every: usize) {
    let url = server([11, 22], drop_every).await;
    let mut a = client(&url, 11, role);
    // Le premier doit être arrivé avant le second.
    sleep(Duration::from_millis(200)).await;
    let mut b = client(&url, 22, viewer);
    wait_private(&mut a).await;
    wait_private(&mut b).await;

    let mut opus = audio::Encoder::new(1).unwrap();
    let mut h264 = video::encoder(2_000_000, 30).unwrap();
    let yuv = video::to_i420(&video::tests::picture(640, 360), 640, 360);
    a.ctl.send(Ctl::VideoOn { w: 640, h: 360, bitrate: 2_000_000, fps: 30 }).ok().unwrap();
    let key = Key { stream: role != Role::Call, user: 11 };
    let (mut heard, mut shown) = (false, 0);
    for n in 0..150 {
        a.ctl.send(speech(&mut opus, n)).ok().unwrap();
        if a.force_key.swap(false, std::sync::atomic::Ordering::Relaxed) {
            h264.force_intra_frame();
        }
        let data = h264.encode(&yuv).unwrap().to_vec();
        if !data.is_empty() {
            a.ctl.send(Ctl::Video(data)).ok().unwrap();
        }
        sleep(Duration::from_millis(20)).await;
        heard |= b.hub.mixer.lock().unwrap().loudest() > 0.3;
        if let Some(f) = b.hub.frames.lock().unwrap().get(&key) {
            assert_eq!((f.w, f.h), (640, 360));
            video::tests::check(f);
            shown = f.serial;
        }
    }
    assert!(heard, "aucun son reçu");
    assert!(shown > 60, "seulement {shown} images reçues");
    if role == Role::Call {
        assert!(b.hub.is_talking(11));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn two_clients_talk_and_see_each_other_encrypted() {
    exchange(Role::Call, Role::Call, 0).await;
}
#[tokio::test(flavor = "multi_thread")]
async fn screen_share_survives_lost_packets() {
    exchange(Role::Share, Role::Watch, 15).await;
}

/// Parcours complet vu de l'application : rejoindre un salon, regarder un
/// partage d'écran, puis raccrocher.
#[tokio::test(flavor = "multi_thread")]
async fn manager_joins_watches_and_leaves() {
    let hub = Hub::new(Default::default(), Config::load(None));
    let ((tx, rx), (gw, mut sent)) = (unbounded_channel(), unbounded_channel::<Value>());
    let (view_tx, mut view) = tokio::sync::watch::channel(None);
    tokio::spawn(Manager::run(hub.clone(), rx, move |v| { let _ = view_tx.send(v); }));
    let send = |i: In| tx.send(i).ok().unwrap();
    let event = |t: &str, d: Value| send(In::Dispatch(t.into(), d));
    send(In::Gateway(gw));
    event("READY", json!({"user": {"id": "11"}, "session_id": "s"}));

    send(In::Cmd(VoiceCmd::Join { guild: 1, channel: GROUP }));
    let join = sent.recv().await.unwrap();
    assert_eq!((&join["op"], &join["d"]["guild_id"], &join["d"]["channel_id"]), (&json!(4), &json!("1"), &json!("4242")));
    let url = server([11, 22], 0).await;
    event("VOICE_SERVER_UPDATE", json!({"guild_id": "1", "endpoint": url, "token": "t"}));
    sleep(Duration::from_millis(200)).await;
    let _friend = client(&url, 22, Role::Call);
    let ready = view.wait_for(|v: &Option<super::CallView>| v.as_ref().is_some_and(|v| v.connected && v.private));
    timeout(Duration::from_secs(10), ready).await.expect("appel jamais établi").unwrap();

    send(In::Cmd(VoiceCmd::Watch(22)));
    let watch = sent.recv().await.unwrap();
    assert_eq!((&watch["op"], &watch["d"]["stream_key"]), (&json!(20), &json!("guild:1:4242:22")));
    let url = server([11, 22], 0).await;
    let key = "guild:1:4242:22";
    event("STREAM_CREATE", json!({"stream_key": key, "rtc_server_id": (GROUP + 1).to_string()}));
    event("STREAM_SERVER_UPDATE", json!({"stream_key": key, "endpoint": url, "token": "t"}));
    sleep(Duration::from_millis(200)).await;
    let mut streamer = client(&url, 22, Role::Share);
    wait_private(&mut streamer).await;
    let mut h264 = video::encoder(2_000_000, 30).unwrap();
    let yuv = video::to_i420(&video::tests::picture(640, 360), 640, 360);
    streamer.ctl.send(Ctl::VideoOn { w: 640, h: 360, bitrate: 2_000_000, fps: 30 }).ok().unwrap();
    let k = Key { stream: true, user: 22 };
    for _ in 0..100 {
        h264.force_intra_frame();
        streamer.ctl.send(Ctl::Video(h264.encode(&yuv).unwrap().to_vec())).ok().unwrap();
        sleep(Duration::from_millis(30)).await;
        if hub.frames.lock().unwrap().contains_key(&k) {
            break;
        }
    }
    video::tests::check(hub.frames.lock().unwrap().get(&k).expect("partage jamais affiché"));

    send(In::Cmd(VoiceCmd::Leave));
    let leave = sent.recv().await.unwrap();
    assert_eq!((&leave["op"], &leave["d"]["channel_id"]), (&json!(4), &Value::Null));
    timeout(Duration::from_secs(2), view.wait_for(Option::is_none)).await.unwrap().unwrap();
}

/// Matériel réel : capture l'écran principal en mémoire et ouvre la sortie
/// audio (silencieuse). `cargo test -- --ignored`
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn real_screen_and_speakers() {
    let hub = Hub::new(Default::default(), Config::load(None));
    let _out = audio::start(hub.clone(), None);
    let (tx, mut rx) = unbounded_channel();
    let key = Key { stream: true, user: 1 };
    let cap = video::start(hub.clone(), video::Source::Monitor(1), key, tx, Default::default());
    let (mut on, mut frames, mut keyframes) = (false, 0, 0);
    let _ = timeout(Duration::from_secs(4), async {
        while let Some(c) = rx.recv().await {
            match c {
                Ctl::VideoOn { .. } => on = true,
                Ctl::Video(d) => { frames += 1; keyframes += has_keyframe(&d) as u32; }
                _ => {}
            }
        }
    })
    .await;
    println!("{frames} images en 4 s, dont {keyframes} complètes ; alertes : {:?}", hub.take_warnings());
    println!("{} cibles de partage, {} caméras, {} micros, {} sorties", video::share_targets().len(),
        video::cameras().len(), audio::devices(true).len(), audio::devices(false).len());
    assert!(on && frames > 0 && keyframes > 0);
    drop(cap);
}

/// Vitesse d'encodage. `cargo test --release speed -- --ignored --nocapture`
#[test]
#[ignore]
fn encoding_speed() {
    for (w, h) in [(1280, 720), (1920, 1080), (2560, 1440)] {
        let mut raw = video::tests::picture(2560, 1440);
        let mut enc = video::encoder(6_000_000, 60).unwrap();
        let (mut convert, mut encode) = (Duration::ZERO, Duration::ZERO);
        for n in 0..60 {
            // Une bande qui défile, pour que l'encodeur ait du travail.
            let row = 2560 * 4 * (n * 16);
            raw.data[row..row + 2560 * 4 * 16].iter_mut().enumerate().for_each(|(i, b)| *b = (i * 31 % 251) as u8);
            let t = std::time::Instant::now();
            let yuv = video::to_i420(&raw, w, h);
            convert += t.elapsed();
            let t = std::time::Instant::now();
            let _ = enc.encode(&yuv).unwrap().to_vec();
            encode += t.elapsed();
        }
        println!("{h}p : conversion {:?}, encodage {:?} par image", convert / 60, encode / 60);
    }
}
