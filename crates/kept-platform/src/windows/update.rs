//! Gets a newer Kept, for its installer to do the rest.

use super::web::{get, Fingerprint};
use kept_core::update::{update, Update, DOWNLOADS, INSTALLER, LATEST};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command;

/// GitHub's answer is a few kilobytes.
const ANSWER: u64 = 4 << 20;

/// Where newer versions come from. Another place serves for tests.
#[derive(Clone)]
pub struct Source {
    pub latest: String,
    pub downloads: String,
}

impl Source {
    /// GitHub, or what a test says while it uses a folder of its own.
    pub fn usual() -> Self {
        let test = std::env::var("KEPT_UPDATES").ok().filter(|_| std::env::var_os("KEPT_DATA").is_some());
        match test {
            Some(at) => Self { latest: format!("{at}/latest"), downloads: at },
            None => Self { latest: LATEST.into(), downloads: DOWNLOADS.into() },
        }
    }
}

/// False for a Kept that was not installed, such as one that is being developed.
pub fn installed() -> bool {
    std::env::current_exe().is_ok_and(|exe| exe.with_file_name("uninstall.exe").exists())
}

/// The newer version that there is, if any.
pub fn look(from: &Source, current: &str, go_on: &dyn Fn() -> bool) -> Result<Option<Update>, String> {
    let mut answer = vec![];
    get(&from.latest, ANSWER, &mut answer, go_on).map_err(|e| e.to_string())?;
    Ok(update(&answer, current, &from.downloads))
}

/// Gets its installer. Only a file that is exactly the one that was announced is left in the folder.
pub fn bring(u: &Update, dir: &Path, go_on: &dyn Fn() -> bool) -> Result<PathBuf, String> {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let (part, whole) = (dir.join("part"), dir.join(INSTALLER));
    let result =
        download(u, &part, go_on).and_then(|()| std::fs::rename(&part, &whole).map_err(|e| e.to_string()));
    if let Err(e) = result {
        let _ = std::fs::remove_dir_all(dir);
        return Err(e);
    }
    tracing::info!("version {} is here", u.version);
    Ok(whole)
}

/// Both, one after the other.
pub fn fetch(
    from: &Source,
    current: &str,
    dir: &Path,
    go_on: &dyn Fn() -> bool,
) -> Result<Option<PathBuf>, String> {
    let _ = std::fs::remove_dir_all(dir);
    look(from, current, go_on)?.map(|u| bring(&u, dir, go_on)).transpose()
}

/// The installer closes Kept and starts the new one.
pub fn install(file: &Path) -> Result<(), String> {
    Command::new(file).arg("--update").spawn().map(drop).map_err(|e| e.to_string())
}

fn download(u: &Update, part: &Path, go_on: &dyn Fn() -> bool) -> Result<(), String> {
    let file = File::create(part).map_err(|e| e.to_string())?;
    let mut file = Fingerprint::new(file).map_err(|e| e.to_string())?;
    get(&u.url, u.size, &mut file, go_on).map_err(|e| e.to_string())?;
    if file.finish().map_err(|e| e.to_string())? != u.sha256 {
        return Err("the file is not the one that was announced".into());
    }
    Ok(())
}
