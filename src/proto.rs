//! Réglages du compte (`user_settings_proto`) : ordre des serveurs, statut, thème.
//! Lecture minimale du format protobuf, limitée aux champs utiles.
use base64::{engine::general_purpose::STANDARD, Engine};

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Folder {
    pub guilds: Vec<u64>,
    /// Absent pour un serveur seul.
    pub id: Option<u64>,
    pub name: String,
    pub color: Option<u32>,
}
#[derive(Clone, Default, Debug)]
pub struct Settings {
    pub folders: Vec<Folder>,
    pub status: String,
    pub custom: String,
    /// Texte seul du statut personnalisé, puis son emoji : (nom, identifiant).
    pub custom_text: String,
    pub emoji: (String, u64),
    /// Bloc « statut » tel que reçu : Discord exige de le renvoyer en entier.
    status_raw: Vec<u8>,
    /// Vrai une fois les réglages reçus : sans eux, on n'écrit rien.
    pub loaded: bool,
    /// 1 cendre, 2 clair, 3 sombre, 4 onyx.
    pub theme: u64,
}

enum Val<'a> {
    Int(u64),
    Bytes(&'a [u8]),
}
fn varint(b: &mut &[u8]) -> Option<u64> {
    let mut v = 0u64;
    for i in 0..10 {
        let (first, rest) = b.split_first()?;
        *b = rest;
        v |= ((first & 0x7F) as u64) << (i * 7);
        if first & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}
fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let out = b.get(..n)?;
    *b = &b[n..];
    Some(out)
}
/// S'arrête au premier champ illisible.
fn fields(mut b: &[u8]) -> Vec<(u64, Val<'_>)> {
    let mut out = vec![];
    while !b.is_empty() {
        let mut next = || {
            let tag = varint(&mut b)?;
            let v = match tag & 7 {
                0 => Val::Int(varint(&mut b)?),
                1 => Val::Int(u64::from_le_bytes(take(&mut b, 8)?.try_into().ok()?)),
                2 => {
                    let n = varint(&mut b)? as usize;
                    Val::Bytes(take(&mut b, n)?)
                }
                5 => Val::Int(u32::from_le_bytes(take(&mut b, 4)?.try_into().ok()?) as u64),
                _ => return None,
            };
            Some((tag >> 3, v))
        };
        match next() {
            Some(f) => out.push(f),
            None => break,
        }
    }
    out
}
/// Contenu d'un `StringValue`, `Int64Value`…
fn wrapped(b: &[u8]) -> Option<Val<'_>> {
    fields(b).into_iter().find(|f| f.0 == 1).map(|f| f.1)
}
fn string(v: Val) -> String {
    match v {
        Val::Bytes(b) => String::from_utf8_lossy(b).into(),
        Val::Int(_) => String::new(),
    }
}

impl Settings {
    /// Applique un réglage complet ou partiel : seuls les champs présents changent.
    pub fn merge(&mut self, base64: &str) {
        let Ok(raw) = STANDARD.decode(base64) else { return };
        self.loaded |= !raw.is_empty();
        for (n, v) in fields(&raw) {
            let Val::Bytes(b) = v else { continue };
            match n {
                11 => {
                    self.status_raw = b.to_vec();
                    self.custom.clear();
                    self.custom_text.clear();
                    self.emoji = Default::default();
                    for (n, v) in fields(b) {
                        match (n, v) {
                            (1, Val::Bytes(b)) => self.status = wrapped(b).map(string).unwrap_or_default(),
                            (2, Val::Bytes(b)) => {
                                let (mut text, mut emoji, mut emoji_id, mut end) = (String::new(), String::new(), 0, 0);
                                for (n, v) in fields(b) {
                                    match n {
                                        1 => text = string(v),
                                        3 => emoji = string(v),
                                        _ => match (n, v) {
                                            (2, Val::Int(i)) => emoji_id = i,
                                            (4, Val::Int(t)) => end = t,
                                            _ => {}
                                        },
                                    }
                                }
                                if end != 0 && end < chrono::Utc::now().timestamp_millis() as u64 {
                                    continue;
                                }
                                self.custom_text = text.clone();
                                self.emoji = (emoji.clone(), emoji_id);
                                // Un emoji personnalisé n'a qu'un nom : inutile de l'écrire.
                                let emoji = if emoji.is_ascii() { String::new() } else { emoji };
                                self.custom = format!("{emoji} {text}").trim().to_owned();
                            }
                            _ => {}
                        }
                    }
                }
                13 => {
                    if let Some((_, Val::Int(t))) = fields(b).into_iter().find(|f| f.0 == 1) {
                        self.theme = t;
                    }
                }
                14 => self.folders = fields(b).into_iter().filter_map(folder).collect(),
                _ => {}
            }
        }
    }
}

/// Champs bruts, étiquette comprise. `None` si une partie est illisible.
fn raw_fields(mut b: &[u8]) -> Option<Vec<(u64, &[u8])>> {
    let mut out = vec![];
    while !b.is_empty() {
        let start = b;
        let tag = varint(&mut b)?;
        match tag & 7 {
            0 => _ = varint(&mut b)?,
            1 => _ = take(&mut b, 8)?,
            2 => {
                let n = varint(&mut b)? as usize;
                take(&mut b, n)?;
            }
            5 => _ = take(&mut b, 4)?,
            _ => return None,
        }
        out.push((tag >> 3, &start[..start.len() - b.len()]));
    }
    Some(out)
}
fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    while v > 0x7F {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}
fn put(out: &mut Vec<u8>, n: u64, body: &[u8]) {
    put_varint(out, n << 3 | 2);
    put_varint(out, body.len() as u64);
    out.extend(body);
}

impl Settings {
    /// Réglage à envoyer pour changer de statut, le reste du bloc étant gardé tel quel.
    /// `None` si les réglages actuels sont inconnus ou illisibles : mieux vaut ne rien écraser.
    pub fn with_status(&self, status: &str, text: &str) -> Option<String> {
        let old = raw_fields(&self.status_raw).filter(|_| self.loaded)?;
        let (new_status, new_text) = (status != self.status, text != self.custom_text);
        let mut block = vec![];
        for (n, raw) in &old {
            let replaced = match n {
                1 | 4 | 5 => new_status,
                2 => new_text,
                _ => false,
            };
            if !replaced {
                block.extend(*raw);
            }
        }
        if new_status {
            let mut value = vec![];
            put(&mut value, 1, status.as_bytes());
            put(&mut block, 1, &value);
        }
        if new_text && !text.is_empty() {
            let mut custom = vec![];
            put(&mut custom, 1, text.as_bytes());
            if self.emoji.1 != 0 {
                put_varint(&mut custom, 2 << 3 | 1);
                custom.extend(self.emoji.1.to_le_bytes());
            }
            if !self.emoji.0.is_empty() {
                put(&mut custom, 3, self.emoji.0.as_bytes());
            }
            put(&mut block, 2, &custom);
        }
        let mut out = vec![];
        put(&mut out, 11, &block);
        Some(STANDARD.encode(out))
    }
    /// Présence à annoncer à la gateway.
    pub fn presence(&self) -> serde_json::Value {
        let status = if matches!(self.status.as_str(), "" | "unknown") { "online" } else { &self.status };
        let mut activities = vec![];
        if !self.custom.is_empty() || self.emoji.1 != 0 {
            let id = (self.emoji.1 != 0).then(|| self.emoji.1.to_string());
            let emoji = (!self.emoji.0.is_empty()).then(|| serde_json::json!({"id": id, "name": self.emoji.0}));
            activities.push(serde_json::json!({"name": "Custom Status", "type": 4, "state": self.custom_text, "emoji": emoji}));
        }
        serde_json::json!({"op": 3, "d": {"status": status, "since": 0, "activities": activities, "afk": false}})
    }
}
fn folder((n, v): (u64, Val)) -> Option<Folder> {
    let Val::Bytes(b) = v else { return None };
    if n != 1 {
        return None;
    }
    let mut f = Folder::default();
    for (n, v) in fields(b) {
        match (n, v) {
            (1, Val::Bytes(b)) => {
                f.guilds.extend(b.chunks_exact(8).map(|c| u64::from_le_bytes(c.try_into().expect("8 octets"))))
            }
            (1, Val::Int(g)) => f.guilds.push(g),
            // Une valeur nulle est omise par protobuf : la présence du champ suffit.
            (2, Val::Bytes(b)) => {
                f.id = Some(match wrapped(b) {
                    Some(Val::Int(i)) => i,
                    _ => 0,
                })
            }
            (3, Val::Bytes(b)) => f.name = wrapped(b).map(string).unwrap_or_default(),
            (4, Val::Bytes(b)) => {
                if let Some(Val::Int(c)) = wrapped(b) {
                    f.color = Some(c as u32);
                }
            }
            _ => {}
        }
    }
    Some(f)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn field(n: u8, body: &[u8]) -> Vec<u8> {
        [&[n << 3 | 2, body.len() as u8], body].concat()
    }
    /// Dossier « Jeux » contenant `a` et `b`, puis `c` seul, thème clair.
    pub fn sample(a: u64, b: u64, c: u64) -> String {
        let ids = |v: &[u64]| field(1, &v.iter().flat_map(|i| i.to_le_bytes()).collect::<Vec<_>>());
        let group = [ids(&[a, b]), field(2, &[8, 77]), field(3, &field(1, b"Jeux")), field(4, &[8, 0xFF, 1])].concat();
        let folders = [field(1, &group), field(1, &ids(&[c]))].concat();
        let custom = [field(1, "Je lis".as_bytes()), field(3, "📖".as_bytes())].concat();
        let status = [field(1, &field(1, b"invisible")), field(2, &custom)].concat();
        STANDARD.encode([field(11, &status), field(13, &[8, 2]), field(14, &folders)].concat())
    }

    #[test]
    fn status_change_keeps_the_rest() {
        let mut s = Settings::default();
        assert!(s.with_status("dnd", "").is_none(), "rien ne doit partir sans réglages connus");
        // Champ 3 (jeu affiché) et champ 40 inconnu, avec un texte de plus de 127 octets.
        let (status, long) = (field(1, &field(1, b"idle")), "é".repeat(90));
        let custom = field(2, &[field(1, b"Avant"), field(3, "📖".as_bytes())].concat());
        let block = [status, custom, field(3, &[8, 0]), vec![0xC0, 2, 7]].concat();
        s.merge(&STANDARD.encode(field(11, &block)));
        let sent = s.with_status("dnd", &long).unwrap();
        s.merge(&sent);
        assert_eq!((s.status.as_str(), s.custom_text.as_str(), s.emoji.0.as_str()), ("dnd", long.as_str(), "📖"));
        let kept: Vec<u64> = raw_fields(&s.status_raw).unwrap().iter().map(|f| f.0).collect();
        assert_eq!(kept, [3, 40, 1, 2]);
        assert_eq!(s.presence()["d"]["activities"][0]["emoji"]["name"], "📖");
        let same = s.with_status("dnd", "").unwrap();
        s.merge(&same);
        assert!(s.custom.is_empty() && s.status == "dnd" && s.status_raw.windows(3).any(|w| w == [0xC0, 2, 7]));
    }

    #[test]
    fn reads_folders_status_and_theme() {
        let mut s = Settings::default();
        s.merge(&sample(5, 6, 7));
        assert_eq!(s.folders[0], Folder { guilds: vec![5, 6], id: Some(77), name: "Jeux".into(), color: Some(255) });
        assert_eq!((s.folders[1].guilds.clone(), s.folders[1].id), (vec![7], None));
        assert_eq!((s.status.as_str(), s.custom.as_str(), s.theme), ("invisible", "📖 Je lis", 2));
        s.merge(&STANDARD.encode(field(13, &[8, 3])));
        assert_eq!((s.theme, s.folders.len()), (3, 2), "une mise à jour partielle a tout effacé");
        s.merge("AAAA/w==");
        s.merge("pas du base64 !");
    }
}
