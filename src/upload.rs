//! Envoi de fichiers : Discord donne une adresse par fichier, on y dépose le
//! contenu, puis le message y fait référence.
use crate::{model::*, net::Rest};
use futures_util::stream;
use serde_json::{json, Value};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::io::AsyncReadExt;

/// Nombre de fichiers accepté par message.
pub const MAX_FILES: usize = 10;
const CHUNK: usize = 64 * 1024;

#[derive(Clone)]
pub enum Data {
    File(PathBuf),
    Memory(Arc<[u8]>),
}
#[derive(Clone)]
pub struct Upload {
    pub name: String,
    pub size: u64,
    pub data: Data,
}
impl Upload {
    pub fn from_path(path: PathBuf) -> Result<Self, String> {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let meta = std::fs::metadata(&path).map_err(|e| format!("{name} : {e}"))?;
        if !meta.is_file() {
            return Err(format!("{name} est un dossier : compresse-le d'abord en .zip."));
        }
        if meta.len() == 0 {
            return Err(format!("{name} est vide."));
        }
        Ok(Self { name, size: meta.len(), data: Data::File(path) })
    }

    /// Contenu du presse-papiers : fichiers copiés ou image. Vide s'il contient du texte.
    pub fn from_clipboard() -> Vec<Result<Self, String>> {
        let Ok(mut clip) = arboard::Clipboard::new() else { return vec![] };
        if clip.get_text().is_ok_and(|t| !t.is_empty()) {
            return vec![];
        }
        if let Ok(files) = clip.get().file_list() {
            return files.into_iter().map(Self::from_path).collect();
        }
        let Ok(img) = clip.get_image() else { return vec![] };
        vec![Self::from_pixels(img.width as u32, img.height as u32, &img.bytes)]
    }
    fn from_pixels(w: u32, h: u32, rgba: &[u8]) -> Result<Self, String> {
        let mut png = std::io::Cursor::new(vec![]);
        image::write_buffer_with_format(&mut png, rgba, w, h, image::ColorType::Rgba8, image::ImageFormat::Png)
            .map_err(|e| format!("Image collée illisible : {e}"))?;
        let bytes: Arc<[u8]> = png.into_inner().into();
        let name = format!("image-{}.png", chrono::Local::now().format("%Y%m%d-%H%M%S%3f"));
        Ok(Self { name, size: bytes.len() as u64, data: Data::Memory(bytes) })
    }
    pub fn is_image(&self) -> bool {
        let ext = self.name.rsplit('.').next().unwrap_or_default().to_lowercase();
        matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp")
    }

    /// Lit le fichier par morceaux : même très gros, il n'est jamais entier en mémoire.
    async fn body(&self, sent: impl Fn(u64) + Send + Sync + 'static) -> Result<reqwest::Body, String> {
        let source: Box<dyn tokio::io::AsyncRead + Send + Unpin> = match &self.data {
            Data::File(p) => Box::new(tokio::fs::File::open(p).await.map_err(|e| format!("{} : {e}", self.name))?),
            Data::Memory(b) => Box::new(std::io::Cursor::new(b.clone())),
        };
        let state = (source.take(self.size), sent);
        Ok(reqwest::Body::wrap_stream(stream::unfold(state, |(mut src, sent)| async move {
            let mut buf = vec![0; CHUNK];
            match src.read(&mut buf).await {
                Ok(0) => None,
                Ok(n) => {
                    buf.truncate(n);
                    sent(n as u64);
                    Some((Ok(buf), (src, sent)))
                }
                Err(e) => Some((Err(e), (src, sent))),
            }
        })))
    }
}

/// « 3,4 Mo »
pub fn human(size: u64) -> String {
    match size {
        0..=1023 => format!("{size} o"),
        1024..=1_048_575 => format!("{} Ko", size / 1024),
        _ => format!("{:.1} Mo", size as f64 / 1_048_576.0).replace('.', ","),
    }
}

/// Dépose les fichiers et renvoie la liste `attachments` du message.
/// `sent` reçoit le nombre d'octets de chaque morceau envoyé.
pub async fn upload(
    rest: &Rest,
    channel: Id,
    files: &[Upload],
    sent: impl Fn(u64) + Clone + Send + Sync + 'static,
) -> Result<Value, String> {
    let wanted: Vec<Value> = files.iter().enumerate()
        // Discord ne rend un `id` que si on le lui donne, et le message l'exige.
        .map(|(i, f)| json!({"id": i.to_string(), "filename": f.name, "file_size": f.size})).collect();
    let answer = rest
        .call("POST", &format!("/channels/{channel}/attachments"), Some(json!({ "files": wanted })))
        .await
        .map_err(|e| {
            let big = e.contains("413") || e.contains("too large");
            if big { "fichier trop lourd pour ton compte (10 Mo sans Nitro).".into() } else { e }
        })?;
    let slots = list(&answer["attachments"]);
    if slots.len() != files.len() {
        return Err("Discord n'a pas donné d'adresse pour chaque fichier.".into());
    }
    let mut out = vec![];
    for (i, (f, slot)) in files.iter().zip(slots).enumerate() {
        // Adresse déjà signée : le token de session ne doit surtout pas y être joint.
        let req = rest.http.put(text(&slot["upload_url"])).header("Content-Length", f.size);
        let req = req.timeout(Duration::from_secs(3 * 3600)).body(f.body(sent.clone()).await?);
        let res = req.send().await.map_err(|e| format!("{} : {}", f.name, e.without_url()))?;
        if !res.status().is_success() {
            return Err(format!("{} refusé par le stockage ({})", f.name, res.status().as_u16()));
        }
        out.push(json!({"id": i.to_string(), "filename": f.name, "uploaded_filename": slot["upload_filename"]}));
    }
    Ok(out.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
    use tokio::{io::AsyncWriteExt, net::TcpListener};

    /// Faux Discord : renvoie chaque requête reçue (en-têtes, corps) au test.
    async fn server(refuse: bool) -> (String, tokio::sync::mpsc::UnboundedReceiver<(String, Vec<u8>)>) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let root = base.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let mut raw = vec![];
                let split = loop {
                    raw.push(s.read_u8().await.unwrap());
                    if raw.ends_with(b"\r\n\r\n") {
                        break String::from_utf8(raw).unwrap();
                    }
                };
                let head = split.to_lowercase();
                let len = head.lines().find_map(|l| l.strip_prefix("content-length: ")).unwrap().parse().unwrap();
                let mut body = vec![0; len];
                s.read_exact(&mut body).await.unwrap();
                let (code, answer) = match (refuse, head.starts_with("post")) {
                    (true, _) => (413, json!({"message": "Request entity too large", "code": 40005})),
                    (_, true) => {
                        // Comme le vrai : pas d'`id` si la demande n'en avait pas.
                        let ask: Value = serde_json::from_slice(&body).unwrap();
                        let slot = |i: usize| json!({"id": ask["files"][i]["id"], "upload_url": format!("{root}/depot/{i}"), "upload_filename": format!("u/{i}")});
                        (200, json!({"attachments": [slot(0), slot(1)]}))
                    }
                    _ => (200, Value::Null),
                };
                let answer = answer.to_string();
                let r = format!("HTTP/1.1 {code} X\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{answer}", answer.len());
                s.write_all(r.as_bytes()).await.unwrap();
                let _ = tx.send((head, body));
            }
        });
        (base, rx)
    }
    fn files() -> Vec<Upload> {
        // Plus d'un morceau, pour vérifier la lecture au fil de l'eau.
        let big: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let path = std::env::temp_dir().join(format!("faultcord-test-{}.txt", std::process::id()));
        std::fs::write(&path, b"bonjour").unwrap();
        vec![
            Upload { name: "gros.bin".into(), size: big.len() as u64, data: Data::Memory(big.into()) },
            Upload::from_path(path).unwrap(),
        ]
    }

    #[tokio::test]
    async fn uploads_bytes_without_leaking_the_token() {
        let (api, mut seen) = server(false).await;
        let rest = Rest { http: reqwest::Client::new(), token: "secret-token".into(), api };
        let (files, total) = (files(), Arc::new(AtomicU64::new(0)));
        let t = total.clone();
        let list = upload(&rest, 5, &files, move |n| _ = t.fetch_add(n, SeqCst)).await.unwrap();
        if let Data::File(p) = &files[1].data {
            std::fs::remove_file(p).unwrap();
        }
        let (ask, body) = seen.recv().await.unwrap();
        assert!(ask.starts_with("post /channels/5/attachments ") && ask.contains("secret-token"));
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["files"][0], json!({"id": "0", "filename": "gros.bin", "file_size": 200_000}));
        let (put, body) = seen.recv().await.unwrap();
        assert!(put.starts_with("put /depot/0 ") && !put.contains("secret-token"));
        assert!(body.len() == 200_000 && body.iter().enumerate().all(|(i, b)| *b as usize == i % 251));
        assert_eq!(seen.recv().await.unwrap().1, b"bonjour");
        assert_eq!(total.load(SeqCst), 200_007);
        assert_eq!(list[1], json!({"id": "1", "filename": files[1].name, "uploaded_filename": "u/1"}));
    }

    #[tokio::test]
    async fn too_large_is_explained() {
        let (api, _seen) = server(true).await;
        let rest = Rest { http: reqwest::Client::new(), token: String::new(), api };
        let file = Upload { name: "a".into(), size: 1, data: Data::Memory(vec![1].into()) };
        let e = upload(&rest, 5, &[file], |_| ()).await.unwrap_err();
        assert!(e.contains("trop lourd"), "{e}");
    }

    #[test]
    fn pasted_images_and_folders() {
        let img = Upload::from_pixels(2, 1, &[255, 0, 0, 255, 0, 255, 0, 255]).unwrap();
        let Data::Memory(png) = &img.data else { panic!() };
        assert_eq!(image::load_from_memory(png).unwrap().to_rgba8().get_pixel(1, 0).0, [0, 255, 0, 255]);
        assert!(img.is_image());
        assert!(Upload::from_path(std::env::temp_dir()).is_err());
        assert_eq!((human(900), human(3_565_158)), ("900 o".into(), "3,4 Mo".into()));
    }
}
