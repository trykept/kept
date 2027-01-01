//! Where things are kept.

use std::path::{Path, PathBuf};
use windows::core::GUID;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::*;

/// Keeps everything in one folder and runs beside a normal copy. Used by tests.
const DATA_VARIABLE: &str = "KEPT_DATA";

pub struct Paths {
    pub settings: PathBuf,
    pub buffer: PathBuf,
    /// The icons of apps in clips, since an app may be gone when its clip is opened.
    pub icons: PathBuf,
    /// Copies made for other programs. They can be made again.
    pub shared: PathBuf,
    pub log: PathBuf,
    /// Favorites, titles and app sounds.
    pub library: PathBuf,
    /// Used when the settings do not name a folder.
    pub clips: PathBuf,
    pub window_class: String,
}

fn known(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let raw = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let text = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0 as *const _));
        text.map(PathBuf::from)
    }
}

/// The name that stops two copies from running on the same data.
pub fn window_class(data: Option<&Path>) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let Some(data) = data else { return "Kept".into() };
    let mut h = DefaultHasher::new();
    data.hash(&mut h);
    format!("Kept {:x}", h.finish())
}

impl Paths {
    pub fn find() -> Option<Self> {
        if let Some(d) = std::env::var_os(DATA_VARIABLE).map(PathBuf::from) {
            return Some(Self {
                settings: d.join("settings.toml"),
                buffer: d.join("buffer"),
                icons: d.join("icons"),
                shared: d.join("shared"),
                log: d.join("log.txt"),
                library: d.join("library.json"),
                clips: d.join("clips"),
                window_class: window_class(Some(&d)),
            });
        }
        let local = known(&FOLDERID_LocalAppData)?.join("Kept");
        let roaming = known(&FOLDERID_RoamingAppData)?.join("Kept");
        Some(Self {
            settings: roaming.join("settings.toml"),
            library: roaming.join("library.json"),
            buffer: local.join("buffer"),
            icons: local.join("icons"),
            shared: local.join("shared"),
            log: local.join("log.txt"),
            clips: known(&FOLDERID_Videos)?.join("Kept"),
            window_class: window_class(None),
        })
    }
}
