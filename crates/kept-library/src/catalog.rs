//! The list of clips, and what the user added to them.

use crate::choices::{Saved, Sound};
use kept_core::{mp4, Micros};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// What the user changed about a clip. The clip itself is not needed to read this.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notes {
    pub favorite: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// For every track but the mix.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sounds: Option<Vec<Sound>>,
    /// The part to export.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<(Micros, Micros)>,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    /// By file name.
    pub clips: BTreeMap<String, Notes>,
    pub saved: Vec<Saved>,
}

impl Library {
    /// A damaged file is kept beside the new one and reported, never thrown away.
    pub fn load(path: &Path) -> (Self, bool) {
        let Ok(text) = std::fs::read(path) else { return (Self::default(), false) };
        match serde_json::from_slice(&text) {
            Ok(l) => (l, false),
            Err(_) => {
                let _ = std::fs::rename(path, path.with_extension("broken.json"));
                (Self::default(), true)
            }
        }
    }

    /// Writes to a temporary file first, so a crash cannot leave half a file.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let new = path.with_extension("json.new");
        std::fs::write(&new, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(new, path)
    }

    pub fn notes(&self, file: &str) -> Notes {
        self.clips.get(file).cloned().unwrap_or_default()
    }

    pub fn change(&mut self, file: &str, change: impl FnOnce(&mut Notes)) {
        let n = self.clips.entry(file.into()).or_default();
        change(n);
        if *n == Notes::default() {
            self.clips.remove(file);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clip {
    pub path: PathBuf,
    pub file: String,
    pub game: String,
    /// "2027-01-01 21:30:05", or empty when the name does not say.
    pub time: String,
    pub size: u64,
    pub modified: SystemTime,
}

/// Splits "Dota 2 2027-01-01 21-30-05 (2).mp4" into the game and the time.
pub fn parse_name(file: &str) -> (String, String) {
    let stem = file.strip_suffix(".mp4").unwrap_or(file);
    let base = match stem.rsplit_once(" (") {
        Some((a, n)) if n.strip_suffix(')').is_some_and(|n| n.parse::<u32>().is_ok()) => a,
        _ => stem,
    };
    let shape = |t: &str| {
        t.len() == 19
            && t.bytes().enumerate().all(|(i, b)| match i {
                4 | 7 | 13 | 16 => b == b'-',
                10 => b == b' ',
                _ => b.is_ascii_digit(),
            })
    };
    let cut = base.len().saturating_sub(19);
    match base.get(cut..).filter(|t| shape(t)) {
        Some(t) => {
            (base[..cut].trim_end().to_string(), format!("{} {}", &t[..10], t[11..].replace('-', ":")))
        }
        None => (stem.to_string(), String::new()),
    }
}

/// Every clip in the folder, newest first. Files that Kept did not write are left out.
pub fn clips(dir: &Path) -> Vec<Clip> {
    let Ok(entries) = std::fs::read_dir(dir) else { return vec![] };
    let mut out: Vec<Clip> = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let file = path.file_name()?.to_str()?.to_string();
            let m = e.metadata().ok()?;
            let ours = m.is_file()
                && file.to_lowercase().ends_with(".mp4")
                && mp4::read_sources(&path).is_ok_and(|s| !s.is_empty());
            let (game, time) = parse_name(&file);
            ours.then_some(Clip { path, file, game, time, size: m.len(), modified: m.modified().ok()? })
        })
        .collect();
    out.sort_by(|a, b| (&b.time, b.modified).cmp(&(&a.time, a.modified)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_hold_the_game_and_time() {
        let p = |f| {
            let (g, t) = parse_name(f);
            format!("{g}|{t}")
        };
        assert_eq!(p("Dota 2 2027-01-01 21-30-05.mp4"), "Dota 2|2027-01-01 21:30:05");
        assert_eq!(p("Dota 2 2027-01-01 21-30-05 (12).mp4"), "Dota 2|2027-01-01 21:30:05");
        assert_eq!(p("원신 ñ 2027-01-01 21-30-05.mp4"), "원신 ñ|2027-01-01 21:30:05");
        assert_eq!(p("my holiday (2).mp4"), "my holiday (2)|");
        assert_eq!(p("ñññññññññññ.mp4"), "ñññññññññññ|");
        assert_eq!(p(".mp4"), "|");
    }

    #[test]
    fn notes_survive_and_damage_is_not_thrown_away() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("library.json");
        let mut l = Library::load(&path).0;
        l.change("a.mp4", |n| n.favorite = true);
        l.change("b.mp4", |n| n.sounds = Some(vec![Sound { on: true, volume: 70 }]));
        l.save(&path).unwrap();
        assert_eq!(Library::load(&path), (l, false));
        let (mut l, _) = Library::load(&path);
        l.change("a.mp4", |n| n.favorite = false);
        assert_eq!(l.clips.len(), 1);
        std::fs::write(&path, "{ oops").unwrap();
        assert_eq!(Library::load(&path), (Library::default(), true));
        assert_eq!(std::fs::read(d.path().join("library.broken.json")).unwrap(), b"{ oops");
    }

    #[test]
    fn other_files_are_not_listed() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("x.mp4"), "nothing").unwrap();
        std::fs::write(d.path().join("x.mp4.partial"), "nothing").unwrap();
        std::fs::create_dir(d.path().join("folder.mp4")).unwrap();
        assert!(clips(d.path()).is_empty());
        assert!(clips(&d.path().join("missing")).is_empty());
    }
}
