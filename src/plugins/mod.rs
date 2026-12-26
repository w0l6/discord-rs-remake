//! API d'extensions. Pour en ajouter une : implémenter `Plugin`, puis
//! l'inscrire dans `builtin()`. Elle apparaît seule dans Paramètres > Extensions.
mod fake_badges;
mod message_logger;
mod small;

use crate::model::{Id, Message, User};
use eframe::egui::Ui;
use serde_json::{json, Value};
use std::path::PathBuf;

pub use fake_badges::real_badges;

#[derive(Clone, Debug, PartialEq)]
pub struct Badge {
    pub name: String,
    pub icon: String,
}

/// Message sur le point de partir.
#[derive(Clone, Debug, Default)]
pub struct Outgoing {
    pub content: String,
    pub reply_to: Option<Id>,
    pub ping_reply: bool,
}

/// Tous les points d'accroche ont un comportement neutre par défaut.
pub trait Plugin {
    fn name(&self) -> &'static str;
    fn description(&self) -> &'static str;
    fn default_enabled(&self) -> bool {
        false
    }
    /// `true` pour garder à l'écran un message supprimé.
    fn keep_deleted(&self, _msg: &Message, _me: Id) -> bool {
        false
    }
    fn message_edited(&self, _old: &Message, _new: &mut Message) {}
    fn before_send(&self, _msg: &mut Outgoing) {}
    fn show_hidden_channels(&self) -> bool {
        false
    }
    fn block_typing(&self) -> bool {
        false
    }
    /// Badges ajoutés localement au profil de `user`.
    fn badges(&self, _user: Id, _me: Id) -> Vec<Badge> {
        vec![]
    }
    fn display_name(&self, _user: &User, _shown: &str) -> Option<String> {
        None
    }
    fn has_settings(&self) -> bool {
        false
    }
    /// Renvoie `true` si un réglage a changé.
    fn settings_ui(&mut self, _ui: &mut Ui) -> bool {
        false
    }
    fn load(&mut self, _v: &Value) {}
    fn save(&self) -> Value {
        Value::Null
    }
}

pub struct Entry {
    pub enabled: bool,
    pub plugin: Box<dyn Plugin>,
}

pub struct Plugins {
    pub entries: Vec<Entry>,
    path: Option<PathBuf>,
}

fn builtin() -> Vec<Box<dyn Plugin>> {
    vec![
        Box::new(message_logger::MessageLogger::default()),
        Box::new(fake_badges::FakeBadges::default()),
        Box::new(small::ShowHiddenChannels),
        Box::new(small::SilentTyping),
        Box::new(small::NoReplyMention),
        Box::new(small::ClearUrls),
        Box::new(small::ShowUsernames),
    ]
}

impl Plugins {
    /// `path` : fichier de réglages, ou `None` pour ne rien lire ni écrire.
    pub fn new(path: Option<PathBuf>) -> Self {
        let saved: Value = path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let entries = builtin()
            .into_iter()
            .map(|mut plugin| {
                let s = &saved[plugin.name()];
                plugin.load(&s["settings"]);
                Entry { enabled: s["enabled"].as_bool().unwrap_or(plugin.default_enabled()), plugin }
            })
            .collect();
        Self { entries, path }
    }

    pub fn save(&self) -> std::io::Result<()> {
        let Some(path) = &self.path else { return Ok(()) };
        let mut all = json!({});
        for e in &self.entries {
            all[e.plugin.name()] = json!({"enabled": e.enabled, "settings": e.plugin.save()});
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, serde_json::to_vec_pretty(&all)?)
    }

    #[cfg(test)]
    pub fn set_enabled(&mut self, name: &str, on: bool) {
        self.entries.iter_mut().find(|e| e.plugin.name() == name).unwrap().enabled = on;
    }

    fn active(&self) -> impl Iterator<Item = &dyn Plugin> {
        self.entries.iter().filter(|e| e.enabled).map(|e| e.plugin.as_ref())
    }
    pub fn keep_deleted(&self, m: &Message, me: Id) -> bool {
        self.active().any(|p| p.keep_deleted(m, me))
    }
    pub fn message_edited(&self, old: &Message, new: &mut Message) {
        self.active().for_each(|p| p.message_edited(old, new));
    }
    pub fn before_send(&self, m: &mut Outgoing) {
        self.active().for_each(|p| p.before_send(m));
    }
    pub fn show_hidden_channels(&self) -> bool {
        self.active().any(|p| p.show_hidden_channels())
    }
    pub fn block_typing(&self) -> bool {
        self.active().any(|p| p.block_typing())
    }
    /// Badges connus sans charger le profil, puis ceux des extensions.
    pub fn badges(&self, user: &User, me: Id) -> Vec<Badge> {
        self.with_extra(real_badges(user.flags), user, me)
    }
    pub fn with_extra(&self, mut all: Vec<Badge>, user: &User, me: Id) -> Vec<Badge> {
        for b in self.active().flat_map(|p| p.badges(user.id, me)) {
            if !all.iter().any(|a| a.icon == b.icon) {
                all.push(b);
            }
        }
        all
    }
    pub fn display_name(&self, user: &User, shown: &str) -> String {
        self.active().find_map(|p| p.display_name(user, shown)).unwrap_or_else(|| shown.to_owned())
    }
}
