//! Every text that the user reads must exist in every language.

use kept_core::presence::presence;
use kept_core::settings::DiscordStatus;
use kept_core::texts::{choose, read, LANGUAGES};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn files(dir: &Path, all: &mut Vec<PathBuf>) {
    for f in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
        if f.is_dir() {
            files(&f, all);
        } else if f.extension().is_some_and(|e| e == "rs" || e == "slint") && !f.ends_with("texts.rs") {
            all.push(f);
        }
    }
}

/// What the programs say, from their own files.
fn texts() -> BTreeSet<String> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut all = vec![];
    for c in std::fs::read_dir(crates).unwrap().map(|e| e.unwrap().path()) {
        for part in ["src", "ui"].map(|p| c.join(p)).iter().filter(|p| p.is_dir()) {
            files(part, &mut all);
        }
    }
    let mut used = BTreeSet::new();
    for f in all {
        let text = std::fs::read_to_string(f).unwrap();
        for start in ["@tr(", "tr!(", "in_all("] {
            for t in text.split(start).skip(1).filter_map(|t| t.trim_start().strip_prefix('"')) {
                let mut before = ' ';
                let end = t.find(|c| std::mem::replace(&mut before, c) != '\\' && c == '"').unwrap();
                used.insert(t[..end].replace("\\\"", "\""));
            }
        }
    }
    used
}

#[test]
fn every_text_is_in_every_language() {
    let used = texts();
    assert!(used.len() > 350, "{}", used.len());
    let lang = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lang");
    let there = std::fs::read_dir(&lang).unwrap().map(|e| e.unwrap().path());
    let there: BTreeSet<_> = there.filter(|f| f.extension().is_some_and(|e| e == "po")).collect();
    assert_eq!(there.len(), LANGUAGES.len() - 1, "a file and its line in texts.rs go together");
    for l in &LANGUAGES[1..] {
        let words = read(&std::fs::read_to_string(lang.join(format!("{}.po", l.code))).unwrap());
        let known: BTreeSet<String> = words.keys().cloned().collect();
        let (missing, left): (Vec<_>, Vec<_>) =
            (used.difference(&known).collect(), known.difference(&used).collect());
        assert!(missing.is_empty() && left.is_empty(), "{}: missing {missing:?}, not used {left:?}", l.code);
        for (en, text) in &words {
            assert_eq!(en.matches('{').count(), text.matches('{').count(), "{}: {text:?}", l.code);
        }
    }
}

#[test]
fn discord_takes_it_in_every_language() {
    // Discord refuses all of it for one button that is too long.
    for (n, l) in LANGUAGES.iter().enumerate() {
        choose(n);
        let a = presence(DiscordStatus::Playing, Some(("Dota 2", 1)), None, 0).unwrap().activity(true);
        for b in a["buttons"].as_array().unwrap() {
            assert!(b["label"].as_str().unwrap().chars().count() <= 32, "{}", l.code);
        }
        assert!(a["name"].as_str().unwrap().contains("Dota 2"), "{}", l.code);
    }
}
