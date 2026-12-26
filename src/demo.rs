//! Données fictives pour `--demo` (essai sans compte) et pour les tests.
use crate::model::Id;
use serde_json::{json, Value};

pub const ME: Id = 1000 << 22;
pub const GUILD: Id = 2000 << 22;
pub const STAFF_ROLE: Id = 2001 << 22;
pub const GENERAL: Id = 3001 << 22;
pub const STAFF: Id = 3003 << 22;
pub const VOICE: Id = 3004 << 22;
pub const LEA: Id = 1001 << 22;
pub const TOM: Id = 1002 << 22;

/// Identifiant daté du 26 décembre 2026, minute `m`.
fn mid(m: u64) -> String {
    ((1_798_300_800_000u64 + m * 60_000 - 1_420_070_400_000) << 22).to_string()
}
fn user(id: Id, name: &str, global: &str, flags: u64) -> Value {
    json!({"id": id.to_string(), "username": name, "global_name": global, "public_flags": flags})
}
fn msg(m: u64, author: Value, content: &str) -> Value {
    json!({"id": mid(m), "channel_id": GENERAL.to_string(), "type": 0, "author": author, "content": content})
}
fn lea() -> Value {
    user(LEA, "lea.dev", "Léa", 1 << 22)
}
fn tom() -> Value {
    user(TOM, "tom_42", "Tom", 1 << 6)
}

fn other(n: u64, name: &str) -> Value {
    json!({"id": ((5000 + n) << 22).to_string(), "name": name, "owner_id": "1", "roles": [],
           "channels": [{"id": ((5010 + n) << 22).to_string(), "type": 0, "name": "accueil", "last_message_id": mid(n)}]})
}

pub fn profiles() -> Vec<Value> {
    let bio = "Développeuse **bas niveau**\nAssembleur et électronique";
    vec![
        json!({"user": lea(), "user_profile": {"bio": bio, "pronouns": "elle", "theme_colors": [0xe8dcc8, 0xc0b090]},
               "badges": [{"description": "Développeuse active", "icon": "6bdc42827a38498929a4920da12695d9"}],
               "connected_accounts": [{"type": "github", "name": "lea-dev"}],
               "mutual_guilds": [{"id": GUILD.to_string()}], "mutual_friends_count": 2}),
        json!({"user": user(ME, "moi", "Moi", 0), "user_profile": {"bio": "Je teste FaultCord"}}),
        json!({"user": tom(), "user_profile": {}}),
    ]
}

pub fn ready() -> Value {
    let g = GUILD.to_string();
    json!({
        "user": user(ME, "moi", "Moi", 0),
        "user_settings_proto": "WgoKCAoGb25saW5l",
        "user_settings": {"guild_folders": [
            {"guild_ids": [g], "id": null},
            {"guild_ids": [(5001u64 << 22).to_string(), (5002u64 << 22).to_string(), (5003u64 << 22).to_string()],
             "id": 7, "name": "Jeux", "color": 0x23a55a},
            {"guild_ids": [(5004u64 << 22).to_string()], "id": null}]},
        "relationships": [
            {"id": LEA.to_string(), "type": 1, "nickname": null, "user": lea()},
            {"id": TOM.to_string(), "type": 1, "nickname": "Tomtom", "user": tom()},
            {"id": (6001u64 << 22).to_string(), "type": 1, "user": user(6001 << 22, "nina", "Nina", 0)},
            {"id": (6002u64 << 22).to_string(), "type": 3, "user": user(6002 << 22, "zoe.b", "Zoé", 0)},
            {"id": (6003u64 << 22).to_string(), "type": 4, "user": user(6003 << 22, "max99", "Max", 0)},
            {"id": (6004u64 << 22).to_string(), "type": 2, "user": user(6004 << 22, "spam", "Spam", 0)}],
        "presences": [
            {"user": {"id": LEA.to_string()}, "status": "dnd",
             "activities": [{"type": 4, "state": "En plein code", "emoji": {"name": "🦀"}}]},
            {"user": {"id": TOM.to_string()}, "status": "idle", "activities": []}],
        "sessions": [{"session_id": "all", "status": "online", "activities": []}],
        "read_state": [{"id": (5012u64 << 22).to_string(), "last_message_id": "1", "mention_count": 3},
                       {"id": (4001u64 << 22).to_string(), "last_message_id": "1", "mention_count": 1}],
        "guilds": [{
            "id": g, "name": "Serveur démo", "owner_id": LEA.to_string(),
            "roles": [{"id": g, "name": "@everyone", "permissions": "33856"},
                      {"id": STAFF_ROLE.to_string(), "name": "Modération", "permissions": "0"},
                      {"id": (2003u64 << 22).to_string(), "name": "Gardien", "position": 3, "permissions": "1099540987910"},
                      {"id": (2002u64 << 22).to_string(), "name": "Rustacé", "color": 0xe67e22, "position": 2, "permissions": "0"}],
            "members": [{"user": {"id": ME.to_string()}, "roles": [(2003u64 << 22).to_string()]}, {"user": lea(), "roles": [(2002u64 << 22).to_string()]}, {"user": tom()}],
            "voice_states": [
                {"user_id": LEA.to_string(), "channel_id": VOICE.to_string(), "self_video": true},
                {"user_id": TOM.to_string(), "channel_id": VOICE.to_string(), "self_mute": true, "self_stream": true}],
            "channels": [
                {"id": (3000u64 << 22).to_string(), "type": 4, "name": "Salons textuels", "position": 0},
                {"id": GENERAL.to_string(), "type": 0, "name": "général", "topic": "On parle de tout", "position": 0, "parent_id": (3000u64 << 22).to_string()},
                {"id": (3002u64 << 22).to_string(), "type": 0, "name": "rust", "position": 1, "parent_id": (3000u64 << 22).to_string()},
                {"id": STAFF.to_string(), "type": 0, "name": "modération", "topic": "Réservé au staff", "position": 2, "parent_id": (3000u64 << 22).to_string(), "last_message_id": mid(3),
                 "permission_overwrites": [{"id": g, "type": 0, "allow": "0", "deny": "1024"},
                                           {"id": STAFF_ROLE.to_string(), "type": 0, "allow": "1024", "deny": "0"}]},
                {"id": VOICE.to_string(), "type": 2, "name": "Vocal", "position": 3, "parent_id": (3000u64 << 22).to_string()}
            ]
        }, other(1, "Les Joueurs"), other(2, "Mine Craft"), other(3, "Zone Rétro"), other(4, "Atelier Photo")],
        "private_channels": [
            {"id": (4000u64 << 22).to_string(), "type": 1, "recipients": [lea()], "last_message_id": mid(9)},
            {"id": (4001u64 << 22).to_string(), "type": 1, "recipients": [tom()], "last_message_id": mid(8)},
            {"id": (4002u64 << 22).to_string(), "type": 3, "name": "Week-end", "recipients": [lea(), tom()], "last_message_id": mid(1)}]
    })
}

/// Quatre quêtes, dont une expirée.
pub fn quests() -> Value {
    let quest = |n: u64, game: &str, task: &str, end: &str, status: Value| {
        json!({"id": n.to_string(), "user_status": status, "config": {
            "expires_at": end, "colors": {"primary": "#3c45a5"}, "assets": {"hero": "hero.jpg"},
            "messages": {"quest_name": format!("Quête {game}"), "game_title": game, "game_publisher": "Studio démo"},
            "task_config_v2": {"join_operator": "or", "tasks": {task: {"target": 900}}},
            "rewards_config": {"platforms": [0], "rewards": [{"type": 4, "messages": {"name": "700 Orbes"}}]}}})
    };
    let now = json!("2026-12-20T10:00:00+00:00");
    json!({"quests": [
        quest(1, "Neuf", "WATCH_VIDEO", "2099-01-03T00:00:00+00:00", Value::Null),
        quest(2, "En cours", "PLAY_ON_DESKTOP", "2099-01-02T00:00:00+00:00",
              json!({"enrolled_at": now, "progress": {"PLAY_ON_DESKTOP": {"value": 360}}})),
        quest(3, "Terminé", "PLAY_ON_DESKTOP", "2099-01-01T00:00:00+00:00",
              json!({"enrolled_at": now, "completed_at": now, "progress": {"PLAY_ON_DESKTOP": {"value": 900}}})),
        quest(4, "Expiré", "PLAY_ON_DESKTOP", "2020-01-01T00:00:00+00:00", Value::Null)]})
}

pub fn invite() -> Value {
    json!({"guild": {"id": "77", "name": "Les Rustacés", "icon": null, "description": "On parle de Rust et de crabes."},
           "inviter": lea(), "approximate_member_count": 12_480, "approximate_presence_count": 1_302})
}

pub fn history() -> Vec<Value> {
    let mut reply = msg(5, user(ME, "moi", "Moi", 0), "Oui, avec `egui` et **zéro** Electron");
    reply["referenced_message"] = msg(4, tom(), "C'est vraiment du Rust natif ?");
    let mut hello = msg(1, lea(), "Salut tout le monde !");
    hello["reactions"] = json!([{"emoji": {"id": null, "name": "👋"}, "count": 3, "me": true},
                                {"emoji": {"id": null, "name": "❤️"}, "count": 1, "me": false}]);
    vec![
        hello,
        msg(2, lea(), "Vous avez testé **FaultCord** ? Le code : https://www.rust-lang.org/"),
        msg(3, tom(), "Rendez-vous à 20h https://discord.gg/demo"),
        msg(4, tom(), "C'est vraiment du Rust natif ?"),
        reply,
        msg(6, tom(), "Oups, je vais supprimer ce message"),
    ]
}

pub fn live_events() -> Vec<(&'static str, Value)> {
    let mut edit = msg(3, tom(), "Rendez-vous à 21h https://discord.gg/demo");
    edit["edited_timestamp"] = json!("2026-12-26T16:10:00Z");
    let member = |user: Value, roles: Value, status: &str| {
        let activities = if status == "dnd" { json!([{"type": 4, "state": "En plein code"}]) } else { json!([]) };
        json!({"member": {"user": user, "roles": roles, "presence": {"status": status, "activities": activities}}})
    };
    let mut bot = user(6000 << 22, "robot", "Robot utile", 0);
    bot["bot"] = json!(true);
    let rust = (2002u64 << 22).to_string();
    let group = |id: &str| json!({"group": {"id": id}});
    let list = json!({
        "guild_id": GUILD.to_string(), "id": "everyone",
        "groups": [{"id": rust, "count": 1}, {"id": "online", "count": 3}, {"id": "offline", "count": 2}],
        "ops": [{"op": "SYNC", "range": [0, 99], "items": [
            group(&rust), member(lea(), json!([rust]), "dnd"),
            group("online"), member(user(ME, "moi", "Moi", 0), json!([]), "online"), member(bot, json!([]), "online"),
            member(tom(), json!([]), "idle"),
            group("offline"), member(user(6001 << 22, "nina", "Nina", 0), json!([]), "offline")]}],
    });
    vec![
        ("GUILD_MEMBER_LIST_UPDATE", list),
        ("MESSAGE_UPDATE", edit),
        ("MESSAGE_DELETE", json!({"id": mid(6), "channel_id": GENERAL.to_string()})),
    ]
}
