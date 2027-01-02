//! Clips that are saved by themselves: what happened in a game, and which part to keep.

pub mod rocket_league;
pub mod setup;

use crate::{tr, Micros};
use serde::{Deserialize, Serialize};

const S: Micros = 1_000_000;
/// Kept from before the first play of a clip.
const BEFORE: Micros = 20 * S;
const AFTER: Micros = 8 * S;
/// Plays this close together share a clip.
const GAP: Micros = 10 * S;
/// Longer clips would need more memory all the time.
const LONGEST: Micros = 45 * S;
/// Footage a recording must hold for these clips, in seconds.
pub const FOOTAGE: u32 = ((LONGEST + GAP) / S) as u32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Play {
    Demolition,
    Assist,
    Save,
    Goal,
    EpicSave,
    OvertimeGoal,
    HatTrick,
}

impl Play {
    /// The clip is named after its best play.
    fn worth(self) -> u32 {
        match self {
            Self::Demolition => 1,
            Self::Assist => 2,
            Self::Save => 3,
            Self::Goal => 4,
            Self::EpicSave => 5,
            Self::OvertimeGoal => 6,
            Self::HatTrick => 7,
        }
    }
}

/// Why a clip was saved. It is written into the clip's file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Highlight {
    pub play: Play,
    pub count: u32,
}

impl Highlight {
    pub fn label(self) -> String {
        let n = self.count;
        match (self.play, n > 1) {
            (Play::Demolition, false) => tr!("Demolition"),
            (Play::Demolition, true) => tr!("{} demolitions", n),
            (Play::Assist, false) => tr!("Assist"),
            (Play::Assist, true) => tr!("{} assists", n),
            (Play::Save, false) => tr!("Shot saved"),
            (Play::Save, true) => tr!("{} saves", n),
            (Play::Goal, false) => tr!("Goal"),
            (Play::Goal, true) => tr!("{} goals", n),
            (Play::EpicSave, false) => tr!("Epic save"),
            (Play::EpicSave, true) => tr!("{} epic saves", n),
            (Play::OvertimeGoal, _) => tr!("Overtime goal"),
            (Play::HatTrick, _) => tr!("Hat trick"),
        }
    }
}

/// A part of the recording that is worth a clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moment {
    pub start: Micros,
    pub end: Micros,
    pub highlight: Highlight,
}

struct Open {
    first: Micros,
    last: Micros,
    best: Highlight,
}

/// Turns plays into clips, putting those close together in one.
#[derive(Default)]
pub struct Planner {
    open: Option<Open>,
}

impl Planner {
    /// Returns the moment before this one, when the play does not belong to it.
    pub fn add(&mut self, play: Play, at: Micros) -> Option<Moment> {
        if let Some(o) = &mut self.open {
            if at - o.last <= GAP && at + AFTER - (o.first - BEFORE) <= LONGEST {
                o.last = at;
                if play == o.best.play {
                    o.best.count += 1;
                } else if play.worth() > o.best.play.worth() {
                    o.best = Highlight { play, count: 1 };
                }
                return None;
            }
        }
        let before = self.finish();
        self.open = Some(Open { first: at, last: at, best: Highlight { play, count: 1 } });
        before
    }

    /// Returns a moment once nothing more can join it.
    pub fn due(&mut self, now: Micros) -> Option<Moment> {
        self.open.as_ref().is_some_and(|o| now - o.last > GAP).then(|| self.finish())?
    }

    /// Returns what is left when the game ends.
    pub fn finish(&mut self) -> Option<Moment> {
        let o = self.open.take()?;
        Some(Moment { start: o.first - BEFORE, end: o.last + AFTER, highlight: o.best })
    }
}

/// What kind of play it is, in any game. Each kind has one sound, so that a goal here and a kill
/// elsewhere sound the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Saves, assists and the like.
    Support,
    /// What the game is about: a goal, or a kill.
    Score,
    /// What does not happen in every match.
    Special,
}

impl Play {
    pub fn kind(self) -> Kind {
        match self {
            Self::Demolition | Self::Assist | Self::Save => Kind::Support,
            Self::Goal => Kind::Score,
            Self::EpicSave | Self::OvertimeGoal | Self::HatTrick => Kind::Special,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moment(start: i64, end: i64, play: Play, count: u32) -> Option<Moment> {
        Some(Moment { start: start * S, end: end * S, highlight: Highlight { play, count } })
    }

    #[test]
    fn one_play_is_one_clip() {
        let mut p = Planner::default();
        assert_eq!(p.add(Play::Goal, 100 * S), None);
        assert_eq!(p.due(109 * S), None);
        assert_eq!(p.due(111 * S), moment(80, 108, Play::Goal, 1));
        assert_eq!(p.due(200 * S), None);
    }

    #[test]
    fn close_plays_share_a_clip_named_after_the_best() {
        let mut p = Planner::default();
        for (play, at) in [(Play::Save, 100), (Play::Goal, 108), (Play::Goal, 112), (Play::Assist, 115)] {
            assert_eq!(p.add(play, at * S), None);
        }
        assert_eq!(p.due(126 * S), moment(80, 123, Play::Goal, 2));
    }

    #[test]
    fn far_plays_have_their_own() {
        let mut p = Planner::default();
        p.add(Play::Goal, 100 * S);
        assert_eq!(p.add(Play::Save, 115 * S), moment(80, 108, Play::Goal, 1));
        assert_eq!(p.finish(), moment(95, 123, Play::Save, 1));
    }

    #[test]
    fn a_clip_never_grows_past_the_footage() {
        let mut p = Planner::default();
        let all: Vec<_> = (0..20).filter_map(|n| p.add(Play::Save, (100 + n * 5) * S)).collect();
        assert!(all.len() >= 2);
        for m in all {
            assert!(m.end - m.start <= LONGEST);
        }
    }
}
