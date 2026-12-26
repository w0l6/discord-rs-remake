//! État local, mis à jour par les événements de la gateway.
use crate::{model::*, plugins::Plugins};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Default)]
pub struct Store {
    pub me: User,
    pub users: HashMap<Id, User>,
    pub guilds: HashMap<Id, Guild>,
    pub guild_order: Vec<Id>,
    pub channels: HashMap<Id, Channel>,
    pub messages: HashMap<Id, BTreeMap<Id, Message>>,
    pub loaded: HashSet<Id>,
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
            "GUILD_MEMBER_UPDATE" if id(&d["user"]["id"]) == self.me.id => {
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
            "MESSAGE_CREATE" => {
                let m = Message::parse(d);
                if let Some(c) = self.channels.get_mut(&m.channel) {
                    c.last_message = m.id;
                }
                if m.channel != self.open && m.author.id != self.me.id {
                    self.unread.insert(m.channel);
                }
                self.messages.entry(m.channel).or_default().insert(m.id, m);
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
        self.guilds.clear();
        self.guild_order.clear();
        self.channels.clear();
        // Des messages ont pu être manqués : on rechargera l'historique.
        self.loaded.clear();
        for (i, g) in list(&d["guilds"]).iter().enumerate() {
            self.add_guild(g, &d["merged_members"][i]);
        }
        let wanted: Vec<Id> = list(&d["user_settings"]["guild_positions"]).iter().map(id).collect();
        self.guild_order.sort_by_key(|g| wanted.iter().position(|w| w == g).unwrap_or(usize::MAX));
        for c in list(&d["private_channels"]) {
            let c = Channel::parse(c, 0, &self.users);
            self.channels.insert(c.id, c);
        }
        self.ready = true;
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
            roles: list(&v["roles"]).iter().map(parse_role).collect(),
            my_roles,
        };
        for c in list(&v["channels"]) {
            let c = Channel::parse(c, gid, &self.users);
            self.channels.insert(c.id, c);
        }
        if self.guilds.insert(gid, guild).is_none() {
            self.guild_order.push(gid);
        }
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
            new.history = std::mem::take(&mut old.history);
            new.deleted = old.deleted;
            if new.content != old.content {
                plugins.message_edited(old, &mut new);
            }
            *old = new;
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
        let Some(g) = self.guilds.get(&c.guild) else { return true };
        let Some(mine) = &g.my_roles else { return true };
        if g.owner == self.me.id {
            return true;
        }
        let perm = |r: &Id| g.roles.get(r).map_or(0, |r| r.permissions);
        let mut p = mine.iter().fold(perm(&g.id), |p, r| p | perm(r));
        if p & ADMINISTRATOR != 0 {
            return true;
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
        p & VIEW_CHANNEL != 0
    }

    pub fn dms(&self) -> Vec<&Channel> {
        let mut v: Vec<_> = self.channels.values().filter(|c| matches!(c.kind, 1 | 3)).collect();
        v.sort_by_key(|c| std::cmp::Reverse(c.last_message));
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

fn parse_role(v: &Value) -> (Id, Role) {
    (id(&v["id"]), Role { name: text(&v["name"]), permissions: id(&v["permissions"]) })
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
}
