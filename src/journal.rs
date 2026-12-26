//! Journal de diagnostic : codes d'erreur et compteurs seulement. Ni message,
//! ni pseudo, ni identifiant, ni token.
use std::{
    fs::File,
    io::Write,
    path::Path,
    sync::{Mutex, OnceLock},
};

static FILE: OnceLock<Mutex<File>> = OnceLock::new();

pub fn init(dir: &Path) {
    let _ = std::fs::create_dir_all(dir);
    if let Ok(f) = File::create(dir.join("journal.txt")) {
        let _ = FILE.set(Mutex::new(f));
    }
}
pub fn log(line: &str) {
    if let Some(f) = FILE.get() {
        let now = chrono::Local::now().format("%H:%M:%S");
        let _ = writeln!(f.lock().unwrap(), "{now} {}", redact(line));
    }
}
/// Remplace les identifiants par `#`.
fn redact(s: &str) -> String {
    let mut out = String::new();
    let mut digits = String::new();
    for c in s.chars().chain(['\n']) {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        out += if digits.len() > 14 { "#" } else { &digits };
        digits.clear();
        out.push(c);
    }
    out.pop();
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn ids_are_hidden() {
        assert_eq!(super::redact("GET /channels/123456789012345678/x : 403"), "GET /channels/#/x : 403");
    }
}
