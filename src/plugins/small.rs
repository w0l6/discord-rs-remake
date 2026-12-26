//! Extensions qui tiennent en quelques lignes.
use super::{Outgoing, Plugin};
use crate::model::User;
use reqwest::Url;

pub struct ShowHiddenChannels;
impl Plugin for ShowHiddenChannels {
    fn name(&self) -> &'static str {
        "ShowHiddenChannels"
    }
    fn description(&self) -> &'static str {
        "Affiche les salons auxquels tu n'as pas accès, avec un cadenas. Leurs messages restent illisibles : Discord ne les envoie pas."
    }
    fn default_enabled(&self) -> bool {
        true
    }
    fn show_hidden_channels(&self) -> bool {
        true
    }
}

pub struct SilentTyping;
impl Plugin for SilentTyping {
    fn name(&self) -> &'static str {
        "SilentTyping"
    }
    fn description(&self) -> &'static str {
        "Les autres ne voient plus que tu es en train d'écrire."
    }
    fn block_typing(&self) -> bool {
        true
    }
}

pub struct NoReplyMention;
impl Plugin for NoReplyMention {
    fn name(&self) -> &'static str {
        "NoReplyMention"
    }
    fn description(&self) -> &'static str {
        "Répondre à quelqu'un ne le notifie plus."
    }
    fn before_send(&self, m: &mut Outgoing) {
        m.ping_reply = false;
    }
}

pub struct ShowUsernames;
impl Plugin for ShowUsernames {
    fn name(&self) -> &'static str {
        "ShowUsernames"
    }
    fn description(&self) -> &'static str {
        "Affiche le vrai nom d'utilisateur à côté du pseudo."
    }
    fn display_name(&self, u: &User, shown: &str) -> Option<String> {
        (shown != u.username).then(|| format!("{shown} (@{})", u.username))
    }
}

pub struct ClearUrls;
impl Plugin for ClearUrls {
    fn name(&self) -> &'static str {
        "ClearURLs"
    }
    fn description(&self) -> &'static str {
        "Retire les paramètres de pistage (utm_source, fbclid…) des liens que tu envoies."
    }
    fn before_send(&self, m: &mut Outgoing) {
        m.content = m.content.split_inclusive(char::is_whitespace).map(clean_word).collect();
    }
}

fn clean_word(word: &str) -> String {
    let link = word.trim_end();
    let keep = || word.to_owned();
    if !link.starts_with("https://") && !link.starts_with("http://") {
        return keep();
    }
    let Ok(mut url) = Url::parse(link) else { return keep() };
    let host = url.host_str().unwrap_or_default().trim_start_matches("www.").to_owned();
    let share_id = matches!(host.as_str(), "youtu.be" | "youtube.com" | "open.spotify.com");
    let tracked = |k: &str| {
        k.starts_with("utm_")
            || matches!(k, "fbclid" | "gclid" | "igshid" | "igsh" | "mc_eid" | "msclkid")
            || (share_id && k == "si")
    };
    let all: Vec<(String, String)> = url.query_pairs().into_owned().collect();
    let kept: Vec<_> = all.iter().filter(|(k, _)| !tracked(k)).collect();
    if kept.len() == all.len() {
        return keep();
    }
    if kept.is_empty() {
        url.set_query(None);
    } else {
        url.query_pairs_mut().clear().extend_pairs(kept);
    }
    format!("{url}{}", &word[link.len()..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clears_trackers_only() {
        let mut m = Outgoing {
            content: "vois https://youtu.be/abc?si=x&t=4 et\nhttps://a.fr/?utm_source=b fin?utm_a=1".into(),
            ..Default::default()
        };
        ClearUrls.before_send(&mut m);
        assert_eq!(m.content, "vois https://youtu.be/abc?t=4 et\nhttps://a.fr/ fin?utm_a=1");
    }
}
