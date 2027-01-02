//! Decisions the tray program makes, apart from Windows so they can be tested.

use kept_core::mp4::Interrupted;
use kept_core::tr;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Looks in a row before another game takes over, about 20 seconds.
const LOOKS_TO_SWITCH: u32 = 10;

#[derive(Debug, Clone, PartialEq)]
pub struct Running {
    pub game: String,
    pub pid: u32,
    /// Only for comparing with another. None when Windows will not tell.
    pub started: Option<u64>,
}

/// Whether to record the game in front instead of the current one. `looks` counts how often
/// in a row it was in front, this time included.
pub fn should_switch(current: &Running, front: &Running, looks: u32) -> bool {
    if front.pid == current.pid {
        return false;
    }
    match (current.started, front.started) {
        // Launchers often stay open next to the game they started.
        (Some(c), Some(f)) if front.game == current.game => f > c,
        _ => looks >= LOOKS_TO_SWITCH,
    }
}

/// The program in front that is no game, as far as Kept can tell. Windows lists a new game only
/// some seconds after it starts, so Kept asks again, less and less often.
#[derive(Debug, Default)]
pub struct NotAGame {
    pid: u32,
    wait: Duration,
    again: Option<Instant>,
}

impl NotAGame {
    const FIRST: Duration = Duration::from_secs(2);
    const LONGEST: Duration = Duration::from_secs(30);

    /// Whether it is time to find out what this program is.
    pub fn ask(&self, pid: u32, now: Instant) -> bool {
        pid != self.pid || self.again.is_none_or(|a| now >= a)
    }

    pub fn set(&mut self, pid: u32, now: Instant) {
        self.wait =
            if pid == self.pid { (self.wait * 2).clamp(Self::FIRST, Self::LONGEST) } else { Self::FIRST };
        self.pid = pid;
        self.again = Some(now + self.wait);
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Shown {
    /// Neither hidden nor minimized.
    pub visible: bool,
    pub area: i64,
}

/// Whether to record the game's window in front instead of the recorded one, which is None
/// when it was closed.
pub fn should_use_window(recorded: Option<Shown>, front: Shown) -> bool {
    let useful = front.visible && front.area > 0;
    useful && recorded.is_none_or(|r| !r.visible || r.area < front.area / 2)
}

/// What to tell the user about clips that a crash interrupted.
pub fn recovery_message(found: &Interrupted) -> Option<String> {
    let name = |p: &PathBuf| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut lines = vec![];
    match &found.recovered[..] {
        [] => {}
        [one] => lines.push(tr!("A clip that was interrupted last time has been recovered: {}", name(one))),
        more => lines.push(tr!("{} clips that were interrupted last time have been recovered.", more.len())),
    }
    match &found.incomplete[..] {
        [] => {}
        [one] => lines.push(tr!("A clip was cut off while saving and may not play: {}", name(one))),
        more => {
            let names: Vec<_> = more.iter().map(name).collect();
            lines.push(tr!(
                "{} clips were cut off while saving and may not play: {}",
                more.len(),
                names.join(", ")
            ));
        }
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running(game: &str, pid: u32, started: u64) -> Running {
        Running { game: game.into(), pid, started: Some(started) }
    }

    #[test]
    fn a_launcher_gives_way_to_its_game_but_not_back() {
        let (launcher, game) = (running("dota", 1, 100), running("dota", 2, 200));
        assert!(should_switch(&launcher, &game, 1));
        assert!(!should_switch(&game, &launcher, 1_000));
        assert!(!should_switch(&game, &game, 1_000));
    }

    #[test]
    fn a_program_that_is_no_game_yet_is_asked_about_again() {
        let (start, s) = (Instant::now(), Duration::from_secs);
        let mut no = NotAGame::default();
        assert!(no.ask(7, start));
        no.set(7, start);
        assert!(!no.ask(7, start + s(1)));
        // Windows lists a new game some seconds after it starts.
        assert!(no.ask(7, start + s(2)));
        no.set(7, start + s(2));
        assert!(!no.ask(7, start + s(5)) && no.ask(7, start + s(6)));
        for n in 0..20 {
            no.set(7, start + s(100 * n));
        }
        let last = start + s(1_900);
        assert!(!no.ask(7, last + s(29)) && no.ask(7, last + s(30)));
        // Another program is asked about at once.
        assert!(no.ask(8, last));
        no.set(8, last);
        assert!(no.ask(8, last + s(2)));
    }

    #[test]
    fn a_short_look_at_another_game_changes_nothing() {
        let (a, b) = (running("dota", 1, 100), running("chess", 2, 50));
        assert!(!should_switch(&a, &b, 9));
        assert!(should_switch(&a, &b, 10));
    }

    #[test]
    fn unknown_start_times_need_a_longer_look() {
        let (a, mut b) = (running("dota", 1, 100), running("dota", 2, 200));
        b.started = None;
        assert!(!should_switch(&a, &b, 9));
        assert!(should_switch(&a, &b, 10));
    }

    #[test]
    fn the_main_window_wins() {
        let shown = |visible, area| Shown { visible, area };
        let (splash, main) = (shown(true, 300_000), shown(true, 2_000_000));
        assert!(should_use_window(None, splash));
        assert!(should_use_window(Some(splash), main));
        assert!(should_use_window(Some(shown(false, 2_000_000)), splash));
        // A dialog, or a second window of about the same size.
        assert!(!should_use_window(Some(main), splash));
        assert!(!should_use_window(Some(main), shown(true, 2_100_000)));
        assert!(!should_use_window(None, shown(false, 2_000_000)));
        assert!(!should_use_window(None, shown(true, 0)));
    }

    #[test]
    fn recovery_says_what_really_happened() {
        let found = |r: &[&str], i: &[&str]| Interrupted {
            recovered: r.iter().map(Into::into).collect(),
            incomplete: i.iter().map(Into::into).collect(),
        };
        assert_eq!(recovery_message(&found(&[], &[])), None);
        let one = recovery_message(&found(&["c/a.mp4"], &[])).unwrap();
        assert!(one.contains("recovered") && one.contains("a.mp4"), "{one}");
        let bad = recovery_message(&found(&[], &["c/b.mp4.incomplete"])).unwrap();
        assert!(!bad.contains("recovered") && bad.contains("b.mp4.incomplete"), "{bad}");
        let both = recovery_message(&found(&["a.mp4", "c.mp4"], &["b.mp4.incomplete"])).unwrap();
        assert!(both.contains("2 clips") && both.contains("b.mp4.incomplete"), "{both}");
    }
}
