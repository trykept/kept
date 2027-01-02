//! Takes Kept off this PC. Clips, settings and other data stay unless the user says otherwise.

use crate::install::{close, Places, FILES, REMOVER};
use crate::system::{self, put_away};
use kept_core::belongings::Belongings;
use kept_core::highlights::setup;
use kept_platform::shell;
use std::path::Path;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Also {
    pub clips: bool,
    /// Settings, favorites and titles.
    pub data: bool,
}

/// How it went with what the user asked to delete.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Left {
    pub clips: usize,
    pub programs: bool,
}

/// `recycle` sends one file to the Recycle Bin.
pub fn remove(
    places: &Places,
    also: Also,
    clips: &Belongings,
    recycle: impl Fn(&Path) -> bool,
    mut done: impl FnMut(f32),
) -> Result<Left, String> {
    let paths = &places.paths;
    close(places)?;
    // The game goes on as if Kept had never been there.
    let before = paths.changed.join("rocket-league.txt");
    let _ = setup::disable(&paths.rocket_league, &before);
    done(0.1);
    let mut left = Left::default();
    if also.clips {
        let all: Vec<_> = clips.clips.iter().chain(&clips.screenshots).collect();
        for (n, file) in all.iter().enumerate() {
            if file.exists() && !recycle(file) {
                left.clips += 1;
            }
            done(0.1 + 0.7 * (n + 1) as f32 / all.len() as f32);
        }
    }
    // These can all be made again.
    for dir in [&paths.buffer, &paths.shared, &paths.update] {
        let _ = std::fs::remove_dir_all(dir);
    }
    let mut files = vec![&paths.log, &paths.question];
    if also.data {
        for dir in [&paths.icons, &paths.changed] {
            let _ = std::fs::remove_dir_all(dir);
        }
        files.extend([&paths.settings, &paths.library, &paths.links]);
    }
    for f in &files {
        let _ = std::fs::remove_file(f);
        // Only goes when nothing is left in it.
        let _ = f.parent().map(std::fs::remove_dir);
    }
    done(0.9);
    // By name, in case the user put something else there.
    for n in FILES.iter().chain(&[REMOVER]) {
        for name in [n.to_string(), format!("{n}.new"), format!("{n}.old")] {
            let _ = put_away(&places.programs.join(name));
        }
    }
    let _ = std::fs::remove_dir(&places.programs);
    left.programs = places.recorder().exists();
    if !left.programs {
        let _ = std::fs::remove_file(&places.shortcut);
        system::forget(&places.name);
    }
    done(1.0);
    Ok(left)
}

pub fn to_bin(file: &Path) -> bool {
    shell::recycle(file).is_ok()
}
