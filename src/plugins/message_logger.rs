use super::Plugin;
use crate::model::{Id, Message};
use eframe::egui::Ui;
use serde_json::{json, Value};

/// Garde en mémoire (jamais sur le disque) les messages supprimés ou modifiés.
pub struct MessageLogger {
    deleted: bool,
    edits: bool,
    ignore_self: bool,
    ignore_bots: bool,
}
impl Default for MessageLogger {
    fn default() -> Self {
        Self { deleted: true, edits: true, ignore_self: false, ignore_bots: false }
    }
}

impl Plugin for MessageLogger {
    fn name(&self) -> &'static str {
        "MessageLogger"
    }
    fn description(&self) -> &'static str {
        "Garde les messages supprimés (en rouge) et les anciennes versions des messages modifiés, jusqu'à la fermeture."
    }
    fn default_enabled(&self) -> bool {
        true
    }
    fn keep_deleted(&self, m: &Message, me: Id) -> bool {
        self.deleted && !(self.ignore_self && m.author.id == me) && !(self.ignore_bots && m.author.bot)
    }
    fn message_edited(&self, old: &Message, new: &mut Message) {
        if self.edits && !(self.ignore_bots && old.author.bot) {
            new.history.push(old.content.clone());
        }
    }
    fn has_settings(&self) -> bool {
        true
    }
    fn settings_ui(&mut self, ui: &mut Ui) -> bool {
        ui.checkbox(&mut self.deleted, "Garder les messages supprimés").changed()
            | ui.checkbox(&mut self.edits, "Garder l'historique des modifications").changed()
            | ui.checkbox(&mut self.ignore_self, "Ignorer mes propres suppressions").changed()
            | ui.checkbox(&mut self.ignore_bots, "Ignorer les bots").changed()
    }
    fn load(&mut self, v: &Value) {
        let get = |k: &str, d: bool| v[k].as_bool().unwrap_or(d);
        *self = Self {
            deleted: get("deleted", self.deleted),
            edits: get("edits", self.edits),
            ignore_self: get("ignore_self", self.ignore_self),
            ignore_bots: get("ignore_bots", self.ignore_bots),
        };
    }
    fn save(&self) -> Value {
        json!({"deleted": self.deleted, "edits": self.edits,
               "ignore_self": self.ignore_self, "ignore_bots": self.ignore_bots})
    }
}
