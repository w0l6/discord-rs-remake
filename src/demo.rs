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

pub fn ready() -> Value {
    let g = GUILD.to_string();
    json!({
        "user": user(ME, "moi", "Moi", 0),
        "guilds": [{
            "id": g, "name": "Serveur démo", "owner_id": LEA.to_string(),
            "roles": [{"id": g, "name": "@everyone", "permissions": "1024"},
                      {"id": STAFF_ROLE.to_string(), "name": "Modération", "permissions": "0"}],
            "members": [{"user": {"id": ME.to_string()}, "roles": []}, {"user": lea()}, {"user": tom()}],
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
        }],
        "private_channels": [{"id": (4000u64 << 22).to_string(), "type": 1, "recipients": [lea()]}]
    })
}

pub fn history() -> Vec<Value> {
    let mut reply = msg(5, user(ME, "moi", "Moi", 0), "Oui, avec `egui` et **zéro** Electron");
    reply["referenced_message"] = msg(4, tom(), "C'est vraiment du Rust natif ?");
    vec![
        msg(1, lea(), "Salut tout le monde !"),
        msg(2, lea(), "Vous avez testé **FaultCord** ? Le code : https://www.rust-lang.org/"),
        msg(3, tom(), "Rendez-vous à 20h"),
        msg(4, tom(), "C'est vraiment du Rust natif ?"),
        reply,
        msg(6, tom(), "Oups, je vais supprimer ce message"),
    ]
}

pub fn live_events() -> Vec<(&'static str, Value)> {
    let mut edit = msg(3, tom(), "Rendez-vous à 21h");
    edit["edited_timestamp"] = json!("2026-12-26T16:10:00Z");
    vec![
        ("MESSAGE_UPDATE", edit),
        ("MESSAGE_DELETE", json!({"id": mid(6), "channel_id": GENERAL.to_string()})),
    ]
}
