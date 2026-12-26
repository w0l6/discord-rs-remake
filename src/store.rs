//! État local, mis à jour par les événements de la gateway.
use crate::{
    members::MemberList,
    model::*,
    plugins::Plugins,
    proto::{Folder, Settings},
};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Debug, Default)]
pub struct VoiceState {
    pub guild: Id,
    pub channel: Id,
    pub mute: bool,
    pub deaf: bool,
    /// Imposés par la modération du serveur.
    pub server_mute: bool,
    pub server_deaf: bool,
    pub video: bool,
    pub stream: bool,
}

#[derive(Default)]
pub struct Store {
    pub me: User,
    pub users: HashMap<Id, User>,
    pub guilds: HashMap<Id, Guild>,
    /// Dans l'ordre d'arrivée ; voir `rail` pour l'ordre affiché.
    pub guild_order: Vec<Id>,
    pub settings: Settings,
    pub presences: HashMap<Id, Presence>,
    pub members: HashMap<(Id, Id), Member>,
    /// Par serveur et identifiant de liste.
    pub lists: HashMap<(Id, String), MemberList>,
    pub profiles: HashMap<Id, Profile>,
    pub mentions: HashMap<Id, u64>,
    /// Amis, demandes et personnes bloquées, avec le surnom donné.
    pub bonds: HashMap<Id, (Bond, Option<String>)>,
    /// Personnes ignorées : leurs messages sont repliés, sans qu'elles le sachent.
    pub ignored: HashSet<Id>,
    /// Serveurs et salons en sourdine.
    pub muted: HashSet<Id>,
    pub channels: HashMap<Id, Channel>,
    pub messages: HashMap<Id, BTreeMap<Id, Message>>,
    pub loaded: HashSet<Id>,
    /// Présence vocale de chaque personne connue.
    pub voice: HashMap<Id, VoiceState>,
    /// Appels privés en cours, avec les personnes que ça sonne.
    pub calls: HashMap<Id, Vec<Id>>,
    pub unread: HashSet<Id>,
    /// Salon ouvert : ses messages ne comptent pas comme non lus.
    pub open: Id,
    pub ready: bool,
}

impl Store {
    pub fn handle(&mut self, event: &str, d: &Value, plugins: &Plugins) {
        match event {
            "READY" => self.on_ready(d),
            "GUILD_CREATE" => {
                self.add_guild(d, &Value::Null);
            }
            "GUILD_UPDATE" => {
                if let Some(g) = self.guilds.get_mut(&id(&d["id"])) {
                    g.name = text(&d["name"]);
                    g.icon = d["icon"].as_str().map(Into::into);
                    g.owner = id(&d["owner_id"]);
                }
            }
            "GUILD_DELETE" if d["unavailable"].as_bool() != Some(true) => {
                let g = id(&d["id"]);
                self.guilds.remove(&g);
                self.guild_order.retain(|x| *x != g);
                self.channels.retain(|_, c| c.guild != g);
            }
            "GUILD_ROLE_CREATE" | "GUILD_ROLE_UPDATE" => {
                if let Some(g) = self.guilds.get_mut(&id(&d["guild_id"])) {
                    let (k, r) = parse_role(&d["role"]);
                    g.roles.insert(k, r);
                }
            }
            "GUILD_ROLE_DELETE" => {
                if let Some(g) = self.guilds.get_mut(&id(&d["guild_id"])) {
                    g.roles.remove(&id(&d["role_id"]));
                }
            }
            "GUILD_MEMBER_UPDATE" if id(&d["user"]["id"]) != self.me.id => self.add_member(id(&d["guild_id"]), d),
            "GUILD_MEMBER_REMOVE" => {
                self.members.remove(&(id(&d["guild_id"]), id(&d["user"]["id"])));
            }
            "GUILD_MEMBER_UPDATE" => {
                if let Some(g) = self.guilds.get_mut(&id(&d["guild_id"])) {
                    g.my_roles = Some(list(&d["roles"]).iter().map(id).collect());
                }
            }
            "CHANNEL_CREATE" | "CHANNEL_UPDATE" => {
                let c = Channel::parse(d, id(&d["guild_id"]), &self.users);
                self.channels.insert(c.id, c);
            }
            "CHANNEL_DELETE" => {
                self.channels.remove(&id(&d["id"]));
            }
            "USER_SETTINGS_PROTO_UPDATE" if d["settings"]["type"].as_u64() == Some(1) => {
                self.settings.merge(&text(&d["settings"]["proto"]));
                self.own_presence();
            }
            "SESSIONS_REPLACE" => self.on_sessions(d),
            "PRESENCE_UPDATE" => {
                self.presences.insert(id(&d["user"]["id"]), Presence::parse(d));
            }
            "GUILD_MEMBERS_CHUNK" => {
                for m in list(&d["members"]) {
                    self.add_member(id(&d["guild_id"]), m);
                }
            }
            "GUILD_MEMBER_LIST_UPDATE" => {
                let guild = id(&d["guild_id"]);
                for op in list(&d["ops"]) {
                    for item in list(&op["items"]).iter().chain([&op["item"]]) {
                        let m = &item["member"];
                        if !m.is_object() {
                            continue;
                        }
                        self.add_member(guild, m);
                        let user = id(&m["user"]["id"]);
                        // Notre propre statut vient de nos réglages, plus précis.
                        if m["presence"].is_object() && user != self.me.id {
                            self.presences.insert(user, Presence::parse(&m["presence"]));
                        }
                    }
                }
                self.lists.entry((guild, text(&d["id"]))).or_default().apply(d);
            }
            "RELATIONSHIP_ADD" => self.add_bond(d),
            "RELATIONSHIP_UPDATE" => {
                self.set_ignored(id(&d["id"]), d);
                if let Some(b) = self.bonds.get_mut(&id(&d["id"])) {
                    b.1 = d["nickname"].as_str().map(Into::into);
                }
            }
            "RELATIONSHIP_REMOVE" => {
                self.bonds.remove(&id(&d["id"]));
                self.ignored.remove(&id(&d["id"]));
            }
            "USER_UPDATE" if id(&d["id"]) == self.me.id => {
                // L'événement ne redonne pas toujours la formule Nitro.
                let premium = self.me.premium;
                self.me = User::parse(d);
                if d["premium_type"].is_null() {
                    self.me.premium = premium;
                }
                if let Some(u) = self.users.get_mut(&self.me.id) {
                    *u = self.me.clone();
                }
            }
            "MESSAGE_ACK" => {
                let c = id(&d["channel_id"]);
                if self.channels.get(&c).is_none_or(|x| x.last_message <= id(&d["message_id"])) {
                    self.unread.remove(&c);
                    self.mentions.remove(&c);
                }
            }
            "VOICE_STATE_UPDATE" => self.on_voice(d, id(&d["guild_id"])),
            "CALL_CREATE" | "CALL_UPDATE" => {
                let c = id(&d["channel_id"]);
                self.calls.insert(c, list(&d["ringing"]).iter().map(id).collect());
                for v in list(&d["voice_states"]) {
                    self.on_voice(v, 0);
                }
            }
            "CALL_DELETE" => {
                self.calls.remove(&id(&d["channel_id"]));
            }
            "MESSAGE_CREATE" => {
                let m = Message::parse(d);
                if let Some(c) = self.channels.get_mut(&m.channel) {
                    c.last_message = m.id;
                }
                if m.channel != self.open && m.author.id != self.me.id && !self.is_masked(m.author.id) {
                    self.unread.insert(m.channel);
                    let private = self.channels.get(&m.channel).is_some_and(|c| c.guild == 0);
                    if private || m.mentions.contains_key(&self.me.id) {
                        *self.mentions.entry(m.channel).or_default() += 1;
                    }
                }
                if d["member"].is_object() {
                    self.members.insert((id(&d["guild_id"]), m.author.id), Member::parse(&d["member"]));
                }
                self.messages.entry(m.channel).or_default().insert(m.id, m);
            }
            "MESSAGE_REACTION_ADD"
            | "MESSAGE_REACTION_REMOVE"
            | "MESSAGE_REACTION_REMOVE_ALL"
            | "MESSAGE_REACTION_REMOVE_EMOJI" => self.on_reaction(event, d),
            "GUILD_EMOJIS_UPDATE" => {
                if let Some(g) = self.guilds.get_mut(&id(&d["guild_id"])) {
                    g.emojis = parse_emojis(&d["emojis"]);
                }
            }
            "MESSAGE_UPDATE" => self.on_edit(d, plugins),
            "MESSAGE_DELETE" => self.on_delete(id(&d["channel_id"]), id(&d["id"]), plugins),
            "MESSAGE_DELETE_BULK" => {
                for m in list(&d["ids"]) {
                    self.on_delete(id(&d["channel_id"]), id(m), plugins);
                }
            }
            _ => {}
        }
    }

    fn on_ready(&mut self, d: &Value) {
        self.me = User::parse(&d["user"]);
        self.users = list(&d["users"]).iter().map(User::parse).map(|u| (u.id, u)).collect();
        self.bonds.clear();
        self.ignored.clear();
        list(&d["relationships"]).iter().for_each(|r| self.add_bond(r));
        self.guilds.clear();
        self.guild_order.clear();
        self.channels.clear();
        self.voice.clear();
        self.calls.clear();
        // Des messages ont pu être manqués : on rechargera l'historique.
        self.loaded.clear();
        for (i, g) in list(&d["guilds"]).iter().enumerate() {
            self.add_guild(g, &d["merged_members"][i]);
        }
        self.settings = Settings::default();
        self.settings.merge(&text(&d["user_settings_proto"]));
        if self.settings.folders.is_empty() {
            // Ancien format, encore envoyé à certains comptes.
            let old = &d["user_settings"];
            let folder = |f: &Value| Folder {
                guilds: list(&f["guild_ids"]).iter().map(id).collect(),
                id: (!f["id"].is_null()).then(|| f["id"].as_i64().unwrap_or(0) as u64),
                name: text(&f["name"]),
                color: f["color"].as_u64().map(|c| c as u32),
            };
            self.settings.folders = list(&old["guild_folders"]).iter().map(folder).collect();
            if self.settings.folders.is_empty() {
                let one = |g: &Value| Folder { guilds: vec![id(g)], ..Default::default() };
                self.settings.folders = list(&old["guild_positions"]).iter().map(one).collect();
            }
        }
        self.presences.clear();
        self.lists.clear();
        for p in list(&d["presences"]).iter().chain(list(&d["merged_presences"]["friends"])) {
            let user = id(&p["user"]["id"]).max(id(&p["user_id"]));
            self.presences.insert(user, Presence::parse(p));
        }
        self.on_sessions(&d["sessions"]);
        for c in list(&d["private_channels"]) {
            let c = Channel::parse(c, 0, &self.users);
            self.channels.insert(c.id, c);
        }
        self.read_states(d);
        self.ready = true;
    }

    /// Non lus et sourdines tels que Discord les connaît.
    fn read_states(&mut self, d: &Value) {
        // Selon la version, une liste ou un objet `{entries: […]}`.
        let entries = |v: &Value| list(if v.is_array() { v } else { &v["entries"] }).to_vec();
        self.muted.clear();
        for g in entries(&d["user_guild_settings"]) {
            let muted = |v: &Value| v["muted"].as_bool() == Some(true);
            if muted(&g) {
                self.muted.insert(id(&g["guild_id"]));
            }
            let quiet = list(&g["channel_overrides"]).iter().filter(|c| muted(c)).map(|c| id(&c["channel_id"]));
            self.muted.extend(quiet);
        }
        self.unread.clear();
        self.mentions.clear();
        for r in entries(&d["read_state"]) {
            let Some(c) = self.channels.get(&id(&r["id"])) else { continue };
            if c.is_text() && c.last_message > id(&r["last_message_id"]) {
                self.unread.insert(c.id);
            }
            if let Some(n) = r["mention_count"].as_u64().filter(|n| *n > 0) {
                self.mentions.insert(c.id, n);
            }
        }
    }

    fn on_sessions(&mut self, all: &Value) {
        let all = list(all);
        let main = all.iter().find(|s| s["session_id"] == "all").or(all.first());
        if let Some(s) = main {
            self.presences.insert(self.me.id, Presence::parse(s));
        }
        self.own_presence();
    }
    /// Notre statut choisi l'emporte sur celui, technique, de la session.
    pub fn own_presence(&mut self) {
        let p = self.presences.entry(self.me.id).or_default();
        if !self.settings.status.is_empty() && self.settings.status != "unknown" {
            p.status = self.settings.status.clone();
        }
        if self.settings.loaded || !self.settings.custom.is_empty() {
            p.custom = self.settings.custom.clone();
        }
    }

    fn add_bond(&mut self, r: &Value) {
        let user = id(&r["id"]).max(id(&r["user_id"]));
        if r["user"]["username"].is_string() {
            self.users.insert(user, User::parse(&r["user"]));
        }
        self.set_ignored(user, r);
        match Bond::parse(r) {
            Some(b) => _ = self.bonds.insert(user, (b, r["nickname"].as_str().map(Into::into))),
            None => _ = self.bonds.remove(&user),
        }
    }
    fn set_ignored(&mut self, user: Id, r: &Value) {
        match r["user_ignored"].as_bool() {
            Some(true) => _ = self.ignored.insert(user),
            Some(false) => _ = self.ignored.remove(&user),
            None => {}
        }
    }
    /// Personne bloquée ou ignorée.
    pub fn is_masked(&self, user: Id) -> bool {
        self.ignored.contains(&user) || self.bond(user) == Some(Bond::Blocked)
    }
    pub fn timed_out(&self, guild: Id, user: Id) -> bool {
        self.members.get(&(guild, user)).is_some_and(|m| m.timeout > chrono::Utc::now().timestamp_millis())
    }
    /// Droits de modération utilisables sur cette personne.
    pub fn power(&self, guild: Id, user: Id) -> u64 {
        const VOICE: u64 = MUTE_MEMBERS | DEAFEN_MEMBERS | MOVE_MEMBERS;
        let Some(g) = self.guilds.get(&guild).filter(|_| user != self.me.id) else { return 0 };
        let Some(mine) = &g.my_roles else { return 0 };
        let all = |roles: &[Id]| {
            let p = roles.iter().chain([&g.id]).filter_map(|r| g.roles.get(r)).fold(0, |p, r| p | r.permissions);
            if p & ADMINISTRATOR != 0 { u64::MAX } else { p }
        };
        let top = |roles: &[Id]| roles.iter().filter_map(|r| g.roles.get(r)).map(|r| r.position).max().unwrap_or(0);
        let theirs = self.members.get(&(guild, user)).map_or(&[][..], |m| &m.roles);
        let owner = g.owner == self.me.id;
        let general = if owner { u64::MAX } else { all(mine) };
        // En vocal, les droits du salon comptent, mais pas l'ordre des rôles.
        let place = self.voice.get(&user).filter(|v| v.guild == guild).and_then(|v| self.channels.get(&v.channel));
        let mut p = place.map_or(general, |c| self.permissions(c)) & VOICE;
        if g.owner != user && (owner || top(mine) > top(theirs)) {
            p |= general & (KICK_MEMBERS | BAN_MEMBERS);
            // Discord refuse d'exclure temporairement un administrateur.
            if all(theirs) & ADMINISTRATOR == 0 {
                p |= general & MODERATE_MEMBERS;
            }
        }
        p
    }
    pub fn bond(&self, user: Id) -> Option<Bond> {
        self.bonds.get(&user).map(|b| b.0)
    }
    /// Personnes ayant ce lien avec nous, avec le nom à afficher, par ordre alphabétique.
    pub fn bonded(&self, kind: Bond) -> Vec<(&User, &str)> {
        let with = self.bonds.iter().filter(|(_, b)| b.0 == kind);
        let mut all: Vec<_> = with
            .filter_map(|(i, b)| {
                let u = self.users.get(i)?;
                Some((u, b.1.as_deref().unwrap_or(u.display())))
            })
            .collect();
        all.sort_by_cached_key(|(u, n)| (n.to_lowercase(), u.id));
        all
    }
    /// Conversation à deux déjà ouverte avec cette personne.
    pub fn dm_with(&self, user: Id) -> Option<Id> {
        let with = |c: &&Channel| c.kind == 1 && c.recipients.first().is_some_and(|r| r.id == user);
        self.channels.values().filter(with).max_by_key(|c| c.last_message).map(|c| c.id)
    }

    fn add_member(&mut self, guild: Id, m: &Value) {
        let user = id(&m["user"]["id"]).max(id(&m["user_id"]));
        if m["user"]["username"].is_string() {
            self.users.insert(user, User::parse(&m["user"]));
        }
        self.members.insert((guild, user), Member::parse(m));
    }

    /// Colonne des serveurs, dossiers compris, dans l'ordre choisi sur Discord.
    pub fn rail(&self) -> Vec<Folder> {
        let placed: HashSet<Id> = self.settings.folders.iter().flat_map(|f| &f.guilds).copied().collect();
        // Discord met tout en haut les serveurs qu'on vient de rejoindre.
        let new = self.guild_order.iter().filter(|g| !placed.contains(g));
        let mut out: Vec<Folder> =
            new.map(|g| Folder { guilds: vec![*g], ..Default::default() }).collect();
        for f in &self.settings.folders {
            let guilds: Vec<Id> = f.guilds.iter().copied().filter(|g| self.guilds.contains_key(g)).collect();
            if !guilds.is_empty() {
                out.push(Folder { guilds, ..f.clone() });
            }
        }
        out
    }
    /// (non lu, mentions) d'un serveur.
    pub fn activity(&self, guild: Id) -> (bool, u64) {
        let here = |c: &&Id| self.channels.get(*c).is_some_and(|x| x.guild == guild);
        let loud = |c: &&Id| !self.muted.contains(*c) && self.channels.get(*c).is_some_and(|x| self.can_view(x));
        let unread = !self.muted.contains(&guild) && self.unread.iter().filter(here).any(|c| loud(&c));
        (unread, self.mentions.iter().filter(|(c, _)| here(c)).map(|(_, n)| n).sum())
    }
    /// Pseudo et couleur d'une personne dans un serveur.
    pub fn look(&self, guild: Id, user: &User) -> (String, Option<u32>) {
        let Some(m) = self.members.get(&(guild, user.id)) else { return (user.display().to_owned(), None) };
        let roles = self.guilds.get(&guild).map(|g| &g.roles);
        let colored = m.roles.iter().filter_map(|r| roles?.get(r)).filter(|r| r.color != 0);
        let color = colored.max_by_key(|r| r.position).map(|r| r.color);
        (m.nick.clone().unwrap_or_else(|| user.display().to_owned()), color)
    }
    pub fn status(&self, user: Id) -> &str {
        self.presences.get(&user).map_or("offline", |p| p.status.as_str())
    }

    fn add_guild(&mut self, v: &Value, merged: &Value) {
        if v["unavailable"].as_bool() == Some(true) {
            return;
        }
        let p = if v["properties"].is_object() { &v["properties"] } else { v };
        let gid = id(&v["id"]);
        let me = self.me.id;
        let my_roles = list(&v["members"])
            .iter()
            .chain(list(merged))
            .find(|m| id(&m["user"]["id"]) == me || id(&m["user_id"]) == me)
            .map(|m| list(&m["roles"]).iter().map(id).collect());
        let guild = Guild {
            id: gid,
            name: text(&p["name"]),
            icon: p["icon"].as_str().map(Into::into),
            owner: id(&p["owner_id"]),
            tier: p["premium_tier"].as_u64().unwrap_or(0),
            roles: list(&v["roles"]).iter().map(parse_role).collect(),
            emojis: parse_emojis(&v["emojis"]),
            my_roles,
        };
        for c in list(&v["channels"]) {
            let c = Channel::parse(c, gid, &self.users);
            self.channels.insert(c.id, c);
        }
        for m in list(&v["members"]).iter().chain(list(merged)) {
            self.add_member(gid, m);
        }
        for s in list(&v["voice_states"]) {
            self.on_voice(s, gid);
        }
        if self.guilds.insert(gid, guild).is_none() {
            self.guild_order.push(gid);
        }
    }

    fn on_voice(&mut self, d: &Value, guild: Id) {
        let (user, channel) = (id(&d["user_id"]), id(&d["channel_id"]));
        if d["member"]["user"]["username"].is_string() {
            self.users.insert(user, User::parse(&d["member"]["user"]));
        }
        if channel == 0 {
            if self.voice.get(&user).is_some_and(|v| v.guild == guild) {
                self.voice.remove(&user);
            }
            return;
        }
        let on = |k: &str| d[k].as_bool() == Some(true);
        let state = VoiceState {
            guild,
            channel,
            mute: on("self_mute") || on("mute"),
            deaf: on("self_deaf") || on("deaf"),
            server_mute: on("mute"),
            server_deaf: on("deaf"),
            video: on("self_video"),
            stream: on("self_stream"),
        };
        self.voice.insert(user, state);
    }

    /// Personnes présentes dans un salon vocal ou un appel.
    pub fn in_voice(&self, channel: Id) -> Vec<(User, &VoiceState)> {
        let mut all: Vec<_> = self
            .voice
            .iter()
            .filter(|(_, v)| v.channel == channel)
            .map(|(u, v)| (self.user(*u, channel), v))
            .collect();
        all.sort_by_key(|(u, _)| (u.display().to_lowercase(), u.id));
        all
    }
    fn user(&self, user: Id, channel: Id) -> User {
        if user == self.me.id {
            return self.me.clone();
        }
        let friend = || self.channels.get(&channel)?.recipients.iter().find(|r| r.id == user);
        let unknown = || User { id: user, username: "Inconnu".into(), ..Default::default() };
        self.users.get(&user).or_else(friend).cloned().unwrap_or_else(unknown)
    }

    fn on_edit(&mut self, d: &Value, plugins: &Plugins) {
        let Some(old) =
            self.messages.get_mut(&id(&d["channel_id"])).and_then(|c| c.get_mut(&id(&d["id"])))
        else {
            return;
        };
        // Les mises à jour partielles (aperçu de lien…) n'ont pas forcément de contenu.
        if d["content"].is_string() && d["author"].is_object() {
            let mut new = Message::parse(d);
            new.nick = new.nick.or(old.nick.take());
            new.reply = new.reply.or(old.reply.take());
            if !d["reactions"].is_array() {
                new.reactions = std::mem::take(&mut old.reactions);
            }
            new.history = std::mem::take(&mut old.history);
            new.deleted = old.deleted;
            if new.content != old.content {
                plugins.message_edited(old, &mut new);
            }
            *old = new;
        }
    }

    fn on_reaction(&mut self, event: &str, d: &Value) {
        let mine = id(&d["user_id"]) == self.me.id;
        let msgs = self.messages.get_mut(&id(&d["channel_id"]));
        let Some(m) = msgs.and_then(|c| c.get_mut(&id(&d["message_id"]))) else { return };
        let emoji = Emoji::parse(&d["emoji"]);
        let at = m.reactions.iter().position(|r| r.emoji == emoji);
        match (event, at) {
            ("MESSAGE_REACTION_REMOVE_ALL", _) => m.reactions.clear(),
            ("MESSAGE_REACTION_REMOVE_EMOJI", Some(i)) => {
                m.reactions.remove(i);
            }
            ("MESSAGE_REACTION_ADD", None) => m.reactions.push(Reaction { emoji, count: 1, me: mine }),
            // Déjà comptée par l'historique, chargé entre-temps.
            ("MESSAGE_REACTION_ADD", Some(i)) if !(mine && m.reactions[i].me) => {
                m.reactions[i].count += 1;
                m.reactions[i].me |= mine;
            }
            ("MESSAGE_REACTION_REMOVE", Some(i)) if !mine || m.reactions[i].me => {
                let r = &mut m.reactions[i];
                r.count = r.count.saturating_sub(1);
                r.me &= !mine;
                if r.count == 0 {
                    m.reactions.remove(i);
                }
            }
            _ => {}
        }
    }

    fn on_delete(&mut self, channel: Id, message: Id, plugins: &Plugins) {
        let me = self.me.id;
        let Some(msgs) = self.messages.get_mut(&channel) else { return };
        let Some(m) = msgs.get_mut(&message) else { return };
        if plugins.keep_deleted(m, me) {
            m.deleted = true;
        } else {
            msgs.remove(&message);
        }
    }

    /// Fusionne l'historique sans perdre ce que MessageLogger a gardé.
    pub fn add_history(&mut self, channel: Id, msgs: &[Value]) {
        let all = self.messages.entry(channel).or_default();
        for v in msgs {
            let mut m = Message::parse(v);
            m.channel = channel;
            if let Some(old) = all.get_mut(&m.id) {
                m.history = std::mem::take(&mut old.history);
                m.nick = m.nick.or(old.nick.take());
            }
            all.insert(m.id, m);
        }
    }

    pub fn can_view(&self, c: &Channel) -> bool {
        self.permissions(c) & VIEW_CHANNEL != 0
    }
    pub fn can_react(&self, c: &Channel) -> bool {
        self.permissions(c) & ADD_REACTIONS != 0
    }
    /// Hauteur et images par seconde permises par Discord pour un partage d'écran.
    pub fn share_limit(&self, guild: Id) -> (u32, u32) {
        let tier = self.guilds.get(&guild).map_or(0, |g| g.tier);
        match (self.me.premium, tier) {
            // Image réduite à 1440 au plus : au-delà, l'encodage ne suit plus.
            (2, _) => (1440, 60),
            (1, _) | (_, 2..) => (1080, 60),
            (_, 1) => (720, 60),
            _ => (720, 30),
        }
    }
    pub fn can_attach(&self, c: &Channel) -> bool {
        self.permissions(c) & ATTACH_FILES != 0
    }
    /// Tous les droits quand rien ne permet de les calculer.
    fn permissions(&self, c: &Channel) -> u64 {
        let Some(g) = self.guilds.get(&c.guild) else { return u64::MAX };
        let Some(mine) = &g.my_roles else { return u64::MAX };
        if g.owner == self.me.id {
            return u64::MAX;
        }
        let perm = |r: &Id| g.roles.get(r).map_or(0, |r| r.permissions);
        let mut p = mine.iter().fold(perm(&g.id), |p, r| p | perm(r));
        if p & ADMINISTRATOR != 0 {
            return u64::MAX;
        }
        let mut apply = |allow: u64, deny: u64| p = (p & !deny) | allow;
        // Ordre imposé par Discord : @everyone, puis rôles cumulés, puis membre.
        for o in c.overwrites.iter().filter(|o| o.id == g.id) {
            apply(o.allow, o.deny);
        }
        let (allow, deny) = c
            .overwrites
            .iter()
            .filter(|o| o.id != g.id && mine.contains(&o.id))
            .fold((0, 0), |(a, d), o| (a | o.allow, d | o.deny));
        apply(allow, deny);
        for o in c.overwrites.iter().filter(|o| o.id == self.me.id) {
            apply(o.allow, o.deny);
        }
        p
    }

    pub fn dms(&self) -> Vec<&Channel> {
        let mut v: Vec<_> = self.channels.values().filter(|c| matches!(c.kind, 1 | 3)).collect();
        // Sans message, c'est la date de création qui compte.
        v.sort_by_key(|c| std::cmp::Reverse(c.last_message.max(c.id)));
        v
    }

    /// Salons d'un serveur dans l'ordre d'affichage, catégories comprises.
    pub fn guild_channels(&self, guild: Id) -> Vec<&Channel> {
        let all: Vec<_> = self.channels.values().filter(|c| c.guild == guild).collect();
        let children = |parent: Id| {
            let mut v: Vec<_> =
                all.iter().copied().filter(|c| !c.is_category() && c.parent == parent).collect();
            v.sort_by_key(|c| (c.is_voice(), c.position, c.id));
            v
        };
        let mut cats: Vec<_> = all.iter().copied().filter(|c| c.is_category()).collect();
        cats.sort_by_key(|c| (c.position, c.id));
        let mut out = children(0);
        for cat in cats {
            out.push(cat);
            out.extend(children(cat.id));
        }
        out
    }
}

fn parse_emojis(v: &Value) -> Vec<Emoji> {
    let usable = |e: &&Value| e["animated"].as_bool() != Some(true) && e["available"].as_bool() != Some(false);
    list(v).iter().filter(usable).map(Emoji::parse).collect()
}

fn parse_role(v: &Value) -> (Id, Role) {
    (id(&v["id"]), Role {
        name: text(&v["name"]),
        color: v["color"].as_u64().unwrap_or(0) as u32,
        position: v["position"].as_i64().unwrap_or(0),
        permissions: id(&v["permissions"]),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo;
    use serde_json::json;

    fn demo_store() -> (Store, Plugins) {
        let (mut s, p) = (Store::default(), Plugins::new(None));
        s.handle("READY", &demo::ready(), &p);
        s.add_history(demo::GENERAL, &demo::history());
        (s, p)
    }

    #[test]
    fn message_logger_keeps_deleted_and_edits() {
        let (mut s, p) = demo_store();
        demo::live_events().iter().for_each(|(e, d)| s.handle(e, d, &p));
        let msgs = &s.messages[&demo::GENERAL];
        assert!(msgs.values().any(|m| m.deleted));
        assert!(msgs.values().any(|m| m.history.len() == 1 && m.history[0] != m.content));
        // Recharger l'historique ne doit rien effacer.
        let n = msgs.len();
        s.add_history(demo::GENERAL, &demo::history()[..1]);
        assert_eq!(s.messages[&demo::GENERAL].len(), n);
    }

    #[test]
    fn deleted_messages_vanish_without_logger() {
        let (mut s, mut p) = demo_store();
        p.set_enabled("MessageLogger", false);
        let n = s.messages[&demo::GENERAL].len();
        demo::live_events().iter().for_each(|(e, d)| s.handle(e, d, &p));
        assert_eq!(s.messages[&demo::GENERAL].len(), n - 1);
        assert!(s.messages[&demo::GENERAL].values().all(|m| !m.deleted && m.history.is_empty()));
    }

    #[test]
    fn voice_presence_follows_joins_and_leaves() {
        let (mut s, p) = demo_store();
        let before = s.in_voice(demo::VOICE).len();
        let mut d = json!({"guild_id": demo::GUILD.to_string(), "user_id": "5", "channel_id": demo::VOICE.to_string(),
                           "self_stream": true, "member": {"user": {"id": "5", "username": "zoe"}}});
        s.handle("VOICE_STATE_UPDATE", &d, &p);
        let now = s.in_voice(demo::VOICE);
        assert_eq!(now.len(), before + 1);
        assert!(now.iter().any(|(u, v)| u.username == "zoe" && v.stream));
        d["channel_id"] = Value::Null;
        s.handle("VOICE_STATE_UPDATE", &d, &p);
        assert_eq!(s.in_voice(demo::VOICE).len(), before);
    }

    /// Forme des comptes récents : objets partagés et réglages en protobuf.
    #[test]
    fn modern_ready_keeps_folders_names_and_unreads() {
        let guild = |i: u64| json!({"id": i.to_string(), "properties": {"name": format!("G{i}"), "owner_id": "9"},
            "roles": [{"id": i.to_string(), "name": "@everyone", "permissions": "1024"},
                      {"id": "50", "name": "vert", "color": 65280, "position": 3, "permissions": "0"}],
            "channels": [{"id": format!("{i}0"), "type": 0, "name": "salon", "last_message_id": "900"}]});
        let (mut s, p) = (Store::default(), Plugins::new(None));
        s.handle("READY", &json!({
            "user": {"id": "1", "username": "moi"},
            "users": [{"id": "2", "username": "ami", "global_name": "Ami"}],
            "guilds": [guild(7), guild(5), guild(8), guild(6)],
            "merged_members": [[], [{"user_id": "1", "roles": ["50"], "nick": "Chef"}], [], []],
            "private_channels": [{"id": "30", "type": 1, "recipient_ids": ["2"], "last_message_id": "10"}],
            "read_state": {"entries": [{"id": "50", "last_message_id": "899", "mention_count": 2},
                                       {"id": "70", "last_message_id": "900"}]},
            "user_settings_proto": crate::proto::tests::sample(5, 6, 7),
        }), &p);
        let rail: Vec<_> = s.rail().into_iter().map(|f| (f.guilds, f.name)).collect();
        assert_eq!(rail, [(vec![8], "".into()), (vec![5, 6], "Jeux".to_owned()), (vec![7], "".into())]);
        assert_eq!(s.dms()[0].name, "Ami");
        assert_eq!((s.activity(5), s.activity(7)), ((true, 2), (false, 0)));
        assert_eq!(s.look(5, &s.me), ("Chef".into(), Some(65280)));
        assert_eq!(s.status(1), "invisible");
        s.handle("GUILD_CREATE", &guild(9), &p);
        assert_eq!(s.rail()[1].guilds, [9]);
    }

    #[test]
    fn reactions_follow_events() {
        let (mut s, p) = (Store::default(), Plugins::new(None));
        s.me.id = 1;
        s.add_history(5, &[json!({"id": "9", "content": "a", "author": {"id": "2"},
            "reactions": [{"emoji": {"id": null, "name": "👍"}, "count": 2, "me": false}]})]);
        let ev = |user: &str, e: Value| json!({"user_id": user, "channel_id": "5", "message_id": "9", "emoji": e});
        let (thumb, cat) = (json!({"id": null, "name": "👍"}), json!({"id": "77", "name": "chat"}));
        let state = |s: &Store| -> Vec<(u64, bool)> { s.messages[&5][&9].reactions.iter().map(|r| (r.count, r.me)).collect() };
        s.handle("MESSAGE_REACTION_ADD", &ev("1", thumb.clone()), &p);
        s.handle("MESSAGE_REACTION_ADD", &ev("1", thumb.clone()), &p);
        s.handle("MESSAGE_REACTION_ADD", &ev("3", cat.clone()), &p);
        assert_eq!(state(&s), [(3, true), (1, false)]);
        s.handle("MESSAGE_UPDATE", &json!({"id": "9", "channel_id": "5", "content": "b", "author": {"id": "2"}}), &p);
        s.handle("MESSAGE_REACTION_REMOVE", &ev("3", cat), &p);
        assert_eq!(state(&s), [(3, true)], "une modification du message ne doit rien perdre");
        s.handle("MESSAGE_REACTION_REMOVE", &ev("1", thumb.clone()), &p);
        s.handle("MESSAGE_REACTION_REMOVE", &ev("1", thumb), &p);
        assert_eq!(state(&s), [(2, false)]);
        s.handle("MESSAGE_REACTION_REMOVE_ALL", &ev("0", Value::Null), &p);
        assert!(state(&s).is_empty());
    }

    #[test]
    fn friends_follow_events() {
        let (mut s, p) = demo_store();
        let names = |s: &Store, b| -> Vec<String> { s.bonded(b).into_iter().map(|x| x.1.to_owned()).collect() };
        assert_eq!(names(&s, Bond::Friend), ["Léa", "Nina", "Tomtom"]);
        assert_eq!(names(&s, Bond::Incoming), ["Zoé"]);
        let zoe = s.bonded(Bond::Incoming)[0].0.id;
        s.handle("RELATIONSHIP_ADD", &json!({"id": zoe.to_string(), "type": 1, "nickname": null}), &p);
        s.handle("RELATIONSHIP_REMOVE", &json!({"id": demo::TOM.to_string(), "type": 1}), &p);
        s.handle("RELATIONSHIP_UPDATE", &json!({"id": demo::LEA.to_string(), "type": 1, "nickname": "Lélé"}), &p);
        assert_eq!(names(&s, Bond::Friend), ["Lélé", "Nina", "Zoé"]);
        assert_eq!(s.dm_with(demo::LEA), Some(4000 << 22));
        assert_eq!(s.dm_with(zoe), None);
        s.handle("RELATIONSHIP_ADD", &json!({"id": zoe.to_string(), "type": 0, "user_ignored": true}), &p);
        assert!(s.is_masked(zoe) && s.bond(zoe).is_none());
        s.handle("RELATIONSHIP_REMOVE", &json!({"id": zoe.to_string()}), &p);
        assert!(!s.is_masked(zoe));
        s.me.premium = 2;
        s.handle("USER_UPDATE", &json!({"id": demo::ME.to_string(), "username": "moi", "global_name": "Neuf"}), &p);
        assert_eq!((s.me.display(), s.me.premium), ("Neuf", 2));
    }

    #[test]
    fn hidden_channel_permissions() {
        let (mut s, p) = demo_store();
        assert!(s.can_view(&s.channels[&demo::GENERAL]));
        assert!(!s.can_view(&s.channels[&demo::STAFF]));
        s.handle(
            "GUILD_MEMBER_UPDATE",
            &json!({"guild_id": demo::GUILD.to_string(), "user": {"id": demo::ME.to_string()},
                    "roles": [demo::STAFF_ROLE.to_string()]}),
            &p,
        );
        assert!(s.can_view(&s.channels[&demo::STAFF]));
    }

    #[test]
    fn moderation_follows_roles() {
        let (mut s, p) = (Store::default(), Plugins::new(None));
        s.handle("READY", &demo::ready(), &p);
        let g = demo::GUILD;
        let usual = KICK_MEMBERS | BAN_MEMBERS | MODERATE_MEMBERS;
        let voice = MUTE_MEMBERS | DEAFEN_MEMBERS | MOVE_MEMBERS;
        assert_eq!(s.power(g, demo::TOM), usual | voice);
        // Propriétaire : seulement en vocal. Soi-même : rien.
        assert_eq!(s.power(g, demo::LEA), voice);
        assert_eq!(s.power(g, demo::ME), 0);
        assert_eq!(s.power(0, demo::TOM), 0);
        // Tom reçoit le même rôle que nous : plus de sanction possible.
        let role = (2003u64 << 22).to_string();
        let mut d = json!({"guild_id": g.to_string(), "user": {"id": demo::TOM.to_string()}, "roles": [role],
                           "communication_disabled_until": "2099-01-01T00:00:00+00:00"});
        s.handle("GUILD_MEMBER_UPDATE", &d, &p);
        assert_eq!((s.power(g, demo::TOM), s.timed_out(g, demo::TOM)), (voice, true));
        d["communication_disabled_until"] = Value::Null;
        s.handle("GUILD_MEMBER_UPDATE", &d, &p);
        assert!(!s.timed_out(g, demo::TOM));
    }
}
