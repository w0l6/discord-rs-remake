//! Sous-ensemble du Markdown de Discord.
use eframe::egui::{self, Color32, RichText, Ui};

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Style {
    bold: bool,
    italic: bool,
    strike: bool,
}
#[derive(Debug, PartialEq)]
pub enum Seg {
    Text(String, Style),
    Code(String),
    Block(String),
    Link(String),
    User(u64),
    Channel(u64),
    Role,
    Emoji(String, String),
    Newline,
}

pub fn parse(src: &str) -> Vec<Seg> {
    let (mut out, mut buf, mut st, mut s) = (vec![], String::new(), Style::default(), src);
    fn flush(buf: &mut String, st: Style, out: &mut Vec<Seg>) {
        if !buf.is_empty() {
            out.push(Seg::Text(std::mem::take(buf), st));
        }
    }
    while let Some(c) = s.chars().next() {
        if let Some((seg, len)) = special(s) {
            flush(&mut buf, st, &mut out);
            out.push(seg);
            s = &s[len..];
            continue;
        }
        // Un marqueur ouvrant ne compte que s'il est refermé plus loin.
        let marker = ["**", "~~", "*"].into_iter().find(|m| {
            let open = match *m {
                "**" => st.bold,
                "~~" => st.strike,
                _ => st.italic,
            };
            s.starts_with(m) && (open || s[m.len()..].find(m).is_some_and(|i| i > 0))
        });
        if let Some(m) = marker {
            flush(&mut buf, st, &mut out);
            match m {
                "**" => st.bold ^= true,
                "~~" => st.strike ^= true,
                _ => st.italic ^= true,
            }
            s = &s[m.len()..];
            continue;
        }
        buf.push(c);
        s = &s[c.len_utf8()..];
    }
    flush(&mut buf, st, &mut out);
    out
}

/// Élément autonome au début de `s`, avec sa longueur en octets.
fn special(s: &str) -> Option<(Seg, usize)> {
    if s.starts_with('\n') {
        return Some((Seg::Newline, 1));
    }
    if let Some(r) = s.strip_prefix("```") {
        let end = r.find("```")?;
        let body = &r[..end];
        // Première ligne sans espace = nom du langage.
        let body = match body.split_once('\n') {
            Some((lang, rest)) if !lang.contains(' ') => rest,
            _ => body,
        };
        return Some((Seg::Block(body.trim_end().to_owned()), end + 6));
    }
    if let Some(r) = s.strip_prefix('`') {
        let end = r.find('`').filter(|e| *e > 0)?;
        return Some((Seg::Code(r[..end].to_owned()), end + 2));
    }
    if s.starts_with("https://") || s.starts_with("http://") {
        let end = s.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>')).unwrap_or(s.len());
        let link = s[..end].trim_end_matches(['.', ',', ')', '*', '!', ';']);
        return Some((Seg::Link(link.to_owned()), link.len()));
    }
    let r = s.strip_prefix('<')?;
    let end = r.find('>')?;
    let (tag, len) = (&r[..end], end + 2);
    let seg = if let Some(i) = tag.strip_prefix("@&") {
        i.parse::<u64>().ok()?;
        Seg::Role
    } else if let Some(i) = tag.strip_prefix('@') {
        Seg::User(i.trim_start_matches('!').parse().ok()?)
    } else if let Some(i) = tag.strip_prefix('#') {
        Seg::Channel(i.parse().ok()?)
    } else {
        let mut p = tag.trim_start_matches('a').strip_prefix(':')?.split(':');
        let (name, id) = (p.next()?, p.next()?.parse::<u64>().ok()?);
        Seg::Emoji(name.into(), format!("https://cdn.discordapp.com/emojis/{id}.png?size=48"))
    };
    Some((seg, len))
}

/// `name` traduit une mention en texte ; `tint` force la couleur (message supprimé).
pub fn show(ui: &mut Ui, src: &str, tint: Option<Color32>, name: impl Fn(&Seg) -> String) {
    let color = tint.unwrap_or(super::pal().text);
    // Un message fait seulement d'emojis les montre en grand, comme Discord.
    let segs = parse(src);
    let only = |s: &Seg| matches!(s, Seg::Emoji(..) | Seg::Newline) || matches!(s, Seg::Text(t, _) if t.trim().is_empty());
    let side = if segs.iter().all(only) { 44.0 } else { 21.0 };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(0.0, 3.0);
        for seg in segs {
            match &seg {
                Seg::Text(t, st) => {
                    let mut r = RichText::new(t).color(color);
                    if st.bold {
                        r = r.family(super::bold());
                    }
                    if st.italic {
                        r = r.italics();
                    }
                    if st.strike {
                        r = r.strikethrough();
                    }
                    ui.label(r);
                }
                Seg::Code(t) => {
                    ui.label(RichText::new(t).monospace().color(color).background_color(super::pal().field));
                }
                Seg::Block(t) => {
                    ui.end_row();
                    egui::Frame::new().fill(super::pal().field).corner_radius(4).inner_margin(8).show(ui, |ui| {
                        ui.label(RichText::new(t).monospace().color(color));
                    });
                    ui.end_row();
                }
                Seg::Link(u) => {
                    ui.hyperlink(u);
                }
                Seg::Emoji(n, url) => {
                    ui.add(egui::Image::new(url).fit_to_exact_size(egui::vec2(side, side)))
                        .on_hover_text(format!(":{n}:"));
                }
                Seg::User(_) | Seg::Channel(_) | Seg::Role => {
                    ui.label(
                        RichText::new(name(&seg))
                            .color(if super::pal().light { super::rgb(0x4752c4) } else { super::rgb(0xc9cdfb) })
                            .background_color(super::ACCENT.gamma_multiply(0.25)),
                    );
                }
                Seg::Newline => ui.end_row(),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_discord_syntax() {
        let b = Style { bold: true, ..Default::default() };
        let n = Style::default();
        assert_eq!(
            parse("a **b** <@12> `x*y`\nhttps://a.fr/x."),
            vec![
                Seg::Text("a ".into(), n),
                Seg::Text("b".into(), b),
                Seg::Text(" ".into(), n),
                Seg::User(12),
                Seg::Text(" ".into(), n),
                Seg::Code("x*y".into()),
                Seg::Newline,
                Seg::Link("https://a.fr/x".into()),
                Seg::Text(".".into(), n),
            ]
        );
        assert_eq!(parse("2 * 3 é <b> ``"), vec![Seg::Text("2 * 3 é <b> ``".into(), n)]);
        assert_eq!(parse("```rs\nfn a\n```"), vec![Seg::Block("fn a".into())]);
    }
}
