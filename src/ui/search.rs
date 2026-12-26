//! Recherche rapide (Ctrl+K) : conversations, amis, salons et serveurs.
use super::*;
use egui::{vec2, Key, Modifiers, Rect};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Target {
    Channel(Id),
    /// Ami sans conversation ouverte.
    User(Id),
    Guild(Id),
}
struct Hit {
    target: Target,
    name: String,
    detail: String,
}
#[derive(Default)]
pub struct Search {
    text: String,
    /// Texte auquel correspondent les résultats.
    done: Option<String>,
    hits: Vec<Hit>,
    at: usize,
    moved: bool,
}

/// Plus c'est petit, meilleure est la correspondance.
fn score(name: &str, query: &str) -> Option<u8> {
    let name = reactions::plain(name);
    let at = name.find(query)?;
    Some(match at {
        0 if name.len() == query.len() => 0,
        0 => 1,
        _ if !name[..at].ends_with(char::is_alphanumeric) => 2,
        _ => 3,
    })
}

/// Préfixes de Discord : `@` personnes, `#` salons, `!` vocaux, `*` serveurs.
fn find(s: &Store, text: &str) -> Vec<Hit> {
    let text = text.trim();
    let filter = text.chars().next().filter(|c| "@#!*".contains(*c));
    let query = reactions::plain(text.trim_start_matches(['@', '#', '!', '*']).trim());
    let wants = |kind: char| filter.is_none_or(|f| f == kind);
    // (note, ordre du type, priorité, résultat)
    let mut all: Vec<(u8, u8, std::cmp::Reverse<Id>, Hit)> = vec![];
    if wants('@') {
        for c in s.dms() {
            let user = c.recipients.first().filter(|_| c.kind == 1);
            let nick = user.and_then(|u| s.bonds.get(&u.id)).and_then(|b| b.1.as_deref());
            let names = [Some(c.name.as_str()), user.map(|u| u.username.as_str()), nick];
            let Some(n) = names.into_iter().flatten().filter_map(|n| score(n, &query)).min() else { continue };
            let detail = user.map_or("Groupe".into(), |u| u.username.clone());
            let recent = c.last_message.max(c.id);
            let boost = if s.unread.contains(&c.id) { u64::MAX / 2 } else { 0 };
            let hit = Hit { target: Target::Channel(c.id), name: nick.unwrap_or(&c.name).into(), detail };
            all.push((n, 0, std::cmp::Reverse(recent / 2 + boost), hit));
        }
        for (u, name) in s.bonded(Bond::Friend).into_iter().filter(|(u, _)| s.dm_with(u.id).is_none()) {
            let Some(n) = [name, &u.username].into_iter().filter_map(|n| score(n, &query)).min() else { continue };
            let hit = Hit { target: Target::User(u.id), name: name.into(), detail: u.username.clone() };
            all.push((n, 1, std::cmp::Reverse(0), hit));
        }
    }
    // Sans texte, seules les conversations récentes sont utiles.
    if !query.is_empty() || filter.is_some() {
        for c in s.channels.values().filter(|c| c.guild != 0) {
            if !(c.is_text() && wants('#') || c.is_voice() && wants('!')) {
                continue;
            }
            let Some(n) = score(&c.name, &query).filter(|_| s.can_view(c)) else { continue };
            let guild = s.guilds.get(&c.guild).map_or("", |g| &g.name);
            let detail = if c.is_voice() { format!("{guild} — entre dans le vocal") } else { guild.into() };
            let hit = Hit { target: Target::Channel(c.id), name: c.name.clone(), detail };
            all.push((n, if c.is_voice() { 3 } else { 2 }, std::cmp::Reverse(c.last_message), hit));
        }
        for g in s.guilds.values().filter(|_| wants('*')) {
            let Some(n) = score(&g.name, &query) else { continue };
            let hit = Hit { target: Target::Guild(g.id), name: g.name.clone(), detail: "Serveur".into() };
            all.push((n, 1, std::cmp::Reverse(g.id), hit));
        }
    }
    all.sort_by_key(|a| (a.0, a.1, a.2));
    all.into_iter().take(40).map(|a| a.3).collect()
}

impl App {
    /// À appeler avant tout affichage : un champ de texte absorberait ces touches.
    pub(super) fn search_keys(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::K)) {
            self.find = if self.find.is_some() { None } else { Some(Search::default()) };
        }
        let Some(f) = &mut self.find else { return };
        let key = |k| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        let (esc, enter, down, up) = (key(Key::Escape), key(Key::Enter), key(Key::ArrowDown), key(Key::ArrowUp));
        if !f.hits.is_empty() && (down || up) {
            let n = f.hits.len();
            f.at = (f.at + if down { 1 } else { n - 1 }) % n;
            f.moved = true;
        }
        if enter {
            // Le texte a pu changer depuis la dernière image.
            if f.done.as_ref() != Some(&f.text) {
                f.hits = find(&self.store, &f.text);
                f.at = 0;
            }
            if let Some(h) = f.hits.get(f.at) {
                actions.push(Action::Go(h.target));
            }
        }
        if esc {
            self.find = None;
        }
    }

    pub(super) fn search_window(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some(mut f) = self.find.take() else { return };
        let screen = ctx.screen_rect();
        let shade = egui::Area::new("voile-recherche".into()).order(egui::Order::Foreground).fixed_pos(screen.min);
        let outside = shade.show(ctx, |ui| {
            let (rect, r) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
            ui.painter().rect_filled(rect, 0.0, Color32::from_black_alpha(150));
            r.clicked()
        });
        let width = 560.0f32.min(screen.width() - 32.0);
        let at = egui::pos2(screen.center().x - width / 2.0, screen.top() + screen.height() * 0.14);
        let area = egui::Area::new("recherche".into()).order(egui::Order::Foreground).fixed_pos(at);
        let area = area.show(ctx, |ui| {
            egui::Frame::new().fill(pal().card).stroke((1.0, pal().line)).corner_radius(12).inner_margin(14).show(ui, |ui| {
                ui.set_width(width - 28.0);
                let field = egui::TextEdit::singleline(&mut f.text)
                    .hint_text("Où veux-tu aller ?")
                    .font(egui::FontId::proportional(19.0))
                    .desired_width(f32::INFINITY)
                    .margin(12);
                ui.add(field).request_focus();
                if f.done.as_ref() != Some(&f.text) {
                    f.hits = find(&self.store, &f.text);
                    f.done = Some(f.text.clone());
                    (f.at, f.moved) = (0, true);
                }
                ui.add_space(8.0);
                let height = (screen.height() * 0.5).min(420.0);
                egui::ScrollArea::vertical().max_height(height).min_scrolled_height(height).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    if f.hits.is_empty() {
                        ui.label(RichText::new("Rien ne correspond.").color(pal().muted));
                    }
                    let moving = ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO);
                    for (i, h) in f.hits.iter().enumerate() {
                        let (rect, r) = row(ui, 40.0, f.at == i, &h.name);
                        if f.at == i && f.moved {
                            r.scroll_to_me(None);
                        }
                        // La souris immobile ne doit pas reprendre la main sur les flèches.
                        if r.hovered() && moving {
                            f.at = i;
                        }
                        if ui.is_rect_visible(rect) {
                            self.hit(ui, rect, h);
                        }
                        if r.clicked() {
                            actions.push(Action::Go(h.target));
                        }
                    }
                    f.moved = false;
                });
                ui.add_space(6.0);
                let help = "↑ ↓ pour choisir, Entrée pour ouvrir.   @ personnes   # salons   ! vocaux   * serveurs";
                ui.label(RichText::new(help).size(12.0).color(pal().muted));
            });
        });
        ctx.move_to_top(area.response.layer_id);
        if !outside.inner {
            self.find = Some(f);
        }
    }

    fn hit(&self, ui: &mut Ui, rect: Rect, h: &Hit) {
        let face = Rect::from_center_size(rect.left_center() + vec2(22.0, 0.0), vec2(26.0, 26.0));
        let symbol = |s| paint_icon(ui.painter(), face.center(), s, 16.0, pal().muted);
        let mut unread = false;
        match h.target {
            Target::User(u) => {
                if let Some(u) = self.store.users.get(&u) {
                    paint_avatar(ui, face, u);
                }
            }
            Target::Guild(g) => {
                if let Some(g) = self.store.guilds.get(&g) {
                    sidebar::guild_icon(ui, face, g, false);
                }
            }
            Target::Channel(c) => {
                unread = self.store.unread.contains(&c);
                match self.store.channels.get(&c) {
                    Some(c) if c.is_voice() => symbol(ic::SPEAKER),
                    Some(c) if c.guild == 0 => match c.recipients.first().filter(|_| c.kind == 1) {
                        Some(u) => paint_avatar(ui, face, u),
                        None => symbol(ic::PEOPLE),
                    },
                    _ => {
                        let font = egui::FontId::proportional(20.0);
                        ui.painter().text(face.center(), egui::Align2::CENTER_CENTER, "#", font, pal().muted);
                    }
                }
            }
        }
        let half = (rect.width() - 60.0) * 0.6;
        let g = line(ui, &h.name, 15.0, unread, pal().strong, half);
        let used = g.size().x + 10.0;
        put_line(ui.painter(), rect.left() + 44.0, rect.center().y, g);
        let detail = line(ui, &h.detail, 12.5, false, pal().muted, rect.width() - 56.0 - used);
        put_line(ui.painter(), rect.left() + 44.0 + used, rect.center().y + 1.0, detail);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_places_and_people() {
        let (mut s, p) = (Store::default(), Plugins::new(None));
        s.handle("READY", &demo::ready(), &p);
        let names = |q: &str| -> Vec<String> { find(&s, q).into_iter().map(|h| h.name).collect() };
        // Sans texte : le non-lu puis les conversations récentes, amis sans conversation ensuite.
        assert_eq!(names("")[..3], ["Tomtom", "Léa", "Week-end"]);
        assert_eq!(names("lea"), ["Léa", "Week-end"][..1]);
        assert_eq!(names("general"), ["général"]);
        assert_eq!(names("#rust"), ["rust"]);
        assert_eq!(names("!"), ["Vocal"]);
        assert_eq!(names("joueurs"), ["Les Joueurs"]);
        assert_eq!(find(&s, "nina")[0].target, Target::User(6001 << 22));
        assert!(names("moderation").is_empty(), "un salon interdit ne doit pas apparaître");
        assert!(names("@rust").is_empty() && names("spam").is_empty());
    }
}
