//! Every text in the window must exist in Spanish too.

use std::collections::BTreeSet;
use std::path::Path;

#[test]
fn every_text_is_in_spanish() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let po = std::fs::read_to_string(here.join("lang/es/LC_MESSAGES/kept-library.po")).unwrap();
    let line =
        |l: &str, start: &str| l.strip_prefix(start).and_then(|t| t.strip_suffix('"')).map(String::from);
    let lines: Vec<&str> = po.lines().collect();
    let mut known = BTreeSet::new();
    for w in lines.windows(2) {
        if let (Some(id), Some(text)) = (line(w[0], "msgid \""), line(w[1], "msgstr \"")) {
            assert!(id.is_empty() || !text.is_empty(), "no Spanish for {id:?}");
            assert_eq!(id.matches("{}").count(), text.matches("{}").count(), "{id:?}");
            known.insert(id);
        }
    }
    known.remove("");
    let mut used = BTreeSet::new();
    for f in std::fs::read_dir(here.join("ui")).unwrap().map(|e| e.unwrap().path()).filter(|p| p.is_file()) {
        let text = std::fs::read_to_string(&f).unwrap();
        used.extend(text.split("@tr(\"").skip(1).map(|t| t.split('"').next().unwrap().to_string()));
    }
    assert!(used.len() > 50);
    assert_eq!(used, known);
}
