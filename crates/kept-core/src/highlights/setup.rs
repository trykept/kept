//! Rocket League only talks to other programs when its settings file asks for it.

use std::io;
use std::path::Path;

const SECTION: &str = "[TAGame.MatchStatsExporter_TA]";
const RATE: &str = "PacketSendRate";
const PORT: u16 = 49_123;
/// Messages a second, besides those sent when something happens. More would only cost more.
const OUR_RATE: &str = "2";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setup {
    /// The game has not made the file yet. It does so when it is opened.
    NoFile,
    Ready,
    /// Changed just now. The game reads the file when it starts.
    Changed,
}

/// A line's key and value, if it is one.
fn pair(line: &str) -> Option<(&str, &str)> {
    let (k, v) = line.split_once('=')?;
    Some((k.trim(), v.trim()))
}

fn value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let inside = text.lines().skip_while(|l| !l.trim().eq_ignore_ascii_case(SECTION)).skip(1);
    let mut pairs = inside.take_while(|l| !l.trim_start().starts_with('[')).filter_map(pair);
    pairs.find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v)
}

fn is_on(text: &str) -> bool {
    value(text, RATE).and_then(|v| v.parse::<f32>().ok()).is_some_and(|v| v > 0.0)
}

/// Changes the one line and leaves every other byte as it is.
fn with_rate(text: &str, rate: &str) -> String {
    let (mut out, mut inside, mut done) = (String::with_capacity(text.len() + 64), false, false);
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\r', '\n']);
        if body.trim_start().starts_with('[') {
            inside = body.trim().eq_ignore_ascii_case(SECTION);
        }
        if inside && !done && pair(body).is_some_and(|(k, _)| k.eq_ignore_ascii_case(RATE)) {
            out += &format!("{RATE}={rate}{}", &line[body.len()..]);
            done = true;
        } else {
            out += line;
        }
    }
    if done {
        return out;
    }
    let line = format!("{RATE}={rate}\r\n");
    // The heading is there, but the line is not.
    if let Some(at) = out.find(SECTION) {
        let end = out[at..].find('\n').map_or(out.len(), |n| at + n + 1);
        if end == out.len() && !out.ends_with('\n') {
            out += "\r\n";
            return out + &line;
        }
        out.insert_str(end, &line);
        return out;
    }
    if !out.is_empty() && !out.ends_with('\n') {
        out += "\r\n";
    }
    out + SECTION + "\r\n" + &line
}

fn read(ini: &Path) -> io::Result<Option<String>> {
    match std::fs::read_to_string(ini) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Writes beside the file first, so a crash cannot leave half a file.
fn write(path: &Path, text: &str) -> io::Result<()> {
    let new = path.with_extension("kept-new");
    std::fs::write(&new, text)?;
    std::fs::rename(&new, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&new);
    })
}

/// Turns the game's messages on. `before` remembers the old value for `disable`.
pub fn enable(ini: &Path, before: &Path) -> io::Result<Setup> {
    let Some(text) = read(ini)? else { return Ok(Setup::NoFile) };
    if is_on(&text) {
        return Ok(Setup::Ready);
    }
    if !before.exists() {
        if let Some(dir) = before.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(before, value(&text, RATE).unwrap_or("0"))?;
    }
    write(ini, &with_rate(&text, OUR_RATE))?;
    Ok(Setup::Changed)
}

/// Puts the old value back, if Kept changed it and nobody has since.
pub fn disable(ini: &Path, before: &Path) -> io::Result<()> {
    let Some(old) = read(before)? else { return Ok(()) };
    if let Some(text) = read(ini)?.filter(|t| value(t, RATE) == Some(OUR_RATE)) {
        write(ini, &with_rate(&text, old.trim()))?;
    }
    std::fs::remove_file(before)
}

pub fn port(ini: &Path) -> u16 {
    let text = read(ini).ok().flatten().unwrap_or_default();
    value(&text, "Port").and_then(|p| p.parse().ok()).filter(|p| *p > 0).unwrap_or(PORT)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the game itself writes.
    const GAME: &str =
        "[TAGame.MatchStatsExporter_TA]\r\nPort=49123\r\nWebPort=49124\r\nPacketSendRate=0\r\n\r\n\
                        [IniVersion]\r\n0=1798580263.000000\r\n\r\n";

    #[test]
    fn one_line_changes_and_comes_back() {
        let d = tempfile::tempdir().unwrap();
        let (ini, before) = (d.path().join("TAStatsAPI.ini"), d.path().join("kept/rate"));
        assert_eq!(enable(&ini, &before).unwrap(), Setup::NoFile);
        assert!(!ini.exists());
        std::fs::write(&ini, GAME).unwrap();
        assert_eq!(enable(&ini, &before).unwrap(), Setup::Changed);
        let now = std::fs::read_to_string(&ini).unwrap();
        assert_eq!(now, GAME.replace("PacketSendRate=0", "PacketSendRate=2"));
        assert_eq!(enable(&ini, &before).unwrap(), Setup::Ready);
        disable(&ini, &before).unwrap();
        assert_eq!(std::fs::read_to_string(&ini).unwrap(), GAME);
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 2, "nothing is left behind");
        disable(&ini, &before).unwrap();
    }

    #[test]
    fn what_someone_else_chose_is_left_alone() {
        let d = tempfile::tempdir().unwrap();
        let (ini, before) = (d.path().join("a.ini"), d.path().join("rate"));
        let theirs = GAME.replace("PacketSendRate=0", "PacketSendRate=30");
        std::fs::write(&ini, &theirs).unwrap();
        assert_eq!(enable(&ini, &before).unwrap(), Setup::Ready);
        disable(&ini, &before).unwrap();
        assert_eq!(std::fs::read_to_string(&ini).unwrap(), theirs);
        // Changed by another program after Kept did.
        std::fs::write(&ini, GAME).unwrap();
        enable(&ini, &before).unwrap();
        std::fs::write(&ini, &theirs).unwrap();
        disable(&ini, &before).unwrap();
        assert_eq!(std::fs::read_to_string(&ini).unwrap(), theirs);
    }

    #[test]
    fn a_game_update_that_turns_it_off_is_undone() {
        let d = tempfile::tempdir().unwrap();
        let (ini, before) = (d.path().join("a.ini"), d.path().join("rate"));
        std::fs::write(&ini, GAME).unwrap();
        enable(&ini, &before).unwrap();
        std::fs::write(&ini, GAME).unwrap();
        assert_eq!(enable(&ini, &before).unwrap(), Setup::Changed);
        disable(&ini, &before).unwrap();
        assert_eq!(std::fs::read_to_string(&ini).unwrap(), GAME);
    }

    #[test]
    fn missing_lines_are_added() {
        for text in [
            "",
            "[Other]\r\nPacketSendRate=0",
            SECTION,
            "[TAGame.MatchStatsExporter_TA]\r\nPort=1\r\n[B]\r\n",
        ] {
            let new = with_rate(text, "2");
            assert!(is_on(&new), "{new:?}");
            assert_eq!(new.contains("[Other]\r\nPacketSendRate=0"), text.contains("Other"));
        }
    }

    #[test]
    fn the_port_is_read() {
        let d = tempfile::tempdir().unwrap();
        let ini = d.path().join("a.ini");
        assert_eq!(port(&ini), PORT);
        std::fs::write(&ini, GAME.replace("Port=49123", "port = 5000")).unwrap();
        assert_eq!(port(&ini), 5_000);
        std::fs::write(&ini, GAME.replace("Port=49123", "Port=0")).unwrap();
        assert_eq!(port(&ini), PORT);
    }
}
