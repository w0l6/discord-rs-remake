use super::{Badge, Plugin};
use crate::model::{list, text, Id};
use eframe::egui::{self, Ui};
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// (nom, bit de `public_flags` ou 0, image sur le CDN Discord)
const KNOWN: &[(&str, u64, &str)] = &[
    ("Staff Discord", 1 << 0, "5e74e9b61934fc1f67c65515d1f7e60d"),
    ("Serveur partenaire", 1 << 1, "3f9748e53446a137a052f3454e2de41e"),
    ("Ancien modérateur certifié", 1 << 18, "fee1624003e2fee35cb398e125dc479b"),
    ("Événements HypeSquad", 1 << 2, "bf01d1073931f921909045f3a39fd264"),
    ("HypeSquad Bravery", 1 << 6, "8a88d63823d8a71cd5e390baa45efa02"),
    ("HypeSquad Brilliance", 1 << 7, "011940fd013da3f7fb926e4a1cd2e618"),
    ("HypeSquad Balance", 1 << 8, "3aa41de486fa12454c3761e8e223442e"),
    ("Chasseur de bugs", 1 << 3, "2717692c7dca7289b35297368a940dd0"),
    ("Chasseur de bugs doré", 1 << 14, "848f79194d4be5ff5f81505cbd0ce1e6"),
    ("Soutien de la première heure", 1 << 9, "7060786766c9c840eb3019e725d2b358"),
    ("Développeur de bot vérifié", 1 << 17, "6df5892e0f35b051f8b61eace34f4967"),
    ("Développeur actif", 1 << 22, "6bdc42827a38498929a4920da12695d9"),
    ("Nitro", 0, "2ba85e8026a8614b640c2837bcdfe21b"),
];

fn badge((name, _, hash): &(&str, u64, &str)) -> Badge {
    Badge {
        name: (*name).into(),
        icon: format!("https://cdn.discordapp.com/badge-icons/{hash}.png"),
    }
}
pub fn real_badges(flags: u64) -> Vec<Badge> {
    KNOWN.iter().filter(|k| flags & k.1 != 0).map(badge).collect()
}

/// Badges visibles uniquement dans FaultCord : rien n'est envoyé à Discord.
#[derive(Default)]
pub struct FakeBadges {
    chosen: BTreeSet<String>,
    custom: Vec<Badge>,
    new_name: String,
    new_icon: String,
}

impl Plugin for FakeBadges {
    fn name(&self) -> &'static str {
        "FakeBadges"
    }
    fn description(&self) -> &'static str {
        "Ajoute les badges de ton choix à ton profil. Toi seul les vois."
    }
    fn default_enabled(&self) -> bool {
        true
    }
    fn badges(&self, user: Id, me: Id) -> Vec<Badge> {
        if user != me {
            return vec![];
        }
        KNOWN
            .iter()
            .filter(|k| self.chosen.contains(k.0))
            .map(badge)
            .chain(self.custom.iter().cloned())
            .collect()
    }
    fn has_settings(&self) -> bool {
        true
    }
    fn settings_ui(&mut self, ui: &mut Ui) -> bool {
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            for k in KNOWN {
                let on = self.chosen.contains(k.0);
                let icon = egui::Image::new(badge(k).icon).fit_to_exact_size(egui::vec2(18.0, 18.0));
                if ui.add(egui::Button::image_and_text(icon, k.0).selected(on)).clicked() {
                    if !self.chosen.remove(k.0) {
                        self.chosen.insert(k.0.into());
                    }
                    changed = true;
                }
            }
        });
        ui.add_space(8.0);
        ui.label("Badge personnalisé (nom et adresse https d'une image)");
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.new_name).hint_text("Nom").desired_width(130.0));
            ui.add(egui::TextEdit::singleline(&mut self.new_icon).hint_text("https://…").desired_width(260.0));
            let ok = !self.new_name.trim().is_empty() && self.new_icon.starts_with("https://");
            if ui.add_enabled(ok, egui::Button::new("Ajouter")).clicked() {
                self.custom.push(Badge {
                    name: std::mem::take(&mut self.new_name).trim().into(),
                    icon: std::mem::take(&mut self.new_icon),
                });
                changed = true;
            }
        });
        let mut remove = None;
        for (i, b) in self.custom.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.add(egui::Image::new(&b.icon).fit_to_exact_size(egui::vec2(18.0, 18.0)));
                ui.label(&b.name);
                if ui.small_button("Retirer").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            self.custom.remove(i);
            changed = true;
        }
        changed
    }
    fn load(&mut self, v: &Value) {
        self.chosen = list(&v["chosen"]).iter().map(text).collect();
        self.custom = list(&v["custom"])
            .iter()
            .map(|b| Badge { name: text(&b["name"]), icon: text(&b["icon"]) })
            .collect();
    }
    fn save(&self) -> Value {
        let custom: Vec<_> = self.custom.iter().map(|b| json!({"name": b.name, "icon": b.icon})).collect();
        json!({"chosen": self.chosen, "custom": custom})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_my_profile_changes_and_settings_survive() {
        let mut p = FakeBadges::default();
        p.load(&json!({"chosen": ["Nitro"], "custom": [{"name": "Moi", "icon": "https://x/y.png"}]}));
        let mut q = FakeBadges::default();
        q.load(&p.save());
        assert_eq!(q.badges(1, 1).len(), 2);
        assert!(q.badges(2, 1).is_empty());
        assert_eq!(real_badges(1 << 22)[0].name, "Développeur actif");
    }
}
