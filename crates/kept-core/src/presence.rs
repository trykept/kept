//! What the user's Discord profile says about Kept, if the user wants it to.

use crate::settings::DiscordStatus;
use crate::tr;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const DOWNLOAD: &str = "https://github.com/trykept/kept/releases/latest";
pub const WEBSITE: &str = "https://trykept.github.io/";
/// Discord fetches it from there.
pub const PICTURE: &str = "https://trykept.github.io/img/discord.png";

/// What the user does in Kept's window, which tells the recorder. Never a clip's title.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Doing {
    Library,
    Settings,
    Clip { game: Option<String> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Presence {
    /// What friends read in their list, after “Playing”.
    pub name: String,
    pub details: String,
    pub state: String,
    /// Seconds since 1970.
    pub since: u64,
}

/// Why a friend would want Kept too. Each time Kept or a game starts, another one.
fn why(since: u64) -> String {
    match since % 3 {
        0 => tr!("No ads, no watermark, no account"),
        1 => tr!("My clips train nobody's AI"),
        _ => tr!("Like Medal, without the bloat"),
    }
}

/// `game` is the one being played and when it began, `kept` when Kept began.
pub fn presence(
    wanted: DiscordStatus,
    game: Option<(&str, u64)>,
    doing: Option<&Doing>,
    kept: u64,
) -> Option<Presence> {
    let own =
        |details: String| Some(Presence { name: "Kept".into(), details, state: why(kept), since: kept });
    match (wanted, game, doing) {
        (DiscordStatus::Off, ..) | (DiscordStatus::Playing, None, _) => None,
        (_, Some((game, since)), _) => Some(Presence {
            name: tr!("{} with Kept", game),
            details: tr!("Keeping the best plays"),
            state: why(since),
            since,
        }),
        (_, _, None) => own(tr!("Idle")),
        (_, _, Some(Doing::Library)) => own(tr!("Looking at clips")),
        (_, _, Some(Doing::Settings)) => own(tr!("In the settings")),
        (_, _, Some(Doing::Clip { game: Some(g) })) => own(tr!("Watching a {} clip", g)),
        (_, _, Some(Doing::Clip { game: None })) => own(tr!("Watching a clip")),
    }
}

impl Presence {
    /// As Discord wants it. Some versions of Discord always show the app's own name, and then
    /// the name takes the line below.
    pub fn activity(&self, named: bool) -> Value {
        let cut = |s: &str| s.chars().take(120).collect::<String>();
        let mut all = json!({
            "type": 0,
            "name": cut(&self.name),
            "details": cut(&self.details),
            "state": cut(&self.state),
            "timestamps": { "start": self.since },
            "assets": { "large_image": PICTURE, "large_text": "Kept" },
            "buttons": [
                { "label": tr!("Download Kept"), "url": DOWNLOAD },
                { "label": tr!("Website"), "url": WEBSITE },
            ],
        });
        if !named && self.name != "Kept" {
            all["details"] = cut(&self.name).into();
        }
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use DiscordStatus::*;

    const GAME: Option<(&str, u64)> = Some(("Rocket League", 50));

    fn says(
        wanted: DiscordStatus,
        game: Option<(&str, u64)>,
        doing: Option<Doing>,
    ) -> Option<(String, String, u64)> {
        presence(wanted, game, doing.as_ref(), 7).map(|p| (p.name, p.details, p.since))
    }

    fn line(name: &str, details: &str, since: u64) -> Option<(String, String, u64)> {
        Some((name.into(), details.into(), since))
    }

    const PLAYING: (&str, &str) = ("Rocket League with Kept", "Keeping the best plays");

    #[test]
    fn nothing_unless_wanted() {
        assert_eq!(says(Off, GAME, Some(Doing::Library)), None);
        assert_eq!(says(Playing, None, Some(Doing::Library)), None);
        assert_eq!(says(Playing, GAME, None), line(PLAYING.0, PLAYING.1, 50));
    }

    #[test]
    fn always_says_what_goes_on() {
        assert_eq!(says(Always, None, None), line("Kept", "Idle", 7));
        assert_eq!(says(Always, GAME, Some(Doing::Library)), line(PLAYING.0, PLAYING.1, 50));
        assert_eq!(says(Always, None, Some(Doing::Settings)), line("Kept", "In the settings", 7));
        let clip = |g: Option<&str>| Some(Doing::Clip { game: g.map(String::from) });
        assert_eq!(says(Always, None, clip(Some("Dota 2"))), line("Kept", "Watching a Dota 2 clip", 7));
        assert_eq!(says(Always, None, clip(None)), line("Kept", "Watching a clip", 7));
    }

    #[test]
    fn a_reason_stays_until_something_starts_again() {
        let why = |since| presence(Playing, Some(("a", since)), None, 0).unwrap().state;
        assert_eq!(why(50), why(50));
        assert_eq!(std::collections::BTreeSet::from([why(50), why(51), why(52)]).len(), 3);
    }

    #[test]
    fn a_discord_without_names_shows_it_below() {
        let p = presence(Playing, Some((&"ñ".repeat(300), 1)), None, 0).unwrap();
        let a = p.activity(false);
        assert_eq!(a["name"].as_str().unwrap().chars().count(), 120);
        assert_eq!(a["details"], a["name"]);
        assert_eq!(p.activity(true)["details"], PLAYING.1);
        assert_eq!(a["assets"]["large_image"], PICTURE);
    }
}
