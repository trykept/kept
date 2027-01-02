//! Which files in the folder of clips are Kept's, for when the user wants them gone.

use crate::mp4;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Belongings {
    pub clips: Vec<PathBuf>,
    pub screenshots: Vec<PathBuf>,
    /// Bytes of them all.
    pub size: u64,
}

/// "Dota 2 2027-01-01 21-30-05 (2)", without the ending: how Kept names what it makes.
fn named_by_kept(stem: &str) -> bool {
    let base = match stem.rsplit_once(" (") {
        Some((a, n)) if n.strip_suffix(')').is_some_and(|n| n.parse::<u32>().is_ok()) => a,
        _ => stem,
    };
    let Some(time) = base.len().checked_sub(20).and_then(|at| base.get(at..)) else { return false };
    time.bytes().enumerate().all(|(i, b)| match i {
        0 | 11 => b == b' ',
        5 | 8 | 14 | 17 => b == b'-',
        _ => b.is_ascii_digit(),
    })
}

/// The folder may have been the user's before Kept, so anything Kept did not make is left out.
pub fn find(clips: &Path) -> Belongings {
    let mut out = Belongings::default();
    let files = |dir: &Path| {
        let all = std::fs::read_dir(dir).into_iter().flatten().flatten();
        all.filter_map(|e| e.metadata().ok().filter(|m| m.is_file()).map(|m| (e.path(), m.len())))
    };
    let is = |p: &Path, kind: &str| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(kind));
    for (path, size) in files(clips) {
        // Kept leaves a mark in its clips, which stays when one is renamed.
        if is(&path, "mp4") && mp4::read_sources(&path).is_ok_and(|s| !s.is_empty()) {
            out.clips.push(path);
            out.size += size;
        }
    }
    for (path, size) in files(&clips.join("Screenshots")) {
        let ours = path.file_stem().and_then(|s| s.to_str()).is_some_and(named_by_kept);
        if is(&path, "png") && ours {
            out.screenshots.push(path);
            out.size += size;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_kept_gives() {
        for yes in ["Dota 2 2027-01-01 21-30-05", "원신 2027-01-01 21-30-05 (12)"] {
            assert!(named_by_kept(yes), "{yes}");
        }
        for no in ["holiday", "", "2027-01-01 21-30-05", "ñññññññññññññññ", "Dota 2 2027-01-01 21-30-05 b"]
        {
            assert!(!named_by_kept(no), "{no}");
        }
    }

    #[test]
    fn files_of_the_user_are_left_out() {
        let d = tempfile::tempdir().unwrap();
        let shots = d.path().join("Screenshots");
        std::fs::create_dir(&shots).unwrap();
        for f in ["holiday.mp4", "Dota 2 2027-01-01 21-30-05.mp4", "notes.txt"] {
            std::fs::write(d.path().join(f), "not a clip").unwrap();
        }
        std::fs::write(shots.join("Desktop 2027-01-01 21-30-05.png"), "12345").unwrap();
        std::fs::write(shots.join("my cat.png"), "12345").unwrap();
        let b = find(d.path());
        assert!(b.clips.is_empty());
        assert_eq!(b.screenshots, [shots.join("Desktop 2027-01-01 21-30-05.png")]);
        assert_eq!(b.size, 5);
        assert_eq!(find(&d.path().join("gone")), Belongings::default());
    }
}
