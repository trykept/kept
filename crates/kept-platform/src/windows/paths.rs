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
    /// A newer Kept, until it is installed.
    pub update: PathBuf,
    pub log: PathBuf,
    /// Where Rocket League keeps the file that lets other programs listen to it.
    pub rocket_league: PathBuf,
    /// What Kept changed in games, to be able to undo it.
    pub changed: PathBuf,
    /// Exists while Kept wants to know whether to save clips of Rocket League by itself.
    pub question: PathBuf,
    /// Favorites, titles and app sounds.
    pub library: PathBuf,
    /// Where clips go for a link, with the user's keys, which only their account can read.
    pub links: PathBuf,
    /// Used when the settings do not name a folder.
    pub clips: PathBuf,
    pub window_class: String,
}

const ROCKET_LEAGUE: &str = "My Games/Rocket League/TAGame/Config/TAStatsAPI.ini";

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
                update: d.join("update"),
                log: d.join("log.txt"),
                rocket_league: d.join("Documents").join(ROCKET_LEAGUE),
                changed: d.join("changed"),
                question: d.join("ask-rocket-league"),
                library: d.join("library.json"),
                links: d.join("links.json"),
                clips: d.join("clips"),
                window_class: window_class(Some(&d)),
            });
        }
        let local = known(&FOLDERID_LocalAppData)?.join("Kept");
        let roaming = known(&FOLDERID_RoamingAppData)?.join("Kept");
        Some(Self {
            settings: roaming.join("settings.toml"),
            library: roaming.join("library.json"),
            links: roaming.join("links.json"),
            buffer: local.join("buffer"),
            icons: local.join("icons"),
            shared: local.join("shared"),
            update: local.join("update"),
            log: local.join("log.txt"),
            rocket_league: known(&FOLDERID_Documents)?.join(ROCKET_LEAGUE),
            changed: roaming.join("changed"),
            question: roaming.join("ask-rocket-league"),
            clips: known(&FOLDERID_Videos)?.join("Kept"),
            window_class: window_class(None),
        })
    }
}
