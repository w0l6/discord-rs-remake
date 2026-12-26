//! Types Discord, lus de façon tolérante depuis le JSON de l'API.
use serde_json::Value;
use std::collections::HashMap;

pub type Id = u64;

pub const VIEW_CHANNEL: u64 = 1 << 10;
pub const ADMINISTRATOR: u64 = 1 << 3;

pub fn id(v: &Value) -> Id {
    v.as_str().and_then(|s| s.parse().ok()).or_else(|| v.as_u64()).unwrap_or(0)
}
pub fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}
pub fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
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
        }
    }
    pub fn display(&self) -> &str {
        self.global_name.as_deref().unwrap_or(&self.username)
    }
    pub fn avatar_url(&self) -> String {
        match &self.avatar {
            Some(a) => format!("https://cdn.discordapp.com/avatars/{}/{a}.png?size=80", self.id),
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
    pub permissions: u64,
}

#[derive(Clone, Default, Debug)]
pub struct Guild {
    pub id: Id,
    pub name: String,
    pub icon: Option<String>,
    pub owner: Id,
    pub roles: HashMap<Id, Role>,
    /// `None` tant que Discord ne nous a pas donné nos rôles.
    pub my_roles: Option<Vec<Id>>,
}
impl Guild {
    pub fn icon_url(&self) -> Option<String> {
        self.icon.as_ref().map(|i| format!("https://cdn.discordapp.com/icons/{}/{i}.png?size=96", self.id))
    }
}
