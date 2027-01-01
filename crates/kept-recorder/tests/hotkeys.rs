//! Hotkeys, and commands sent to a copy that is already running.
#![cfg(windows)]

use kept_platform::paths::window_class;
use kept_recorder::hotkeys::{parse, Hotkeys};
use kept_recorder::window::{Event, Window};
use std::process::{Command, Stdio};
use std::sync::mpsc::channel;
use std::time::Duration;
use tempfile::TempDir;

const ALT: u32 = 1;
const CTRL: u32 = 2;
const SHIFT: u32 = 4;

#[test]
fn parses_hotkeys() {
    assert_eq!(parse("F8"), Ok((0, 0x77)));
    assert_eq!(parse("Shift+F8"), Ok((SHIFT, 0x77)));
    assert_eq!(parse(" ctrl + alt+ r "), Ok((CTRL | ALT, u32::from(b'R'))));
    assert!(parse("Banana").unwrap_err().contains("Banana"));
    assert!(parse("").is_err());
    assert!(parse("Ctrl").is_err());
    assert!(parse("F8+F9").is_err());
}

#[test]
fn keys_used_for_typing_need_a_modifier() {
    for k in ["R", "Shift+R", "Space", "5"] {
        assert!(parse(k).unwrap_err().contains("Ctrl"), "{k}");
    }
}

#[test]
fn taken_hotkey_is_reported_and_others_still_work() {
    let window = Window::new("Kept hotkey test").unwrap();
    let all = "Ctrl+Alt+Shift+";
    let (_first, errors) = Hotkeys::register(&window, &[format!("{all}F20")]);
    assert!(errors.is_empty(), "{errors:?}");
    let other = Window::new("Kept hotkey test 2").unwrap();
    let wanted = [format!("{all}F20"), "Banana".into(), format!("{all}F21")];
    let (second, errors) = Hotkeys::register(&other, &wanted);
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(errors[0].contains("F20") && errors[1].contains("Banana"), "{errors:?}");
    assert_eq!(second.active(), [2]);
}

#[test]
fn second_copy_forwards_and_exits() {
    let data = TempDir::new().unwrap();
    let class = window_class(Some(data.path()));
    let (ready, started) = channel();
    let listener = std::thread::spawn(move || {
        let w = Window::new(&class).unwrap();
        ready.send(()).unwrap();
        [w.next_event(), w.next_event()]
    });
    started.recv_timeout(Duration::from_secs(5)).unwrap();
    for args in [&["save", "45"][..], &["save"]] {
        let mut c = Command::new(env!("CARGO_BIN_EXE_kept"));
        let status = c.args(args).env("KEPT_DATA", data.path()).status().unwrap();
        assert!(status.success());
    }
    let [a, b] = listener.join().unwrap();
    assert!(matches!(a, Some(Event::Save { seconds: Some(45), .. })), "{a:?}");
    assert!(matches!(b, Some(Event::Save { seconds: None, .. })), "{b:?}");
}

#[test]
fn saving_without_a_running_copy_fails() {
    let data = TempDir::new().unwrap();
    for args in [&["save"][..], &["save", "soon"], &["dance"]] {
        let mut c = Command::new(env!("CARGO_BIN_EXE_kept"));
        let c = c.args(args).env("KEPT_DATA", data.path()).stderr(Stdio::null());
        assert!(!c.status().unwrap().success(), "{args:?}");
    }
}
