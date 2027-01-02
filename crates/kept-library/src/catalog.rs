//! The list of clips, and what the user added to them.

use crate::choices::{Saved, Sound};
use kept_core::highlights::Highlight;
use kept_core::{mp4, Micros, SourceKind};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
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
    /// When it was last given to Discord, as "2027-01-01 21:30:05".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared: Option<String>,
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

    /// For a clip that is new. An older one that is gone may have had the same name.
    pub fn start(&mut self, file: &str, notes: Notes) {
        self.change(file, |n| *n = notes);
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
    pub length: Micros,
    /// Apps with their own sound.
    pub apps: usize,
    /// The game's program, such as "game.exe".
    pub program: Option<String>,
    /// Why Kept saved it by itself.
    pub highlight: Option<Highlight>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Order {
    #[default]
    Newest,
    Oldest,
    Biggest,
}

/// Puts clips, which come newest first, in another order.
pub fn sort(clips: &mut [&Clip], order: Order) {
    match order {
        Order::Newest => {}
        Order::Oldest => clips.reverse(),
        Order::Biggest => clips.sort_by_key(|c| std::cmp::Reverse(c.size)),
    }
}

/// How many files there are of a kind, and their bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Space {
    pub count: u32,
    pub size: u64,
}

impl Space {
    fn add(&mut self, size: u64) {
        self.count += 1;
        self.size += size;
    }
}

/// Everything Kept holds on the disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Used {
    pub clips: Space,
    pub long: Space,
    pub pictures: Space,
    pub exports: Space,
}

impl Used {
    pub fn all(&self) -> u64 {
        self.clips.size + self.long.size + self.pictures.size + self.exports.size
    }
}

/// Adds up the clips and the files in the folders beside them. Anything longer than the clip
/// keys can make is a long recording.
pub fn used(dir: &Path, clips: &[Clip], longest: Micros) -> Used {
    let folder = |name: &str| {
        let mut s = Space::default();
        let files = std::fs::read_dir(dir.join(name)).into_iter().flatten().flatten();
        files.filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).for_each(|m| s.add(m.len()));
        s
    };
    let mut u = Used { pictures: folder("Screenshots"), exports: folder("Exports"), ..Default::default() };
    for c in clips {
        if c.length > longest && c.highlight.is_none() { &mut u.long } else { &mut u.clips }.add(c.size);
    }
    u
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

/// Every clip in the folder, newest first. Files that Kept did not write are left out. Those
/// already in `known` are not read again.
pub fn clips(dir: &Path, known: &[Clip]) -> Vec<Clip> {
    let known: HashMap<&str, &Clip> = known.iter().map(|c| (&c.file[..], c)).collect();
    let Ok(entries) = std::fs::read_dir(dir) else { return vec![] };
    let mut out: Vec<Clip> = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let file = path.file_name()?.to_str()?.to_string();
            let m = e.metadata().ok()?;
            let modified = m.modified().ok()?;
            if let Some(c) = known.get(&file[..]).filter(|c| c.size == m.len() && c.modified == modified) {
                return Some(Clip { path, ..(*c).clone() });
            }
            if !m.is_file() || !file.to_lowercase().ends_with(".mp4") {
                return None;
            }
            let sources = mp4::read_sources(&path).ok().filter(|s| !s.is_empty())?;
            let (game, time) = parse_name(&file);
            Some(Clip {
                length: mp4::read_length(&path).unwrap_or(0),
                highlight: mp4::read_highlight(&path).unwrap_or(None),
                apps: sources
                    .iter()
                    .filter(|s| !matches!(s.kind, SourceKind::Mix | SourceKind::Microphone))
                    .count(),
                program: sources.into_iter().find(|s| s.kind == SourceKind::Game).and_then(|s| s.exe),
                size: m.len(),
                path,
                file,
                game,
                time,
                modified,
            })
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
    fn a_new_clip_has_nothing_from_an_old_one() {
        let mut l = Library::default();
        l.change("a (2).mp4", |n| (n.favorite, n.part) = (true, Some((0, 5))));
        let new = Notes { title: Some("Ace".into()), ..Default::default() };
        l.start("a (2).mp4", new.clone());
        assert_eq!(l.notes("a (2).mp4"), new);
        l.start("a (2).mp4", Notes::default());
        assert!(l.clips.is_empty());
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

    fn clip(file: &str, size: u64, length: Micros) -> Clip {
        Clip {
            path: file.into(),
            file: file.into(),
            game: String::new(),
            time: String::new(),
            size,
            modified: SystemTime::UNIX_EPOCH,
            length,
            apps: 1,
            program: None,
            highlight: None,
        }
    }

    #[test]
    fn clips_can_be_sorted() {
        let all = [clip("new", 5, 0), clip("mid", 9, 0), clip("old", 5, 0)];
        let s = |o| {
            let mut v: Vec<_> = all.iter().collect();
            sort(&mut v, o);
            v.iter().map(|c| c.file.as_str()).collect::<Vec<_>>()
        };
        assert_eq!(s(Order::Newest), ["new", "mid", "old"]);
        assert_eq!(s(Order::Oldest), ["old", "mid", "new"]);
        assert_eq!(s(Order::Biggest), ["mid", "new", "old"]);
    }

    #[test]
    fn space_is_counted_by_kind() {
        let d = tempfile::tempdir().unwrap();
        for (f, n) in [("Screenshots/a.png", 10), ("Screenshots/b.png", 20), ("Exports/c.mp4", 7)] {
            std::fs::create_dir_all(d.path().join(f).parent().unwrap()).unwrap();
            std::fs::write(d.path().join(f), vec![0; n]).unwrap();
        }
        std::fs::create_dir(d.path().join("Exports/folder")).unwrap();
        let play = Highlight { play: kept_core::highlights::Play::Goal, count: 1 };
        // Kept chose how long this one is.
        let chosen = Clip { highlight: Some(play), ..clip("b", 200, 90) };
        let u = used(d.path(), &[clip("a", 100, 30), chosen, clip("c", 5_000, 61)], 60);
        let of = |s: Space| (s.count, s.size);
        assert_eq!(
            [of(u.clips), of(u.long), of(u.pictures), of(u.exports)],
            [(2, 300), (1, 5_000), (2, 30), (1, 7)]
        );
        assert_eq!(u.all(), 5_337);
    }

    #[test]
    fn other_files_are_not_listed() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("x.mp4"), "nothing").unwrap();
        std::fs::write(d.path().join("x.mp4.partial"), "nothing").unwrap();
        std::fs::create_dir(d.path().join("folder.mp4")).unwrap();
        assert!(clips(d.path(), &[]).is_empty());
        assert!(clips(&d.path().join("missing"), &[]).is_empty());
    }
}
