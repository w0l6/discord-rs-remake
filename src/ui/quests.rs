//! Page des quêtes : avancement, acceptation et récompenses.
use super::*;
use crate::{
    net::QuestOp,
    quests::{Quest, State},
};
use egui::vec2;

#[derive(Default)]
pub struct Quests {
    pub all: Option<Result<Vec<Quest>, String>>,
    pub loading: bool,
    busy: HashSet<Id>,
    codes: HashMap<Id, String>,
}

impl App {
    pub(super) fn load_quests(&mut self) {
        if self.demo {
            self.quests.all = Some(Ok(Quest::list(&demo::quests())));
        } else if !self.quests.loading {
            self.quests.loading = true;
            self.send(Cmd::Quests);
        }
    }
    pub(super) fn quest_op(&mut self, quest: Id, op: QuestOp) {
        if self.demo {
            let now = "2026-12-26T10:00:00Z";
            let claimed = (op != QuestOp::Accept).then_some(now);
            let v = serde_json::json!({"enrolled_at": now, "completed_at": claimed, "claimed_at": claimed});
            return self.quest_state(quest, &v);
        }
        if self.quests.busy.insert(quest) {
            self.send(Cmd::Quest(quest, op));
        }
    }
    pub(super) fn quest_done(&mut self, quest: Id, op: QuestOp, result: Result<serde_json::Value, String>) {
        self.quests.busy.remove(&quest);
        match (op, result) {
            (_, Err(e)) => self.fail(format!("Quête : {e}")),
            (QuestOp::Accept, Ok(v)) => self.quest_state(quest, &v),
            (QuestOp::Code, Ok(v)) => _ = self.quests.codes.insert(quest, text(&v["code"])),
            (QuestOp::Claim(_), Ok(v)) => {
                if let Some(e) = v["errors"][0]["message"].as_str() {
                    self.fail(format!("Récompense non obtenue : {e}"));
                } else {
                    self.say("Récompense récupérée !".into());
                }
                self.load_quests();
            }
        }
    }
    pub(super) fn quest_state(&mut self, quest: Id, v: &serde_json::Value) {
        if let Some(Ok(all)) = &mut self.quests.all {
            if let Some(q) = all.iter_mut().find(|q| q.id == quest) {
                q.state = State::parse(v);
            }
        }
    }

    pub(super) fn quests_page(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let frame = egui::Frame::new().fill(pal().main);
        egui::TopBottomPanel::top("titre-quetes").show_separator_line(false).exact_height(48.0).frame(frame).show(ctx, |ui| {
            let bar = ui.max_rect();
            ui.painter().hline(bar.x_range(), bar.bottom(), (1.0, pal().line));
            ui.horizontal_centered(|ui| {
                ui.add_space(16.0);
                ui.label(icon(ic::TROPHY, 18.0).color(pal().muted));
                ui.label(RichText::new("Quêtes").size(16.0).family(bold()).color(pal().strong));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(12.0);
                    if self.quests.loading {
                        ui.spinner();
                    } else if icon_button(ui, ic::REFRESH, pal().text, false, "Actualiser").clicked() {
                        actions.push(Action::LoadQuests);
                    }
                });
            });
        });
        egui::CentralPanel::default().frame(frame.inner_margin(egui::Margin::symmetric(20, 16))).show(ctx, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match &self.quests.all {
                None => {
                    ui.spinner();
                }
                Some(Err(e)) => {
                    ui.colored_label(RED, format!("Quêtes non chargées : {e}"));
                }
                Some(Ok(all)) => {
                    let note = "FaultCord ne mesure pas ton temps de jeu ni de visionnage : après avoir accepté une quête, \
                                fais-la avec l'application Discord. L'avancement s'affiche ici.";
                    ui.label(RichText::new(note).color(pal().muted));
                    ui.add_space(12.0);
                    if all.is_empty() {
                        ui.label("Aucune quête disponible pour ton compte en ce moment.");
                    }
                    let columns = ((ui.available_width() / 400.0) as usize).clamp(1, 3);
                    let gap = 14.0;
                    let width = ((ui.available_width() - gap * (columns - 1) as f32) / columns as f32).min(520.0);
                    for part in all.chunks(columns) {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            part.iter().for_each(|q| self.quest_card(ui, q, width, actions));
                        });
                        ui.add_space(gap);
                    }
                }
            });
        });
    }

    fn quest_card(&self, ui: &mut Ui, q: &Quest, width: f32, actions: &mut Vec<Action>) {
        let frame = egui::Frame::new().fill(pal().card).stroke((1.0, pal().line)).corner_radius(12);
        ui.allocate_ui_with_layout(vec2(width, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
            frame.show(ui, |ui| {
                ui.set_width(width - 2.0);
                let (top, _) = ui.allocate_exact_size(vec2(width - 2.0, 130.0), egui::Sense::hover());
                let radius = egui::CornerRadius { nw: 12, ne: 12, sw: 0, se: 0 };
                ui.painter().rect_filled(top, radius, rgb(q.color));
                if let Some(url) = &q.image {
                    cover(ui, url.clone(), top, radius);
                }
                egui::Frame::new().inner_margin(14).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    self.quest_body(ui, q, actions);
                });
            });
        });
    }

    fn quest_body(&self, ui: &mut Ui, q: &Quest, actions: &mut Vec<Action>) {
        ui.label(RichText::new(&q.name).size(17.0).family(bold()).color(pal().strong));
        ui.label(RichText::new(format!("{} — {}", q.game, q.publisher)).size(13.0).color(pal().muted));
        let rewards: Vec<&str> = q.rewards.iter().map(|r| r.1.as_str()).collect();
        ui.label(format!("Récompense : {}", rewards.join(", ")));
        if let Some(end) = q.expires {
            let end = end.with_timezone(&chrono::Local).format("%d/%m/%Y à %H:%M");
            ui.label(RichText::new(format!("Jusqu'au {end}")).size(13.0).color(pal().muted));
        }
        ui.add_space(6.0);
        if q.tasks.len() > 1 {
            let how = if q.any { "Une de ces tâches suffit :" } else { "Toutes ces tâches sont à faire :" };
            ui.label(RichText::new(how).size(13.0).color(pal().muted));
        }
        for t in &q.tasks {
            ui.label(t.describe());
            if !q.state.enrolled {
                continue;
            }
            let done = q.state.progress.iter().find(|p| p.0 == t.kind).map_or(0, |p| p.1);
            let part = done as f32 / t.target.max(1) as f32;
            // Avec plusieurs choix, la quête peut être finie par une autre tâche.
            let part = if q.state.completed && q.tasks.len() == 1 { 1.0 } else { part.min(1.0) };
            let bar = egui::ProgressBar::new(part).desired_height(8.0).fill(if part >= 1.0 { GREEN } else { ACCENT });
            ui.add(bar.desired_width(ui.available_width()));
        }
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            let busy = self.quests.busy.contains(&q.id);
            let mut act = |ui: &mut Ui, name: &str, op: QuestOp| {
                let b = egui::Button::new(RichText::new(name).color(Color32::WHITE)).fill(ACCENT);
                if ui.add_enabled(!busy, b).clicked() {
                    actions.push(Action::Quest(q.id, op));
                }
            };
            let s = &q.state;
            if s.claimed {
                ui.colored_label(GREEN, "Récompense récupérée");
                if let Some(code) = self.quests.codes.get(&q.id) {
                    ui.monospace(code);
                    if ui.button("Copier").clicked() {
                        ui.ctx().copy_text(code.clone());
                    }
                } else if q.rewards.iter().any(|r| r.0 == 1) {
                    act(ui, "Voir le code", QuestOp::Code);
                }
            } else if s.completed {
                // Un code dépend de la console choisie.
                if q.platforms.len() > 1 && !q.platforms.contains(&0) {
                    for p in &q.platforms {
                        act(ui, &format!("Récupérer ({})", platform(*p)), QuestOp::Claim(*p));
                    }
                } else {
                    let p = q.platforms.first().copied().filter(|_| !q.platforms.contains(&0));
                    act(ui, "Récupérer la récompense", QuestOp::Claim(p.unwrap_or(0)));
                }
            } else if s.enrolled {
                ui.colored_label(GREEN, "Acceptée");
            } else {
                act(ui, "Accepter la quête", QuestOp::Accept);
            }
            if !s.claimed {
                ui.hyperlink_to("Ouvrir dans Discord", format!("https://discord.com/quests/{}", q.id));
            }
            if busy {
                ui.spinner();
            }
        });
    }
}

fn platform(n: u64) -> &'static str {
    match n {
        1 => "Xbox",
        2 => "PlayStation",
        3 => "Switch",
        4 => "PC",
        _ => "toutes",
    }
}
