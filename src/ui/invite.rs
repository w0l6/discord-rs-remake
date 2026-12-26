//! Invitations et liens Discord ouverts dans l'application.
use super::*;
use egui::{vec2, Rect};

#[derive(Clone, Default, Debug)]
pub struct Invite {
    /// Serveur visé ; vide pour un groupe ou une invitation d'ami.
    guild: Guild,
    name: String,
    about: String,
    inviter: String,
    members: u64,
    online: u64,
}
impl Invite {
    pub fn parse(v: &serde_json::Value) -> Self {
        let (g, by) = (&v["guild"], User::parse(&v["inviter"]));
        let place = [&g["name"], &v["channel"]["name"]].into_iter().map(text).find(|n| !n.is_empty());
        let name = place.unwrap_or_else(|| by.display().to_owned());
        Self {
            guild: Guild { id: id(&g["id"]), name: name.clone(), icon: g["icon"].as_str().map(Into::into), ..Default::default() },
            name,
            about: text(&g["description"]),
            inviter: by.display().to_owned(),
            members: v["approximate_member_count"].as_u64().unwrap_or(0),
            online: v["approximate_presence_count"].as_u64().unwrap_or(0),
        }
    }
}
#[derive(Default)]
pub struct Invites {
    /// `None` : en cours de chargement.
    known: HashMap<String, Option<Result<Invite, String>>>,
    /// Invitation ouverte en grand, avec l'erreur éventuelle.
    open: Option<(String, Option<String>)>,
    busy: Option<String>,
    /// Serveur à afficher dès que Discord nous y aura mis.
    joining: Id,
}

fn code_at(s: &str) -> &str {
    let end = s.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_')).unwrap_or(s.len());
    &s[..end]
}
/// Codes d'invitation cités dans un message, trois au plus.
pub fn codes(src: &str) -> Vec<&str> {
    let mut out: Vec<(usize, &str)> = vec![];
    for host in ["discord.gg/", "discord.com/invite/", "discordapp.com/invite/"] {
        for (at, _) in src.match_indices(host) {
            // « pasdiscord.gg » n'est pas Discord.
            let glued = src[..at].ends_with(|c: char| c.is_alphanumeric() || c == '-' || c == '_');
            let code = code_at(&src[at + host.len()..]);
            if !glued && !code.is_empty() && out.iter().all(|o| o.1 != code) {
                out.push((at, code));
            }
        }
    }
    out.sort();
    out.into_iter().take(3).map(|o| o.1).collect()
}

#[derive(Debug, PartialEq)]
enum Link {
    Invite(String),
    Channel(Id),
}
/// Lien Discord que l'application sait ouvrir elle-même.
fn inside(url: &str) -> Option<Link> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let (host, path) = rest.split_once('/')?;
    let host = host.strip_prefix("www.").unwrap_or(host).to_ascii_lowercase();
    let main = matches!(host.as_str(), "discord.com" | "discordapp.com" | "ptb.discord.com" | "canary.discord.com");
    if let Some(path) = path.strip_prefix("invite/").filter(|_| main).or((host == "discord.gg").then_some(path)) {
        return Some(code_at(path)).filter(|c| !c.is_empty()).map(|c| Link::Invite(c.into()));
    }
    let mut parts = path.strip_prefix("channels/").filter(|_| main)?.split(['/', '?', '#']);
    parts.next()?;
    parts.next()?.parse().ok().map(Link::Channel)
}

impl App {
    /// Garde dans l'application les liens Discord cliqués pendant cette image.
    pub(super) fn catch_links(&mut self, ctx: &egui::Context) {
        let mut caught = None;
        let known = |c: &Id| self.store.channels.contains_key(c);
        ctx.output_mut(|o| {
            o.commands.retain(|c| {
                let egui::OutputCommand::OpenUrl(u) = c else { return true };
                match inside(&u.url) {
                    // Salon d'un serveur où l'on n'est pas : le navigateur l'expliquera.
                    Some(Link::Channel(c)) if !known(&c) => true,
                    Some(l) => {
                        caught = Some(l);
                        false
                    }
                    None => true,
                }
            })
        });
        match caught {
            Some(Link::Channel(c)) => self.go(search::Target::Channel(c)),
            Some(Link::Invite(code)) => {
                self.load_invite(&code);
                self.invites.open = Some((code, None));
            }
            None => {}
        }
    }

    pub(super) fn load_invite(&mut self, code: &str) {
        if self.invites.known.contains_key(code) {
            return;
        }
        let demo = self.demo.then(|| Ok(Invite::parse(&demo::invite())));
        self.invites.known.insert(code.into(), demo);
        self.send(Cmd::Invite(code.into()));
    }
    pub(super) fn invite_loaded(&mut self, code: String, r: Result<serde_json::Value, String>) {
        let r = r.map(|v| Invite::parse(&v));
        self.invites.known.insert(code, Some(r));
    }
    pub(super) fn join(&mut self, code: String) {
        if self.demo {
            return self.say("Mode démo : le serveur n'est pas rejoint.".into());
        }
        if self.invites.busy.is_none() {
            self.invites.busy = Some(code.clone());
            self.send(Cmd::Join(code));
        }
    }
    pub(super) fn joined(&mut self, code: String, r: Result<serde_json::Value, String>) {
        self.invites.busy = None;
        match r {
            Err(e) => self.invites.open = Some((code, Some(e))),
            Ok(v) => {
                self.invites.open = None;
                let i = Invite::parse(&v);
                if v["show_verification_form"].as_bool() == Some(true) {
                    self.say(format!("{} rejoint. Pour y écrire, accepte d'abord ses règles dans l'application Discord.", i.name));
                } else {
                    self.say(format!("{} rejoint !", i.name));
                }
                self.invites.joining = i.guild.id;
                self.finish_join();
            }
        }
    }
    /// Affiche le serveur rejoint ; Discord l'envoie parfois après sa réponse.
    pub(super) fn finish_join(&mut self) {
        let g = self.invites.joining;
        if g != 0 && self.store.guilds.contains_key(&g) {
            self.invites.joining = 0;
            self.go(search::Target::Guild(g));
        }
    }

    /// Cartes des invitations d'un message.
    pub(super) fn invite_cards(&self, ui: &mut Ui, content: &str, actions: &mut Vec<Action>) {
        for code in codes(content) {
            ui.add_space(4.0);
            egui::Frame::new().fill(pal().card).stroke((1.0, pal().line)).corner_radius(8).inner_margin(12).show(ui, |ui| {
                ui.set_width(400.0f32.min(ui.available_width()));
                self.invite_body(ui, code, actions);
            });
        }
    }

    fn invite_body(&self, ui: &mut Ui, code: &str, actions: &mut Vec<Action>) {
        let width = ui.available_width();
        // Hauteur fixe : les messages ne sautent pas quand la carte se remplit.
        let (rect, r) = ui.allocate_exact_size(vec2(width, 50.0), egui::Sense::hover());
        if !ui.is_rect_visible(rect) {
            return;
        }
        let say = |ui: &Ui, s: &str| {
            put_line(ui.painter(), rect.left(), rect.center().y, line(ui, s, 14.0, false, pal().muted, width));
        };
        let i = match self.invites.known.get(code) {
            None => {
                actions.push(Action::LoadInvite(code.into()));
                return say(ui, "Chargement de l'invitation…");
            }
            Some(None) => return say(ui, "Chargement de l'invitation…"),
            Some(Some(Err(_))) => return say(ui, "Invitation invalide ou expirée."),
            Some(Some(Ok(i))) => i,
        };
        let face = Rect::from_min_size(rect.min, vec2(50.0, 50.0));
        sidebar::guild_icon(ui, face, &i.guild, false);
        let inside = self.store.guilds.contains_key(&i.guild.id);
        let button = Rect::from_center_size(rect.right_center() - vec2(50.0, 0.0), vec2(100.0, 34.0));
        let (x, w) = (face.right() + 12.0, button.left() - face.right() - 24.0);
        put_line(ui.painter(), x, rect.top() + 14.0, line(ui, &i.name, 16.0, true, pal().strong, w));
        let detail = if i.guild.id == 0 {
            format!("Invitation de {}", i.inviter)
        } else {
            format!("{} en ligne, {} membres", thousands(i.online), thousands(i.members))
        };
        put_line(ui.painter(), x, rect.top() + 36.0, line(ui, &detail, 13.0, false, pal().muted, w));
        let label = RichText::new(if inside { "Ouvrir" } else { "Rejoindre" }).color(Color32::WHITE);
        let busy = self.invites.busy.as_deref() == Some(code);
        let b = egui::Button::new(label).fill(if inside { ACCENT } else { Color32::from_rgb(0x24, 0x80, 0x46) });
        if busy {
            ui.put(button, egui::Spinner::new());
        } else if ui.put(button, b).clicked() {
            actions.push(if inside { Action::Go(search::Target::Guild(i.guild.id)) } else { Action::Join(code.into()) });
        }
        if !i.about.is_empty() {
            r.on_hover_text(&i.about);
        }
    }

    pub(super) fn invite_window(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some((code, error)) = self.invites.open.clone() else { return };
        let modal = egui::Modal::new("invitation".into())
            .frame(egui::Frame::new().fill(pal().card).stroke((1.0, pal().line)).corner_radius(12).inner_margin(20));
        let r = modal.show(ctx, |ui| {
            ui.set_width(400.0);
            ui.label(RichText::new("Invitation Discord").size(18.0).family(bold()).color(pal().strong));
            ui.add_space(12.0);
            self.invite_body(ui, &code, actions);
            if let Some(Some(Ok(i))) = self.invites.known.get(&code) {
                if !i.about.is_empty() {
                    ui.add_space(8.0);
                    ui.label(RichText::new(&i.about).size(13.5).color(pal().muted));
                }
                if i.guild.id != 0 && !i.inviter.is_empty() {
                    ui.add_space(6.0);
                    ui.label(RichText::new(format!("Lien créé par {}", i.inviter)).size(13.0).color(pal().muted));
                }
            }
            if let Some(e) = &error {
                ui.add_space(10.0);
                ui.colored_label(RED, format!("Serveur non rejoint : {e}"));
            }
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                // Dessinée après `catch_links` : ce lien part bien dans le navigateur.
                if ui.button("Ouvrir dans le navigateur").clicked() {
                    ctx.open_url(egui::OpenUrl::new_tab(format!("https://discord.com/invite/{code}")));
                }
                ui.button("Fermer").clicked()
            })
            .inner
        });
        if r.inner || r.should_close() {
            self.invites.open = None;
        }
    }
}

/// « 12 345 »
fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push('\u{A0}');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invites_are_found() {
        let src = "viens https://discord.gg/abc-12! ou discord.com/invite/XyZ, https://discord.gg/abc-12 pasdiscord.gg/non";
        assert_eq!(codes(src), ["abc-12", "XyZ"]);
        assert!(codes("discord.gg/ rien").is_empty());
    }

    #[test]
    fn only_discord_links_stay_inside() {
        let invite = |c: &str| Some(Link::Invite(c.into()));
        assert_eq!(inside("https://discord.gg/abc?event=1"), invite("abc"));
        assert_eq!(inside("https://www.discord.com/invite/abc"), invite("abc"));
        assert_eq!(inside("https://discord.com/channels/12/34/56"), Some(Link::Channel(34)));
        assert_eq!(inside("https://discord.com/channels/@me/34"), Some(Link::Channel(34)));
        for other in ["https://discord.com/quests/1", "https://faux-discord.gg/abc", "https://a.fr/discord.gg/abc", "https://discord.gg.a.fr/x"] {
            assert_eq!(inside(other), None, "{other}");
        }
        assert_eq!(thousands(1234567), "1\u{A0}234\u{A0}567");
    }
}
