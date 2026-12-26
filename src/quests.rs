//! Quêtes Discord : lecture de leur définition et de l'avancement du compte.
use crate::model::*;
use chrono::{DateTime, Utc};
use serde_json::Value;

type Date = DateTime<Utc>;

#[derive(Clone, Debug)]
pub struct Task {
    pub kind: String,
    /// En secondes pour les tâches de durée.
    pub target: u64,
    pub title: String,
}
#[derive(Clone, Debug)]
pub struct Quest {
    pub id: Id,
    pub name: String,
    pub game: String,
    pub publisher: String,
    pub image: Option<String>,
    pub color: u32,
    pub expires: Option<Date>,
    pub tasks: Vec<Task>,
    /// Une seule tâche suffit.
    pub any: bool,
    /// (type, nom)
    pub rewards: Vec<(u64, String)>,
    pub platforms: Vec<u64>,
    pub state: State,
}
#[derive(Clone, Default, Debug)]
pub struct State {
    pub enrolled: bool,
    pub completed: bool,
    pub claimed: bool,
    pub progress: Vec<(String, u64)>,
}

fn date(v: &Value) -> Option<Date> {
    DateTime::parse_from_rfc3339(v.as_str()?).ok().map(|d| d.to_utc())
}
impl State {
    pub fn parse(v: &Value) -> Self {
        let progress = v["progress"].as_object().into_iter().flatten();
        Self {
            enrolled: v["enrolled_at"].is_string(),
            completed: v["completed_at"].is_string(),
            claimed: v["claimed_at"].is_string(),
            progress: progress.map(|(k, p)| (k.clone(), p["value"].as_f64().unwrap_or(0.0) as u64)).collect(),
        }
    }
}
impl Quest {
    pub fn parse(v: &Value) -> Self {
        let (id, c) = (id(&v["id"]), &v["config"]);
        let m = &c["messages"];
        let tasks = if c["task_config_v2"].is_object() { &c["task_config_v2"] } else { &c["task_config"] };
        let asset = |a: &str| match a.contains('/') {
            true => format!("https://cdn.discordapp.com/{}", a.trim_start_matches('/')),
            false => format!("https://cdn.discordapp.com/assets/quests/{id}/{a}"),
        };
        Self {
            id,
            name: text(&m["quest_name"]),
            game: text(&m["game_title"]),
            publisher: text(&m["game_publisher"]),
            image: ["hero", "quest_bar_hero"].iter().find_map(|k| c["assets"][k].as_str()).map(asset),
            color: c["colors"]["primary"]
                .as_str()
                .and_then(|s| u32::from_str_radix(s.trim_start_matches('#'), 16).ok())
                .unwrap_or(0x5865f2),
            expires: date(&c["expires_at"]),
            tasks: tasks["tasks"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, t)| Task {
                    kind: k.clone(),
                    target: t["target"].as_u64().unwrap_or(0),
                    title: text(&t["messages"]["task_title"]),
                })
                .collect(),
            any: tasks["join_operator"] == "or",
            rewards: list(&c["rewards_config"]["rewards"])
                .iter()
                .map(|r| (r["type"].as_u64().unwrap_or(0), text(&r["messages"]["name"])))
                .collect(),
            platforms: list(&c["rewards_config"]["platforms"]).iter().filter_map(Value::as_u64).collect(),
            state: State::parse(&v["user_status"]),
        }
    }
    pub fn over(&self) -> bool {
        self.expires.is_some_and(|e| e < Utc::now())
    }
    /// Quêtes affichées, celles à récupérer puis celles en cours d'abord.
    pub fn list(v: &Value) -> Vec<Self> {
        let mut all: Vec<_> = list(&v["quests"]).iter().map(Self::parse).collect();
        all.retain(|q| !q.over() || (q.state.completed && !q.state.claimed));
        all.sort_by_key(|q| {
            let rank = match (q.state.completed, q.state.claimed, q.state.enrolled) {
                (_, true, _) => 3,
                (true, ..) => 0,
                (.., true) => 1,
                _ => 2,
            };
            (rank, q.expires)
        });
        all
    }
}
impl Task {
    pub fn timed(&self) -> bool {
        !self.kind.starts_with("ACHIEVEMENT")
    }
    pub fn describe(&self) -> String {
        if !self.title.is_empty() && !self.timed() {
            return self.title.clone();
        }
        let what = match self.kind.as_str() {
            k if k.starts_with("STREAM_ON_DESKTOP") => "Jouer en partageant son écran",
            k if k.starts_with("PLAY_ON_DESKTOP") => "Jouer sur PC",
            "PLAY_ON_XBOX" => "Jouer sur Xbox",
            "PLAY_ON_PLAYSTATION" => "Jouer sur PlayStation",
            "WATCH_VIDEO" => "Regarder la vidéo",
            "WATCH_VIDEO_ON_MOBILE" => "Regarder la vidéo sur téléphone",
            "PLAY_ACTIVITY" => "Jouer à l'activité",
            _ => return "Débloquer un succès dans le jeu".into(),
        };
        match self.target {
            t if t < 60 => format!("{what} ({t} s)"),
            t => format!("{what} ({} min)", t.div_ceil(60)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quests_are_read_and_sorted() {
        let all = Quest::list(&crate::demo::quests());
        assert_eq!(all.len(), 3, "une quête expirée doit disparaître");
        assert!(all[0].state.completed && !all[0].state.claimed);
        let q = &all[1];
        assert_eq!(q.state.progress, [("PLAY_ON_DESKTOP".to_owned(), 360)]);
        assert_eq!(q.tasks[0].describe(), "Jouer sur PC (15 min)");
        assert!(q.image.as_ref().unwrap().ends_with("/hero.jpg"));
    }
}
