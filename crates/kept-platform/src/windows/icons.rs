//! Keeps small copies of apps' icons.

use super::libraries::{self, Installed};
use super::processes::{process_path, Processes};
use super::shell::icon;
use std::path::{Path, PathBuf};

/// The width and height of every icon.
pub const SIZE: u32 = 48;

fn place(dir: &Path, program: &str) -> PathBuf {
    dir.join(format!("{}.rgba", program.to_lowercase()))
}

/// Keeps the icon of a program. Does nothing when it is there already.
pub fn keep(dir: &Path, program: &Path) -> Option<Vec<u8>> {
    let to = place(dir, &program.file_name()?.to_string_lossy());
    if to.exists() {
        return None;
    }
    let (_, pixels) = icon(program, SIZE)?;
    std::fs::create_dir_all(dir).ok()?;
    std::fs::write(to, &pixels).ok()?;
    Some(pixels)
}

/// The icon of a program such as "game.exe": red, green, blue and how solid, for each pixel.
/// One that was never kept is taken from the program if it runs now.
pub fn find(dir: &Path, program: &str, installed: &[Installed], game: &str) -> Option<Vec<u8>> {
    // The name comes from a file that anyone may have made.
    if program.contains(['/', '\\', ':']) {
        return None;
    }
    let kept = std::fs::read(place(dir, program)).ok().filter(|p| p.len() == (SIZE * SIZE * 4) as usize);
    // A game that was closed since is looked for where it is installed.
    let closed = || keep(dir, &libraries::program(installed, program, game)?);
    kept.or_else(|| {
        let stem = Path::new(program).file_stem()?.to_str()?.to_lowercase();
        let pid = Processes::now().find(&stem)?;
        keep(dir, &process_path(pid)?)
    })
    .or_else(closed)
}
