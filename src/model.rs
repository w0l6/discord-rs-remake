//! Types Discord, lus de façon tolérante depuis le JSON de l'API.
use serde_json::Value;
use std::collections::HashMap;

pub type Id = u64;

pub const VIEW_CHANNEL: u64 = 1 << 10;
pub const ADMINISTRATOR: u64 = 1 << 3;
pub const ADD_REACTIONS: u64 = 1 << 6;
pub const ATTACH_FILES: u64 = 1 << 15;
pub const KICK_MEMBERS: u64 = 1 << 1;
pub const BAN_MEMBERS: u64 = 1 << 2;
pub const MUTE_MEMBERS: u64 = 1 << 22;
pub const DEAFEN_MEMBERS: u64 = 1 << 23;
pub const MOVE_MEMBERS: u64 = 1 << 24;
pub const MODERATE_MEMBERS: u64 = 1 << 40;

pub fn id(v: &Value) -> Id {
    v.as_str().and_then(|s| s.parse().ok()).or_else(|| v.as_u64()).unwrap_or(0)
}
pub fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}
pub fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}
/// Texte utilisable dans une adresse ou un en-tête HTTP.
pub fn escape(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'-' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}
/// Date (ms Unix) contenue dans un identifiant Discord.
pub fn snowflake_ms(id: Id) -> i64 {
    (id >> 22) as i64 + 1_420_070_400_000
}

#[derive(Clone, Default, Debug)]
pub struct User {
    pub id: Id,
    pub username: String,
    pub global_name: Option<String>,
    pub avatar: Option<String>,
    pub flags: u64,
    pub bot: bool,
    /// Formule Nitro : 2 pour la complète.
    pub premium: u64,
    /// Étiquette de serveur : (serveur, image, texte).
    pub tag: Option<(Id, String, String)>,
}
impl User {
    pub fn parse(v: &Value) -> Self {
        Self {
            id: id(&v["id"]),
            username: text(&v["username"]),
            global_name: v["global_name"].as_str().map(Into::into),
            avatar: v["avatar"].as_str().map(Into::into),
            flags: v["public_flags"].as_u64().or(v["flags"].as_u64()).unwrap_or(0),
            bot: v["bot"].as_bool().unwrap_or(false),
            premium: v["premium_type"].as_u64().unwrap_or(0),
            tag: Some(&v["primary_guild"])
                .filter(|t| t["identity_enabled"].as_bool() == Some(true) && t["tag"].is_string())
                .map(|t| (id(&t["identity_guild_id"]), text(&t["badge"]), text(&t["tag"]))),
        }
    }
    pub fn display(&self) -> &str {
        self.global_name.as_deref().unwrap_or(&self.username)
    }
    pub fn avatar_url(&self) -> String {
        match &self.avatar {
            // Aperçu d'une image pas encore envoyée.
            Some(a) if a.contains("://") => a.clone(),
            Some(a) => format!("https://cdn.discordapp.com/avatars/{}/{a}.png?size=160", self.id),
            None => format!("https://cdn.discordapp.com/embed/avatars/{}.png", (self.id >> 22) % 6),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Attachment {
    pub name: String,
    pub url: String,
    pub preview: String,
    pub size: Option<(f32, f32)>,
}

/// Emoji Unicode (`id` nul) ou emoji de serveur.
#[derive(Clone, Default, Debug)]
pub struct Emoji {
    pub id: Id,
    pub name: String,
}
impl PartialEq for Emoji {
    /// Un emoji de serveur peut être renommé : seul son identifiant compte.
    fn eq(&self, o: &Self) -> bool {
        self.id == o.id && (self.id != 0 || self.name == o.name)
    }
}
impl Emoji {
    pub fn parse(v: &Value) -> Self {
        Self { id: id(&v["id"]), name: text(&v["name"]) }
    }
    pub fn unicode(s: &str) -> Self {
        Self { id: 0, name: s.into() }
    }
    pub fn url(&self) -> String {
        if self.id != 0 {
            return format!("https://cdn.discordapp.com/emojis/{}.png?size=48", self.id);
        }
        // Twemoji ne garde le sélecteur FE0F que dans les séquences composées.
        let joined = self.name.contains('\u{200D}');
        let codes: Vec<String> =
            self.name.chars().filter(|c| joined || *c != '\u{FE0F}').map(|c| format!("{:x}", c as u32)).collect();
        format!("https://cdn.jsdelivr.net/gh/jdecked/twemoji@15.1.0/assets/72x72/{}.png", codes.join("-"))
    }
    /// Forme attendue dans l'adresse de l'API.
    pub fn path(&self) -> String {
        let raw = if self.id == 0 { self.name.clone() } else { format!("{}:{}", self.name, self.id) };
        escape(&raw)
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Reaction {
    pub emoji: Emoji,
    pub count: u64,
    pub me: bool,
}

#[derive(Clone, Default, Debug)]
pub struct Message {
    pub id: Id,
    pub channel: Id,
    pub kind: u64,
    pub author: User,
    pub nick: Option<String>,
    pub content: String,
    pub edited: bool,
    pub attachments: Vec<Attachment>,
    pub embeds: Vec<(String, String)>,
    pub reply: Option<(String, String)>,
    pub mentions: HashMap<Id, String>,
    pub reactions: Vec<Reaction>,
    /// Renseignés par MessageLogger.
    pub deleted: bool,
    pub history: Vec<String>,
}
impl Message {
    pub fn parse(v: &Value) -> Self {
        let r = &v["referenced_message"];
        Self {
            id: id(&v["id"]),
            channel: id(&v["channel_id"]),
            kind: v["type"].as_u64().unwrap_or(0),
            author: User::parse(&v["author"]),
            nick: v["member"]["nick"].as_str().map(Into::into),
            content: text(&v["content"]),
            edited: v["edited_timestamp"].is_string(),
            attachments: list(&v["attachments"])
                .iter()
                .map(|a| Attachment {
                    name: text(&a["filename"]),
                    url: text(&a["url"]),
                    preview: text(&a["proxy_url"]),
                    size: a["content_type"]
                        .as_str()
                        .is_some_and(|c| c.starts_with("image/"))
                        .then(|| Some((a["width"].as_f64()? as f32, a["height"].as_f64()? as f32)))
                        .flatten(),
                })
                .collect(),
            embeds: list(&v["embeds"])
                .iter()
                .map(|e| (text(&e["title"]), text(&e["description"])))
                .filter(|(t, d)| !t.is_empty() || !d.is_empty())
                .collect(),
            reply: r
                .is_object()
                .then(|| (User::parse(&r["author"]).display().to_owned(), text(&r["content"]))),
            mentions: list(&v["mentions"])
                .iter()
                .map(User::parse)
                .map(|u| (u.id, u.display().to_owned()))
                .collect(),
            reactions: list(&v["reactions"])
                .iter()
                .map(|r| Reaction {
                    emoji: Emoji::parse(&r["emoji"]),
                    count: r["count"].as_u64().unwrap_or(1),
                    me: r["me"].as_bool() == Some(true) || r["me_burst"].as_bool() == Some(true),
                })
                .collect(),
            deleted: false,
            history: vec![],
        }
    }
    pub fn author_name(&self) -> &str {
        self.nick.as_deref().unwrap_or(self.author.display())
    }
}

#[derive(Clone, Debug)]
pub struct Overwrite {
    pub id: Id,
    pub allow: u64,
    pub deny: u64,
}

#[derive(Clone, Default, Debug)]
pub struct Channel {
    pub id: Id,
    pub guild: Id,
    pub kind: u64,
    pub name: String,
    pub topic: String,
    pub parent: Id,
    pub position: i64,
    pub last_message: Id,
    pub overwrites: Vec<Overwrite>,
    pub recipients: Vec<User>,
}
impl Channel {
    pub fn parse(v: &Value, guild: Id, users: &HashMap<Id, User>) -> Self {
        let mut recipients: Vec<User> = list(&v["recipients"]).iter().map(User::parse).collect();
        if recipients.is_empty() {
            recipients =
                list(&v["recipient_ids"]).iter().filter_map(|i| users.get(&id(i)).cloned()).collect();
        }
        let mut name = text(&v["name"]);
        if name.is_empty() {
            name = recipients.iter().map(User::display).collect::<Vec<_>>().join(", ");
        }
        Self {
            id: id(&v["id"]),
            guild,
            kind: v["type"].as_u64().unwrap_or(0),
            name,
            topic: text(&v["topic"]),
            parent: id(&v["parent_id"]),
            position: v["position"].as_i64().unwrap_or(0),
            last_message: id(&v["last_message_id"]),
            overwrites: list(&v["permission_overwrites"])
                .iter()
                .map(|o| Overwrite { id: id(&o["id"]), allow: id(&o["allow"]), deny: id(&o["deny"]) })
                .collect(),
            recipients,
        }
    }
    pub fn is_voice(&self) -> bool {
        matches!(self.kind, 2 | 13)
    }
    pub fn is_category(&self) -> bool {
        self.kind == 4
    }
    /// Salon dont FaultCord sait afficher les messages.
    pub fn is_text(&self) -> bool {
        matches!(self.kind, 0 | 1 | 3 | 5)
    }
}

#[derive(Clone, Debug)]
pub struct Role {
    pub name: String,
    /// 0 : pas de couleur.
    pub color: u32,
    pub position: i64,
    pub permissions: u64,
}

#[derive(Clone, Default, Debug)]
pub struct Guild {
    pub id: Id,
    pub name: String,
    pub icon: Option<String>,
    pub owner: Id,
    /// Niveau de boost.
    pub tier: u64,
    pub roles: HashMap<Id, Role>,
    /// Emojis fixes utilisables ; les animés demandent Nitro.
    pub emojis: Vec<Emoji>,
    /// `None` tant que Discord ne nous a pas donné nos rôles.
    pub my_roles: Option<Vec<Id>>,
}
impl Guild {
    pub fn icon_url(&self) -> Option<String> {
        self.icon.as_ref().map(|i| format!("https://cdn.discordapp.com/icons/{}/{i}.png?size=96", self.id))
    }
}

/// Présence d'une personne : `online`, `idle`, `dnd` ou `offline`.
#[derive(Clone, Default, Debug)]
pub struct Presence {
    pub status: String,
    pub custom: String,
}
impl Presence {
    pub fn parse(v: &Value) -> Self {
        let custom = list(&v["activities"]).iter().find(|a| a["type"].as_u64() == Some(4));
        let custom = custom.map(|a| {
            let emoji = if a["emoji"]["id"].is_string() { "" } else { a["emoji"]["name"].as_str().unwrap_or("") };
            format!("{emoji} {}", a["state"].as_str().unwrap_or("")).trim().to_owned()
        });
        Self { status: text(&v["status"]), custom: custom.unwrap_or_default() }
    }
}

/// Lien avec une personne.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Bond {
    Friend,
    Blocked,
    /// Demande reçue.
    Incoming,
    /// Demande envoyée.
    Outgoing,
}
impl Bond {
    pub fn parse(v: &Value) -> Option<Self> {
        Some(match v["type"].as_u64()? {
            1 => Self::Friend,
            2 => Self::Blocked,
            3 => Self::Incoming,
            4 => Self::Outgoing,
            _ => return None,
        })
    }
}

/// Pseudo et rôles d'une personne dans un serveur.
#[derive(Clone, Default, Debug)]
pub struct Member {
    pub nick: Option<String>,
    pub roles: Vec<Id>,
    /// Fin de l'exclusion temporaire, en ms Unix ; 0 sans exclusion.
    pub timeout: i64,
}
impl Member {
    pub fn parse(v: &Value) -> Self {
        let until = v["communication_disabled_until"].as_str().and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok());
        let timeout = until.map_or(0, |t| t.timestamp_millis());
        Self { nick: v["nick"].as_str().map(Into::into), roles: list(&v["roles"]).iter().map(id).collect(), timeout }
    }
}

/// Profil complet, chargé à la demande.
#[derive(Clone, Default, Debug)]
pub struct Profile {
    pub user: User,
    pub bio: String,
    pub pronouns: String,
    pub banner: Option<String>,
    pub color: Option<u32>,
    /// Couleur du thème de profil, offert par Nitro.
    pub theme: Option<u32>,
    pub themes: Option<[u32; 2]>,
    pub accent: Option<u32>,
    /// (description, image)
    pub badges: Vec<(String, String)>,
    pub mutual_guilds: Vec<Id>,
    pub mutual_friends: u64,
    /// (service, nom)
    pub accounts: Vec<(String, String)>,
}
impl Profile {
    pub fn parse(v: &Value) -> Self {
        let (user, meta) = (User::parse(&v["user"]), &v["user_profile"]);
        // Le profil propre au serveur l'emporte quand il est rempli.
        let pick = |k: &str| {
            let own = v["guild_member_profile"][k].as_str().filter(|s| !s.is_empty());
            own.or(meta[k].as_str()).or(v["user"][k].as_str()).filter(|s| !s.is_empty()).map(str::to_owned)
        };
        let guild_banner = v["guild_member_profile"]["banner"].is_string();
        let hash = if guild_banner { None } else { pick("banner") };
        Self {
            banner: hash.map(|h| format!("https://cdn.discordapp.com/banners/{}/{h}.png?size=600", user.id)),
            bio: pick("bio").unwrap_or_default(),
            pronouns: pick("pronouns").unwrap_or_default(),
            color: meta["theme_colors"][0]
                .as_u64()
                .or(meta["accent_color"].as_u64())
                .or(v["user"]["accent_color"].as_u64())
                .map(|c| c as u32),
            themes: meta["theme_colors"][0]
                .as_u64()
                .zip(meta["theme_colors"][1].as_u64())
                .map(|(a, b)| [a as u32, b as u32]),
            accent: meta["accent_color"].as_u64().or(v["user"]["accent_color"].as_u64()).map(|c| c as u32),
            theme: meta["theme_colors"][0].as_u64().map(|c| c as u32),
            badges: list(&v["badges"])
                .iter()
                .map(|b| {
                    let icon = text(&b["icon"]);
                    (text(&b["description"]), format!("https://cdn.discordapp.com/badge-icons/{icon}.png"))
                })
                .collect(),
            mutual_guilds: list(&v["mutual_guilds"]).iter().map(|g| id(&g["id"])).collect(),
            mutual_friends: v["mutual_friends_count"].as_u64().unwrap_or(0),
            accounts: list(&v["connected_accounts"]).iter().map(|c| (text(&c["type"]), text(&c["name"]))).collect(),
            user,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emoji_addresses() {
        let heart = Emoji::unicode("❤️");
        assert!(heart.url().ends_with("/2764.png"));
        assert_eq!(heart.path(), "%E2%9D%A4%EF%B8%8F");
        assert_eq!(Emoji { id: 12, name: "chat_1".into() }.path(), "chat_1%3A12");
    }
}
