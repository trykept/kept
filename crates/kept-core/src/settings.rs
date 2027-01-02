//! User settings, stored as a TOML file.

use crate::tr;
use crate::types::VideoCodec;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

pub const MIN_SECONDS: u32 = 15;
pub const MAX_SECONDS: u32 = 1_200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CaptureMode {
    Off,
    Manual,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hotkey {
    pub keys: String,
    pub seconds: u32,
}

/// Keys for everything besides clips. An empty one is off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Keys {
    /// Starts and stops a long recording of the game.
    pub long: String,
    /// Starts and stops a recording of the desktop.
    pub desktop: String,
    pub screenshot: String,
}

impl Default for Keys {
    fn default() -> Self {
        Self { long: "Ctrl+F8".into(), desktop: "Alt+F8".into(), screenshot: "Shift+F8".into() }
    }
}

/// How good and how large clips are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Quality {
    Featherweight,
    #[default]
    SweetSpot,
    Showpiece,
    NoLimits,
    /// Uses `bitrate_mbps`.
    Custom,
}

impl Quality {
    /// The level asked of the encoder, from 1 to 100. Measured on NVIDIA and AMD chips.
    pub fn level(self) -> Option<u32> {
        match self {
            Self::Featherweight => Some(60),
            Self::SweetSpot => Some(75),
            Self::Showpiece => Some(85),
            Self::NoLimits => Some(97),
            Self::Custom => None,
        }
    }

    /// The bitrate in Mbps for encoders that cannot aim for a quality.
    pub fn fallback_mbps(self, custom: u32) -> u32 {
        match self {
            Self::Featherweight => 6,
            Self::SweetSpot => 12,
            Self::Showpiece => 20,
            Self::NoLimits => 50,
            Self::Custom => custom,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoSettings {
    pub quality: Quality,
    pub height: u32,
    pub fps: u32,
    pub bitrate_mbps: u32,
    pub codec: VideoCodec,
}

impl Default for VideoSettings {
    fn default() -> Self {
        Self { quality: Quality::SweetSpot, height: 1080, fps: 60, bitrate_mbps: 20, codec: VideoCodec::H264 }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSettings {
    /// Part of a device name. The system's default microphone when not set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub microphone: Option<String>,
    pub record_microphone: bool,
    pub mic_mono: bool,
    /// Takes noise out of the microphone's sound.
    pub isolate_voice: bool,
    /// Programs whose sound is never recorded.
    pub never_record: Vec<String>,
    /// Programs treated as voice chat.
    pub voice_apps: Vec<String>,
}

/// Programs that people talk with. Those that are not on a PC do nothing there.
pub const VOICE_APPS: [&str; 27] = [
    "discord",
    "discordptb",
    "discordcanary",
    "vesktop",
    "steamwebhelper",
    "teamspeak",
    "ts3client_win64",
    "ts3client_win32",
    "mumble",
    "guilded",
    "element",
    "skype",
    "zoom",
    "ms-teams",
    "teams",
    "slack",
    "telegram",
    "whatsapp",
    "whatsapp.root",
    "signal",
    "viber",
    "line",
    "wechat",
    "ciscocollabhost",
    "kook",
    "stoat-desktop",
    "revolt-desktop",
];
/// What the first version knew.
const OLD_VOICE_APPS: [&str; 5] = ["discord", "teamspeak", "ts3client_win64", "mumble", "steamwebhelper"];

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            microphone: None,
            record_microphone: true,
            mic_mono: true,
            isolate_voice: true,
            never_record: vec![],
            voice_apps: VOICE_APPS.map(String::from).to_vec(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GameOverride {
    /// Length of the first hotkey's clips in this game.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video: Option<VideoSettings>,
}

/// Which plays in Rocket League are saved by themselves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RocketLeaguePlays {
    pub on: bool,
    /// The user was asked, and said yes or no.
    pub asked: bool,
    pub goals: bool,
    pub assists: bool,
    pub saves: bool,
    pub demolitions: bool,
}

impl Default for RocketLeaguePlays {
    fn default() -> Self {
        Self { on: false, asked: false, goals: true, assists: true, saves: true, demolitions: false }
    }
}

/// Clips of what happens in a game, saved without pressing a key.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Plays {
    pub rocket_league: RocketLeaguePlays,
}

/// Everything the user reads is in the same language as the system.
pub const AUTO: &str = "auto";

/// When the user's Discord profile shows Kept.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiscordStatus {
    #[default]
    Off,
    /// Only while a game is being played.
    Playing,
    /// Whenever Kept runs, with what the user does in it.
    Always,
}

// Simple values come before tables, as TOML requires.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub clip_dir: PathBuf,
    /// A code of `texts::LANGUAGES`, or `AUTO`.
    pub language: String,
    pub mode: CaptureMode,
    pub after_hotkey_seconds: u32,
    pub record_desktop: bool,
    pub start_with_system: bool,
    /// Short messages over the game.
    pub messages: bool,
    /// Sounds for the same things.
    pub sounds: bool,
    pub discord: DiscordStatus,
    /// Gets newer versions by itself.
    pub update: bool,
    /// Extra programs to treat as games: a file name or a full path.
    pub extra_games: Vec<String>,
    pub hotkeys: Vec<Hotkey>,
    pub keys: Keys,
    pub video: VideoSettings,
    pub audio: AudioSettings,
    pub plays: Plays,
    /// Keyed by the game's folder name in lower case.
    pub games: BTreeMap<String, GameOverride>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            clip_dir: PathBuf::new(),
            language: AUTO.into(),
            mode: CaptureMode::Manual,
            after_hotkey_seconds: 0,
            record_desktop: false,
            start_with_system: false,
            messages: true,
            sounds: true,
            discord: DiscordStatus::Off,
            update: true,
            extra_games: vec![],
            hotkeys: vec![Hotkey { keys: "F8".into(), seconds: 30 }],
            keys: Keys::default(),
            video: VideoSettings::default(),
            audio: AudioSettings::default(),
            plays: Plays::default(),
            games: BTreeMap::new(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("{}", tr!("the settings file has a mistake: {}", .0))]
    Invalid(String),
    #[error("{}", tr!("the settings file cannot be read: {}", .0))]
    Io(#[from] io::Error),
}

impl Settings {
    /// Returns the settings and a message for each value that had to be changed.
    pub fn load(path: &Path) -> Result<(Self, Vec<String>), SettingsError> {
        let mut s: Self = match std::fs::read_to_string(path) {
            // Notepad may add an invisible mark at the start.
            Ok(text) => toml::from_str(text.trim_start_matches('\u{feff}'))
                .map_err(|e| SettingsError::Invalid(e.to_string()))?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Self::default(),
            Err(e) => return Err(e.into()),
        };
        // Kept is closed by those who want no recording. Older versions had a switch for it, whose
        // place is gone. A single game can still be left out.
        if s.mode == CaptureMode::Off {
            s.mode = CaptureMode::Manual;
        }
        // A list that nobody changed grows with Kept's own.
        if s.audio.voice_apps == OLD_VOICE_APPS {
            s.audio.voice_apps = VOICE_APPS.map(String::from).to_vec();
        }
        let mut warnings = vec![];
        s.limit(&mut warnings);
        Ok((s, warnings))
    }

    fn limit(&mut self, warnings: &mut Vec<String>) {
        let mut fix = |what: String, v: &mut u32, min: u32, max: u32| {
            let ok = (*v).clamp(min, max);
            if ok != *v {
                warnings.push(tr!("{} was {}, which is out of range. Using {}.", what, v, ok));
                *v = ok;
            }
        };
        for h in &mut self.hotkeys {
            fix(tr!("Clip length for {}", h.keys), &mut h.seconds, MIN_SECONDS, MAX_SECONDS);
        }
        fix(tr!("Recording after the hotkey"), &mut self.after_hotkey_seconds, 0, 30);
        let mut video = |of: &str, v: &mut VideoSettings| {
            fix(tr!("Video height{}", of), &mut v.height, 360, 2160);
            fix(tr!("Frame rate{}", of), &mut v.fps, 15, 240);
            fix(tr!("Bitrate{}", of), &mut v.bitrate_mbps, 1, 150);
        };
        video("", &mut self.video);
        for (game, o) in &mut self.games {
            if let Some(v) = &mut o.video {
                video(&tr!(" for {}", game), v);
            }
        }
        for (game, o) in &mut self.games {
            if let Some(v) = &mut o.seconds {
                fix(tr!("Clip length for {}", game), v, MIN_SECONDS, MAX_SECONDS);
            }
        }
    }

    /// Writes to a temporary file first, so a crash cannot leave half a file.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text = toml::to_string_pretty(self).map_err(io::Error::other)?;
        let tmp = path.with_extension("toml.new");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, path)
    }

    /// The buffer has to be long enough for the longest hotkey.
    pub fn buffer_seconds(&self) -> u32 {
        self.hotkeys.iter().map(|h| h.seconds).max().unwrap_or(30)
    }

    pub fn for_game(&self, id: &str) -> Self {
        let mut s = self.clone();
        let Some(o) = self.games.get(id) else { return s };
        if let (Some(seconds), Some(h)) = (o.seconds, s.hotkeys.first_mut()) {
            h.seconds = seconds;
        }
        if let Some(v) = &o.video {
            s.video = v.clone();
        }
        match o.enabled {
            Some(false) => s.mode = CaptureMode::Off,
            Some(true) => s.mode = CaptureMode::Manual,
            None => {}
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn load_text(text: &str) -> Result<(Settings, Vec<String>), SettingsError> {
        let dir = TempDir::new().unwrap();
        let p = dir.path().join("settings.toml");
        std::fs::write(&p, text).unwrap();
        let r = Settings::load(&p);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), text, "loading must not change the file");
        r
    }

    #[test]
    fn missing_file_gives_defaults() {
        let dir = TempDir::new().unwrap();
        let (s, warnings) = Settings::load(&dir.path().join("none.toml")).unwrap();
        assert_eq!(s, Settings::default());
        assert!(warnings.is_empty());
        assert_eq!(s.mode, CaptureMode::Manual);
        assert_eq!(s.hotkeys, [Hotkey { keys: "F8".into(), seconds: 30 }]);
        assert_eq!((s.video.height, s.video.fps, s.video.bitrate_mbps), (1080, 60, 20));
        assert_eq!(s.video.codec, VideoCodec::H264);
        assert!(!s.record_desktop);
    }

    #[test]
    fn save_then_load_is_equal() {
        let dir = TempDir::new().unwrap();
        let p = dir.path().join("new folder").join("settings.toml");
        let mut s = Settings { after_hotkey_seconds: 5, ..Default::default() };
        s.games.insert("dota 2".into(), GameOverride { seconds: Some(60), ..Default::default() });
        s.plays.rocket_league.on = true;
        s.save(&p).unwrap();
        assert_eq!(Settings::load(&p).unwrap(), (s, vec![]));
    }

    #[test]
    fn partial_file_keeps_other_defaults() {
        let (s, _) = load_text("[video]\nfps = 30\n").unwrap();
        assert_eq!(s.video.fps, 30);
        assert_eq!(s.video.height, 1080);
    }

    #[test]
    fn out_of_range_values_are_limited_with_a_warning() {
        let (s, w) =
            load_text("[[hotkeys]]\nkeys='F8'\nseconds=5\n[[hotkeys]]\nkeys='F9'\nseconds=5000\n").unwrap();
        assert_eq!(s.hotkeys.iter().map(|h| h.seconds).collect::<Vec<_>>(), [15, 1200]);
        assert_eq!(w.len(), 2, "{w:?}");
    }

    #[test]
    fn broken_file_is_an_error_and_is_not_overwritten() {
        assert!(matches!(load_text("mode = ["), Err(SettingsError::Invalid(_))));
    }

    #[test]
    fn nothing_is_saved_by_itself_until_the_user_says_so() {
        let r = Settings::default().plays.rocket_league;
        assert!(!r.on && !r.asked);
        let (s, _) = load_text("[plays.rocket-league]\ngoals = false\n").unwrap();
        assert!(!s.plays.rocket_league.on && !s.plays.rocket_league.goals && s.plays.rocket_league.saves);
    }

    #[test]
    fn buffer_covers_longest_hotkey() {
        let mut s = Settings::default();
        assert_eq!(s.buffer_seconds(), 30);
        s.hotkeys.push(Hotkey { keys: "Shift+F8".into(), seconds: 120 });
        assert_eq!(s.buffer_seconds(), 120);
    }

    #[test]
    fn game_override_applies_only_to_that_game() {
        let mut s = Settings::default();
        let video = VideoSettings { fps: 120, ..Default::default() };
        let o = GameOverride { seconds: Some(60), video: Some(video), enabled: Some(false) };
        s.games.insert("dota 2".into(), o);
        let dota = s.for_game("dota 2");
        assert_eq!((dota.hotkeys[0].seconds, dota.video.fps, dota.mode), (60, 120, CaptureMode::Off));
        assert_eq!(s.for_game("cs2"), s);
    }

    #[test]
    fn an_untouched_list_of_voice_apps_grows() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("settings.toml");
        let load = |list: &[&str]| {
            std::fs::write(&path, format!("[audio]\nvoice_apps = {list:?}\n")).unwrap();
            Settings::load(&path).unwrap().0.audio.voice_apps
        };
        assert_eq!(load(&OLD_VOICE_APPS), VOICE_APPS);
        assert_eq!(load(&["discord"]), ["discord"]);
    }

    #[test]
    fn recording_cannot_stay_off_for_every_game() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("settings.toml");
        std::fs::write(&path, "mode = \"off\"\n[games.chess]\nenabled = false\n").unwrap();
        let s = Settings::load(&path).unwrap().0;
        assert_eq!(s.mode, CaptureMode::Manual);
        assert_eq!(s.for_game("chess").mode, CaptureMode::Off);
    }

    #[test]
    fn files_from_before_quality_presets_get_the_recommended_one() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("s.toml");
        std::fs::write(&path, "[video]\nheight = 720\nbitrate_mbps = 20\n").unwrap();
        let (s, _) = Settings::load(&path).unwrap();
        assert_eq!((s.video.quality, s.video.height), (Quality::SweetSpot, 720));
        std::fs::write(&path, "[video]\nquality = \"no-limits\"\n").unwrap();
        assert_eq!(Settings::load(&path).unwrap().0.video.quality, Quality::NoLimits);
    }
}
