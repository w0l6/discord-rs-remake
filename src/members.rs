//! Liste des membres d'un salon. Discord n'envoie que les tranches demandées,
//! puis des opérations qui les tiennent à jour.
use crate::model::*;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    /// `online`, `offline` ou identifiant de rôle.
    Group(String),
    Member(Id),
}
#[derive(Default, Debug)]
pub struct MemberList {
    /// `None` : ligne pas encore reçue.
    pub items: Vec<Option<Item>>,
    pub groups: Vec<(String, u64)>,
}

impl MemberList {
    pub fn apply(&mut self, d: &Value) {
        for op in list(&d["ops"]) {
            let at = op["index"].as_u64().unwrap_or(0) as usize;
            let bound = |i: usize| op["range"][i].as_u64().unwrap_or(0) as usize;
            match op["op"].as_str().unwrap_or_default() {
                "SYNC" => {
                    let new = list(&op["items"]);
                    // Borne la taille : les plages demandées font 100 lignes.
                    let end = bound(0) + new.len();
                    if self.items.len() < end {
                        self.items.resize(end, None);
                    }
                    self.clear(bound(0), bound(1));
                    for (i, v) in new.iter().enumerate() {
                        self.items[bound(0) + i] = parse(v);
                    }
                }
                "INSERT" if at <= self.items.len() => self.items.insert(at, parse(&op["item"])),
                "UPDATE" if at < self.items.len() => self.items[at] = parse(&op["item"]),
                "DELETE" if at < self.items.len() => {
                    self.items.remove(at);
                }
                "INVALIDATE" => self.clear(bound(0), bound(1)),
                _ => {}
            }
        }
        if d["groups"].is_array() {
            self.groups =
                list(&d["groups"]).iter().map(|g| (text(&g["id"]), g["count"].as_u64().unwrap_or(0))).collect();
            // Une ligne de titre par groupe, plus ses membres.
            let total: u64 = self.groups.iter().map(|g| g.1 + 1).sum();
            self.items.resize(total as usize, None);
        }
    }
    fn clear(&mut self, from: usize, to: usize) {
        let to = (to + 1).min(self.items.len());
        if from < to {
            self.items[from..to].fill(None);
        }
    }
    pub fn count(&self, group: &str) -> u64 {
        self.groups.iter().find(|g| g.0 == group).map_or(0, |g| g.1)
    }
}
fn parse(v: &Value) -> Option<Item> {
    if v["group"].is_object() {
        return Some(Item::Group(text(&v["group"]["id"])));
    }
    Some(id(&v["member"]["user"]["id"])).filter(|u| *u != 0).map(Item::Member)
}

/// Tranches de 100 à demander pour voir les lignes `first..last` ; la première est toujours suivie.
pub fn ranges(first: usize, last: usize) -> Vec<(usize, usize)> {
    let mut all = vec![0, first / 100, last / 100];
    all.dedup();
    all.into_iter().map(|c| (c * 100, c * 100 + 99)).collect()
}

/// Identifiant de la liste d'un salon : les salons vus par les mêmes personnes partagent la même.
pub fn list_id(c: &Channel, everyone_views: bool) -> String {
    // Règle de Discord telle quelle : elle ignore une autorisation donnée à @everyone par le salon.
    if everyone_views && c.overwrites.iter().all(|o| o.deny & VIEW_CHANNEL == 0) {
        return "everyone".into();
    }
    let mut all: Vec<String> = c
        .overwrites
        .iter()
        .filter_map(|o| match (o.allow & VIEW_CHANNEL != 0, o.deny & VIEW_CHANNEL != 0) {
            (true, _) => Some(format!("allow:{}", o.id)),
            (_, true) => Some(format!("deny:{}", o.id)),
            _ => None,
        })
        .collect();
    all.sort();
    murmur3(all.join(",").as_bytes()).to_string()
}

/// MurmurHash3 32 bits, graine 0.
fn murmur3(data: &[u8]) -> u32 {
    let mix = |k: u32| k.wrapping_mul(0xcc9e_2d51).rotate_left(15).wrapping_mul(0x1b87_3593);
    let mut h = 0u32;
    let blocks = data.chunks_exact(4);
    let tail = blocks.remainder();
    for b in blocks {
        h = (h ^ mix(u32::from_le_bytes(b.try_into().expect("4 octets")))).rotate_left(13);
        h = h.wrapping_mul(5).wrapping_add(0xe654_6b64);
    }
    h ^= mix(tail.iter().rev().fold(0, |k, b| k << 8 | *b as u32));
    h ^= data.len() as u32;
    h = (h ^ h >> 16).wrapping_mul(0x85eb_ca6b);
    h = (h ^ h >> 13).wrapping_mul(0xc2b2_ae35);
    h ^ h >> 16
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn hash_matches_reference_values() {
        assert_eq!((murmur3(b""), murmur3(b"hello"), murmur3(b"hello, world")), (0, 0x248b_fa47, 0x149b_bb7f));
    }

    #[test]
    fn lists_are_shared_by_audience() {
        let o = |id, allow, deny| Overwrite { id, allow, deny };
        let c = |overwrites| Channel { guild: 1, overwrites, ..Default::default() };
        assert_eq!(list_id(&c(vec![o(7, 1 << 11, 0)]), true), "everyone");
        let private = list_id(&c(vec![o(1, 0, 1 << 10), o(7, 1 << 10, 0)]), true);
        assert_eq!(private, murmur3(b"allow:7,deny:1").to_string());
        assert_eq!(list_id(&c(vec![o(1, 1 << 10, 0)]), false), murmur3(b"allow:1").to_string());
    }

    #[test]
    fn operations_keep_the_list_in_order() {
        let g = |i: &str| json!({"group": {"id": i}});
        let m = |i: &str| json!({"member": {"user": {"id": i}}});
        let mut l = MemberList::default();
        l.apply(&json!({"groups": [{"id": "online", "count": 2}, {"id": "offline", "count": 200}],
            "ops": [{"op": "SYNC", "range": [0, 99], "items": [g("online"), m("1"), m("2"), g("offline"), m("3")]}]}));
        assert_eq!(l.items.len(), 204);
        assert_eq!((l.items[4].clone(), l.items[5].clone()), (Some(Item::Member(3)), None));
        // Le membre 1 passe hors ligne : retiré puis remis plus bas.
        l.apply(&json!({"groups": [{"id": "online", "count": 1}, {"id": "offline", "count": 201}],
            "ops": [{"op": "DELETE", "index": 1}, {"op": "INSERT", "index": 3, "item": m("1")}]}));
        let ids: Vec<_> = l.items.iter().take(5).flatten().cloned().collect();
        assert_eq!(ids, [
            Item::Group("online".into()), Item::Member(2), Item::Group("offline".into()), Item::Member(1), Item::Member(3)
        ]);
        assert_eq!(l.count("offline"), 201);
        l.apply(&json!({"ops": [{"op": "INVALIDATE", "range": [0, 99]}, {"op": "DELETE", "index": 9999}]}));
        assert!(l.items.iter().all(Option::is_none));
        assert_eq!(ranges(0, 20), [(0, 99)]);
        assert_eq!(ranges(195, 215), [(0, 99), (100, 199), (200, 299)]);
    }
}
