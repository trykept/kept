//! Installs, updates and removes a made-up Kept in a folder of its own.
#![cfg(windows)]

use kept_core::belongings::Belongings;
use kept_core::settings::{DiscordStatus, Quality, Settings};
use kept_setup::install::*;
use kept_setup::package::{pack, Package};
use kept_setup::remove::{remove, Also, Left};
use std::cell::RefCell;
use std::path::Path;

fn package(dir: &Path, version: &str) -> Package {
    let file = |n: &str| (format!("{n} {version}")).into_bytes();
    let all: Vec<_> = FILES.iter().map(|n| (*n, file(n))).collect();
    let setup = dir.join("setup.exe");
    std::fs::write(&setup, pack(b"the setup itself", &all).unwrap()).unwrap();
    Package::open(&setup).unwrap().unwrap()
}

fn read(places: &Places, name: &str) -> String {
    std::fs::read_to_string(places.programs.join(name)).unwrap_or_default()
}

// One test, since the folder comes from a variable that the whole program shares.
#[test]
fn kept_comes_changes_and_goes() {
    let d = tempfile::tempdir().unwrap();
    std::env::set_var("KEPT_DATA", d.path());
    let places = Places::find().unwrap();
    let paths = &places.paths;
    assert!(places.programs.starts_with(d.path()) && places.name != "Kept");
    assert_eq!(places.installed(), None);

    // New.
    let mut p = package(d.path(), "1");
    let mut seen = vec![];
    copy(&mut p, &places, |f| seen.push(f)).unwrap();
    assert!(seen.is_sorted() && seen.last() == Some(&1.0));
    register(&places, p.size()).unwrap();
    assert_eq!(read(&places, RECORDER), "kept.exe 1");
    assert_eq!(read(&places, REMOVER), "the setup itself");
    assert!(places.shortcut.exists());
    assert_eq!(places.installed().as_deref(), Some(env!("CARGO_PKG_VERSION")));
    let mut s = Settings { discord: DiscordStatus::Playing, ..Default::default() };
    s.video.quality = Quality::Showpiece;
    save_settings(&places, &s).unwrap();
    assert_eq!(Settings::load(&paths.settings).unwrap().0, s);

    // A mistake in the file must not stop the user, nor be lost.
    std::fs::write(&paths.settings, "what = [").unwrap();
    save_settings(&places, &s).unwrap();
    assert_eq!(Settings::load(&paths.settings).unwrap().0, s);
    assert!(d.path().join("settings.broken.toml").exists());

    // Newer, while a program of the old one still runs: its file cannot be written, only moved.
    let busy = places.programs.join(WINDOW);
    std::fs::copy("C:\\Windows\\System32\\ping.exe", &busy).unwrap();
    let mut ping = std::process::Command::new(&busy)
        .args(["-n", "30", "127.0.0.1"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    copy(&mut package(d.path(), "2"), &places, |_| ()).unwrap();
    assert_eq!(
        (read(&places, RECORDER), read(&places, WINDOW)),
        ("kept.exe 2".into(), "kept-library.exe 2".into())
    );
    ping.kill().unwrap();
    ping.wait().unwrap();

    // One that stops half way leaves the old one whole.
    std::fs::remove_file(places.programs.join("LICENSE.txt")).unwrap();
    std::fs::create_dir(places.programs.join("LICENSE.txt.new")).unwrap();
    assert!(copy(&mut package(d.path(), "3"), &places, |_| ()).is_err());
    assert_eq!(read(&places, RECORDER), "kept.exe 2");
    std::fs::remove_dir(places.programs.join("LICENSE.txt.new")).unwrap();

    // Gone, without the clips and the settings.
    let clip = paths.clips.join("clip.mp4");
    for dir in [&paths.clips, &paths.buffer] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(&clip, "clip").unwrap();
    std::fs::write(&paths.library, "{}").unwrap();
    std::fs::write(places.programs.join("mine.txt"), "of the user").unwrap();
    let found = Belongings { clips: vec![clip.clone()], size: 4, ..Default::default() };
    let never = |_: &Path| -> bool { panic!("nothing was to be deleted") };
    assert_eq!(remove(&places, Also::default(), &found, never, |_| ()), Ok(Left::default()));
    assert!(clip.exists() && paths.settings.exists() && paths.library.exists());
    assert!(!paths.buffer.exists() && !places.shortcut.exists());
    assert_eq!(places.installed(), None);
    let rest: Vec<_> = std::fs::read_dir(&places.programs).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(rest, ["mine.txt"]);

    // Gone with everything, except a clip that another program holds.
    copy(&mut package(d.path(), "4"), &places, |_| ()).unwrap();
    std::fs::remove_file(places.programs.join("mine.txt")).unwrap();
    let asked = RefCell::new(vec![]);
    let no = |f: &Path| {
        asked.borrow_mut().push(f.to_path_buf());
        false
    };
    let left = remove(&places, Also { clips: true, data: true }, &found, no, |_| ()).unwrap();
    assert_eq!(left, Left { clips: 1, programs: false });
    assert_eq!(asked.into_inner(), [clip]);
    assert!(!paths.settings.exists() && !paths.library.exists() && !places.programs.exists());
}
