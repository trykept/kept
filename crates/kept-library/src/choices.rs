//! Which apps are heard in a clip, and how loud.

use kept_core::mixer::default_in_mix;
use kept_core::{SourceInfo, SourceKind};
use serde::{Deserialize, Serialize};

pub const MAX_VOLUME: u32 = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sound {
    pub on: bool,
    /// Percent.
    pub volume: u32,
}

impl Sound {
    pub fn gain(self) -> f32 {
        if self.on {
            self.volume.min(MAX_VOLUME) as f32 / 100.0
        } else {
            0.0
        }
    }
}

/// What a clip sounds like when it has just been recorded. `apps` are all tracks but the mix.
pub fn recorded(apps: &[SourceInfo]) -> Vec<Sound> {
    apps.iter().map(|a| Sound { on: default_in_mix(a.kind), volume: 100 }).collect()
}

/// A choice the user saved, by app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Saved {
    pub name: String,
    pub apps: Vec<(String, u32)>,
}

/// How a saved choice recognises an app in other clips. Every game counts as the same.
fn key(a: &SourceInfo) -> String {
    match a.kind {
        SourceKind::App | SourceKind::VoiceChat => a.exe.as_ref().unwrap_or(&a.name).to_lowercase(),
        kind => format!("{kind:?}").to_lowercase(),
    }
}

impl Saved {
    pub fn new(name: &str, apps: &[SourceInfo], sounds: &[Sound]) -> Self {
        let on = apps.iter().zip(sounds).filter(|(_, s)| s.on);
        Self { name: name.into(), apps: on.map(|(a, s)| (key(a), s.volume)).collect() }
    }

    pub fn apply(&self, apps: &[SourceInfo]) -> Vec<Sound> {
        let find = |a| self.apps.iter().find(|(k, _)| *k == key(a)).map(|(_, v)| *v);
        apps.iter().map(|a| Sound { on: find(a).is_some(), volume: find(a).unwrap_or(100) }).collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltIn {
    /// The game, voice chat and microphone.
    Recorded,
    Game,
    GameAndChat,
    Everything,
}

impl BuiltIn {
    /// The ones that make a difference in this clip.
    pub fn useful(apps: &[SourceInfo]) -> Vec<Self> {
        let mut out: Vec<(Self, Vec<Sound>)> = vec![];
        for b in [Self::Recorded, Self::Game, Self::GameAndChat, Self::Everything] {
            let sounds = b.apply(apps);
            if sounds.iter().any(|s| s.on) && !out.iter().any(|(_, o)| *o == sounds) {
                out.push((b, sounds));
            }
        }
        out.into_iter().map(|(b, _)| b).collect()
    }

    pub fn apply(self, apps: &[SourceInfo]) -> Vec<Sound> {
        let on = |k| match self {
            Self::Recorded => default_in_mix(k),
            Self::Game => k == SourceKind::Game,
            Self::GameAndChat => matches!(k, SourceKind::Game | SourceKind::VoiceChat),
            // All system sound repeats the other apps.
            Self::Everything => k != SourceKind::AllSystem,
        };
        apps.iter().map(|a| Sound { on: on(a.kind), volume: 100 }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kept_core::SourceId;

    fn app(kind: SourceKind, name: &str) -> SourceInfo {
        SourceInfo { id: SourceId(1), kind, name: name.into(), exe: Some(format!("{name}.exe")) }
    }

    fn clip() -> Vec<SourceInfo> {
        use SourceKind::*;
        vec![app(Game, "Dota 2"), app(VoiceChat, "Discord"), app(Microphone, "Mic"), app(App, "Spotify")]
    }

    fn on(s: &[Sound]) -> Vec<bool> {
        s.iter().map(|s| s.on).collect()
    }

    #[test]
    fn built_in_choices() {
        let c = clip();
        assert_eq!(on(&recorded(&c)), [true, true, true, false]);
        assert_eq!(on(&BuiltIn::Game.apply(&c)), [true, false, false, false]);
        assert_eq!(on(&BuiltIn::GameAndChat.apply(&c)), [true, true, false, false]);
        assert_eq!(on(&BuiltIn::Everything.apply(&c)), [true; 4]);
        assert_eq!(BuiltIn::useful(&c).len(), 4);
        // With only a game, every choice is the same.
        assert_eq!(BuiltIn::useful(&c[..1]), [BuiltIn::Recorded]);
    }

    #[test]
    fn a_saved_choice_works_in_another_game() {
        let c = clip();
        let mut s = BuiltIn::Game.apply(&c);
        s[3] = Sound { on: true, volume: 40 };
        let saved = Saved::new("Music", &c, &s);
        let other =
            [app(SourceKind::App, "spotify"), app(SourceKind::Game, "Chess"), app(SourceKind::App, "x")];
        let got = saved.apply(&other);
        assert_eq!(on(&got), [true, true, false]);
        assert_eq!(got[0].volume, 40);
    }

    #[test]
    fn muted_means_silent_at_any_volume() {
        assert_eq!(Sound { on: false, volume: 100 }.gain(), 0.0);
        assert_eq!(Sound { on: true, volume: 50 }.gain(), 0.5);
        assert_eq!(Sound { on: true, volume: 9_999 }.gain(), 2.0);
    }
}
