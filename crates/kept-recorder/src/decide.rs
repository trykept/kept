//! Decisions the tray program makes, apart from Windows so they can be tested.

use kept_core::mp4::Interrupted;
use kept_core::tr;
use std::path::PathBuf;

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
        [one] => lines.push(tr!(
            "A clip that was interrupted last time has been recovered: {}",
            "Se ha recuperado un clip que se interrumpió la última vez: {}",
            name(one)
        )),
        more => lines.push(tr!(
            "{} clips that were interrupted last time have been recovered.",
            "Se han recuperado {} clips que se interrumpieron la última vez.",
            more.len()
        )),
    }
    match &found.incomplete[..] {
        [] => {}
        [one] => lines.push(tr!(
            "A clip was cut off while saving and may not play: {}",
            "Un clip se cortó al guardarse y puede que no se reproduzca: {}",
            name(one)
        )),
        more => {
            let names: Vec<_> = more.iter().map(name).collect();
            lines.push(tr!(
                "{} clips were cut off while saving and may not play: {}",
                "{} clips se cortaron al guardarse y puede que no se reproduzcan: {}",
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
