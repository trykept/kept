//! What the recorder is doing, as the window shows it.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Off,
    Waiting,
    Starting(String),
    Recording(String),
    Problem(String),
}

/// Everything the recorder is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub status: Status,
    /// A long recording of the game is going on.
    pub long: bool,
    /// The desktop is being recorded.
    pub desktop: bool,
}

const LONG: &str = "+long";
const DESKTOP: &str = "+desktop";

impl Report {
    /// The recorder keeps this as the title of its hidden window, which others can read freely.
    pub fn to_title(&self) -> String {
        let title = self.status.to_title();
        let (kind, game) = title.split_once(':').unwrap_or((&title, ""));
        let (long, desktop) = (if self.long { LONG } else { "" }, if self.desktop { DESKTOP } else { "" });
        format!("{kind}{long}{desktop}:{game}")
    }

    pub fn from_title(title: &str) -> Option<Self> {
        let (kind, game) = title.split_once(':')?;
        let (plain, desktop) = kind.strip_suffix(DESKTOP).map_or((kind, false), |k| (k, true));
        let (plain, long) = plain.strip_suffix(LONG).map_or((plain, false), |k| (k, true));
        Some(Self { status: Status::from_title(&format!("{plain}:{game}"))?, long, desktop })
    }
}

impl Status {
    fn to_title(&self) -> String {
        match self {
            Self::Off => "Kept off:".into(),
            Self::Waiting => "Kept waiting:".into(),
            Self::Starting(g) => format!("Kept starting:{g}"),
            Self::Recording(g) => format!("Kept recording:{g}"),
            Self::Problem(g) => format!("Kept problem:{g}"),
        }
    }

    fn from_title(title: &str) -> Option<Self> {
        let (kind, game) = title.strip_prefix("Kept ")?.split_once(':')?;
        Some(match kind {
            "off" => Self::Off,
            "waiting" => Self::Waiting,
            "starting" => Self::Starting(game.into()),
            "recording" => Self::Recording(game.into()),
            "problem" => Self::Problem(game.into()),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Status::*;
    use super::*;

    #[test]
    fn titles_hold_the_status() {
        for s in [Off, Waiting, Starting("A: B".into()), Recording("Dota 2".into()), Problem("ñ:".into())] {
            for (long, desktop) in [(false, false), (true, false), (false, true), (true, true)] {
                let r = Report { status: s.clone(), long, desktop };
                assert_eq!(Report::from_title(&r.to_title()), Some(r));
            }
        }
        for t in ["", "Kept", "Kept recording", "other: x"] {
            assert_eq!(Report::from_title(t), None, "{t}");
        }
    }
}
