//! Puts Kept on this PC, for this user only, so Windows does not ask for an administrator.

use crate::package::Package;
use crate::system::{self, put_away};
use kept_core::settings::Settings;
use kept_core::tr;
use kept_platform::paths::Paths;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const RECORDER: &str = "kept.exe";
pub const WINDOW: &str = "kept-library.exe";
pub const REMOVER: &str = "uninstall.exe";
/// Everything that an installer may carry.
pub const FILES: [&str; 5] = [RECORDER, WINDOW, "LICENSE.txt", "LICENSE-DPDFNet.txt", "LICENSE-others.txt"];

const NO_CONSOLE: u32 = 0x0800_0000;
/// Kept may have to finish a recording first.
const CLOSING: Duration = Duration::from_secs(30);

pub struct Places {
    /// Where the programs go.
    pub programs: PathBuf,
    pub shortcut: PathBuf,
    /// The name in Windows' list of programs.
    pub name: String,
    pub paths: Paths,
}

impl Places {
    /// With `KEPT_DATA`, as in tests, everything stays in that folder.
    pub fn find() -> Option<Self> {
        let paths = Paths::find()?;
        let name = paths.window_class.clone();
        if let Some(d) = std::env::var_os("KEPT_DATA").map(PathBuf::from) {
            return Some(Self { programs: d.join("programs"), shortcut: d.join("Kept.lnk"), name, paths });
        }
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
        let menu = std::env::var_os("APPDATA").map(PathBuf::from)?;
        let menu = menu.join("Microsoft\\Windows\\Start Menu\\Programs");
        let programs = local.join("Programs").join("Kept");
        Some(Self { programs, shortcut: menu.join("Kept.lnk"), name, paths })
    }

    pub fn recorder(&self) -> PathBuf {
        self.programs.join(RECORDER)
    }

    /// The version that is on this PC now.
    pub fn installed(&self) -> Option<String> {
        self.recorder().exists().then(|| system::text(&self.name, "DisplayVersion").unwrap_or_default())
    }
}

/// How many seconds of work one second of the microphone takes, by trying it. None when it fails.
pub fn voice_speed(package: &mut Package) -> Option<f64> {
    let dir = system::temp("kept-try");
    std::fs::create_dir_all(&dir).ok()?;
    let program = dir.join(RECORDER);
    let speed = package.unpack(RECORDER, &program, |_| ()).ok().and_then(|()| {
        let run =
            Command::new(&program).arg("speed").stdin(Stdio::null()).creation_flags(NO_CONSOLE).output();
        String::from_utf8_lossy(&run.ok()?.stdout).trim().parse().ok()
    });
    let _ = std::fs::remove_dir_all(&dir);
    speed
}

/// Closes Kept, and waits until it has.
pub fn close(places: &Places) -> Result<(), String> {
    let end = Instant::now() + CLOSING;
    let pids = system::ask_to_close(&places.programs, &places.name);
    while pids.iter().any(|p| kept_platform::process_is_running(*p)) {
        if Instant::now() > end {
            return Err(tr!("Kept is still open. Close it and try again."));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

fn no_copy(e: std::io::Error) -> String {
    tr!("Kept could not be copied: {}", e)
}

/// Unpacks beside the old files and only then changes them, so a full disk or a power cut leaves
/// the Kept that was there.
pub fn copy(package: &mut Package, places: &Places, mut done: impl FnMut(f32)) -> Result<(), String> {
    let dir = &places.programs;
    system::empty_temp();
    std::fs::create_dir_all(dir).map_err(no_copy)?;
    let names: Vec<String> = package.names().filter(|n| FILES.contains(n)).map(String::from).collect();
    let new = |n: &str| dir.join(format!("{n}.new"));
    let (all, mut so_far) = (package.size().max(1), 0);
    let unpacked = names.iter().try_for_each(|n| {
        package.unpack(n, &new(n), |bytes| {
            so_far += bytes;
            done(so_far as f32 / all as f32);
        })
    });
    let all_there = unpacked.and_then(|()| std::fs::write(new(REMOVER), package.program()?));
    let names: Vec<&str> = names.iter().map(|n| &n[..]).chain([REMOVER]).collect();
    let result = all_there.map_err(no_copy).and_then(|()| {
        close(places)?;
        swap(dir, &names).map_err(no_copy)
    });
    for n in &names {
        let _ = std::fs::remove_file(new(n));
    }
    result
}

/// Puts every new file in its place, or none of them.
fn swap(dir: &Path, names: &[&str]) -> std::io::Result<()> {
    let old = |n: &str| dir.join(format!("{n}.old"));
    let mut moved = vec![];
    let result = names.iter().try_for_each(|n| {
        let here = dir.join(n);
        put_away(&old(n))?;
        let was = here.exists();
        if was {
            std::fs::rename(&here, old(n))?;
        }
        moved.push((*n, was));
        std::fs::rename(dir.join(format!("{n}.new")), &here)
    });
    for (n, was) in moved {
        if result.is_err() {
            let _ = std::fs::remove_file(dir.join(n));
            if was {
                let _ = std::fs::rename(old(n), dir.join(n));
            }
        } else {
            let _ = put_away(&old(n));
        }
    }
    result
}

/// What the user chose. A file with a mistake is kept aside, since it cannot be read.
pub fn save_settings(places: &Places, settings: &Settings) -> Result<(), String> {
    let file = &places.paths.settings;
    if file.exists() && Settings::load(file).is_err() {
        let _ = std::fs::rename(file, file.with_extension("broken.toml"));
    }
    settings.save(file).map_err(|e| tr!("Your choices could not be saved: {}", e))
}

/// The start menu, and Windows' list of programs.
pub fn register(places: &Places, size: u64) -> Result<(), String> {
    let remover = places.programs.join(REMOVER);
    let recorder = places.recorder();
    let set = |value: &str, text: &str| system::set_text(&places.name, value, text);
    let all = || {
        if let Some(dir) = places.shortcut.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        system::shortcut(&places.shortcut, &recorder)?;
        set("DisplayName", "Kept")?;
        set("DisplayVersion", env!("CARGO_PKG_VERSION"))?;
        set("DisplayIcon", &recorder.display().to_string())?;
        set("Publisher", "Kept")?;
        set("URLInfoAbout", "https://github.com/trykept/kept")?;
        set("InstallLocation", &places.programs.display().to_string())?;
        set("UninstallString", &format!("\"{}\"", remover.display()))?;
        system::set_number(&places.name, "EstimatedSize", (size / 1024) as u32)?;
        system::set_number(&places.name, "NoModify", 1)?;
        system::set_number(&places.name, "NoRepair", 1)
    };
    all().map_err(|e| tr!("Kept could not be added to Windows: {}", e))
}

/// Changes an installed Kept for this one without asking anything. Whatever happens, the user
/// is left with a Kept that runs.
pub fn update(package: &mut Package, places: &Places) -> Result<(), String> {
    if places.installed().is_none() {
        return Err("Kept is not installed".into());
    }
    let result = copy(package, places, |_| ()).and_then(|()| register(places, package.size()));
    // One that did not want to close is still there.
    if kept_platform::shell::window_title(&places.paths.window_class).is_none() {
        start(places, result.is_ok())?;
    }
    result
}

/// `updated` lets Kept tell the user.
pub fn start(places: &Places, updated: bool) -> Result<(), String> {
    Command::new(places.recorder())
        .args(updated.then_some("updated"))
        .current_dir(&places.programs)
        .spawn()
        .map(drop)
        .map_err(|e| tr!("Kept could not start: {}", e))
}
