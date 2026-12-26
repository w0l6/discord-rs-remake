//! Réactions sous les messages, et choix d'un emoji.
use super::*;
use egui::vec2;

pub struct Picker {
    channel: Id,
    message: Id,
    at: egui::Pos2,
    search: String,
}
impl Picker {
    pub fn new(channel: Id, message: Id, at: egui::Pos2) -> Self {
        Self { channel, message, at, search: String::new() }
    }
}

#[rustfmt::skip]
const COMMON: [(&str, &str); 72] = [
    ("👍", "pouce oui"), ("👎", "pouce non"), ("❤️", "coeur amour"), ("😂", "rire pleure mdr"), ("🤣", "rire mdr"), ("😭", "pleure triste"),
    ("😮", "surpris oh"), ("😢", "triste larme"), ("😡", "colere rouge"), ("🔥", "feu"), ("🎉", "fete"), ("👀", "yeux regarde"),
    ("😀", "sourire content"), ("😄", "sourire content"), ("😅", "sueur gene"), ("😊", "content timide"), ("😉", "clin oeil"), ("😍", "amour yeux coeur"),
    ("🥰", "amour coeur"), ("😘", "bisou"), ("😎", "cool lunettes"), ("🤓", "intello lunettes"), ("🤔", "reflechit pense"), ("🤨", "sourcil doute"),
    ("😐", "neutre"), ("😏", "sourire coin"), ("🙄", "yeux ciel"), ("😬", "grimace"), ("😴", "dort sommeil"), ("🥱", "baille sommeil"),
    ("🤯", "tete explose"), ("🥳", "fete anniversaire"), ("😱", "peur cri"), ("🥶", "froid"), ("🥵", "chaud"), ("🤢", "malade degout"),
    ("🤡", "clown"), ("💀", "mort crane"), ("👻", "fantome"), ("🤖", "robot"), ("💩", "caca"), ("🫡", "salut militaire"),
    ("👋", "salut main coucou"), ("👏", "bravo applaudir"), ("🙏", "merci prie"), ("🤝", "accord main"), ("💪", "muscle force"), ("👌", "ok parfait"),
    ("✌️", "paix victoire"), ("🤞", "croise chance"), ("🫶", "coeur mains"), ("🖕", "doigt"), ("💯", "cent"), ("✅", "oui valide"),
    ("❌", "non croix"), ("❓", "question"), ("❗", "attention"), ("⭐", "etoile"), ("✨", "brille etoiles"), ("⚡", "eclair"),
    ("🚀", "fusee"), ("🏆", "trophee gagne"), ("🎮", "jeu manette"), ("🎵", "musique"), ("🍕", "pizza"), ("🍻", "biere sante"),
    ("☕", "cafe"), ("🐱", "chat"), ("🐶", "chien"), ("🦀", "crabe rust"), ("💔", "coeur brise"), ("💜", "coeur violet"),
];

/// Minuscules sans accents, pour chercher « fete » comme « fête ».
pub fn plain(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'à' | 'â' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' => 'i',
            'ô' => 'o',
            'ù' | 'û' => 'u',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

impl App {
    pub(super) fn can_react(&self, m: &Message) -> bool {
        !m.deleted && self.store.channels.get(&m.channel).is_some_and(|c| self.store.can_react(c))
    }

    pub(super) fn reactions(&self, ui: &mut Ui, m: &Message, actions: &mut Vec<Action>) {
        if m.reactions.is_empty() {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            for r in &m.reactions {
                let color = if r.me { pal().strong } else { pal().muted };
                let n = line(ui, &r.count.to_string(), 13.0, true, color, 80.0);
                let (rect, hit) = ui.allocate_exact_size(vec2(n.size().x + 38.0, 26.0), egui::Sense::click());
                let (fill, edge) =
                    if r.me { (ACCENT.gamma_multiply(0.25), ACCENT) } else { (pal().card, pal().line) };
                let edge = if hit.hovered() { pal().muted } else { edge };
                ui.painter().rect(rect, 8.0, fill, (1.0, edge), egui::StrokeKind::Inside);
                let face = egui::Rect::from_center_size(rect.left_center() + vec2(17.0, 0.0), vec2(17.0, 17.0));
                egui::Image::new(r.emoji.url()).show_loading_spinner(false).paint_at(ui, face);
                put_line(ui.painter(), rect.left() + 30.0, rect.center().y, n);
                let name = if r.emoji.id == 0 { r.emoji.name.clone() } else { format!(":{}:", r.emoji.name) };
                let hit = hit.on_hover_text(name).on_hover_cursor(egui::CursorIcon::PointingHand);
                if hit.clicked() && !m.deleted {
                    actions.push(Action::React(m.id, r.emoji.clone(), !r.me));
                }
            }
            if self.can_react(m) {
                let (rect, hit) = ui.allocate_exact_size(vec2(32.0, 26.0), egui::Sense::click());
                if hit.hovered() {
                    ui.painter().rect_filled(rect, 8.0, pal().select);
                }
                paint_icon(ui.painter(), rect.center(), ic::SMILE, 15.0, pal().muted);
                let hit = hit.on_hover_text("Ajouter une réaction").on_hover_cursor(egui::CursorIcon::PointingHand);
                if hit.clicked() {
                    actions.push(Action::PickEmoji(m.id, rect.right_top()));
                }
            }
        });
    }

    pub(super) fn emoji_window(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some(mut p) = self.emoji_pick.take() else { return };
        // Le message a pu disparaître, ou l'on a changé de salon.
        let Some(m) = self.store.messages.get(&p.channel).and_then(|c| c.get(&p.message)) else { return };
        if self.store.open != p.channel || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            return;
        }
        let guild = self.store.channels.get(&p.channel).and_then(|c| self.store.guilds.get(&c.guild));
        let mut chosen = None;
        let size = vec2(344.0, 360.0);
        let screen = ctx.screen_rect().shrink(8.0);
        let x = (p.at.x - size.x - 24.0).clamp(screen.left(), (screen.right() - size.x).max(screen.left()));
        let y = p.at.y.clamp(screen.top(), (screen.bottom() - size.y).max(screen.top()));
        let area = egui::Area::new("emojis".into()).order(egui::Order::Foreground).fixed_pos(egui::pos2(x, y)).show(ctx, |ui| {
            egui::Frame::new().fill(pal().card).stroke((1.0, pal().line)).corner_radius(10).inner_margin(12).show(ui, |ui| {
                ui.set_width(size.x - 24.0);
                let hint = egui::TextEdit::singleline(&mut p.search).hint_text("Rechercher un emoji");
                let field = ui.add(hint.desired_width(f32::INFINITY).margin(8));
                if p.search.is_empty() && ui.memory(|m| m.focused().is_none_or(|f| f != field.id)) {
                    field.request_focus();
                }
                ui.add_space(6.0);
                egui::ScrollArea::vertical().max_height(size.y - 80.0).min_scrolled_height(size.y - 80.0).show(ui, |ui| {
                    let query = plain(p.search.trim());
                    let common: Vec<Emoji> =
                        COMMON.iter().filter(|e| e.1.contains(&query)).map(|e| Emoji::unicode(e.0)).collect();
                    let own: Vec<Emoji> = guild
                        .map(|g| g.emojis.iter().filter(|e| plain(&e.name).contains(&query)).cloned().collect())
                        .unwrap_or_default();
                    if common.is_empty() && own.is_empty() {
                        ui.label(RichText::new("Aucun emoji trouvé.").color(pal().muted));
                    }
                    grid(ui, "Courants", &common, &mut chosen);
                    grid(ui, guild.map_or("", |g| &g.name), &own, &mut chosen);
                });
            });
        });
        if let Some(e) = chosen {
            // Rechoisir une réaction déjà mise ne doit rien changer.
            if !m.reactions.iter().any(|r| r.me && r.emoji == e) {
                actions.push(Action::React(p.message, e, true));
            }
        } else if !area.response.clicked_elsewhere() {
            self.emoji_pick = Some(p);
        }
    }
}

fn grid(ui: &mut Ui, title: &str, all: &[Emoji], chosen: &mut Option<Emoji>) {
    if all.is_empty() {
        return;
    }
    ui.label(RichText::new(title).size(12.5).family(bold()).color(pal().muted));
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    for part in all.chunks(8) {
        ui.horizontal(|ui| {
            for e in part {
                let (rect, r) = ui.allocate_exact_size(vec2(38.0, 38.0), egui::Sense::click());
                // Hors de vue, l'image n'est pas téléchargée.
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                if r.hovered() {
                    ui.painter().rect_filled(rect, 6.0, pal().select);
                }
                egui::Image::new(e.url()).show_loading_spinner(false).paint_at(ui, rect.shrink(6.0));
                let tip = if e.id == 0 { e.name.clone() } else { format!(":{}:", e.name) };
                if r.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    *chosen = Some(e.clone());
                }
            }
        });
    }
    ui.add_space(8.0);
}
