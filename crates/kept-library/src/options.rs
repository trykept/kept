//! The choices in the lists of the settings page, and the names of keys.

/// The usual values, plus the present one if it was set by hand to something else.
pub fn with_present(usual: &[u32], now: u32) -> (Vec<u32>, usize) {
    let mut all = usual.to_vec();
    if !all.contains(&now) {
        all.push(now);
        all.sort_unstable();
    }
    let at = all.iter().position(|v| *v == now).unwrap_or(0);
    (all, at)
}

/// "30 s", "2 min" or "1 min 30 s".
pub fn seconds(s: u32) -> String {
    match (s / 60, s % 60) {
        (0, s) => format!("{s} s"),
        (m, 0) => format!("{m} min"),
        (m, s) => format!("{m} min {s} s"),
    }
}

/// How the settings file names a key that was pressed in the window. None for keys that only
/// change others, and keys that have no name there.
pub fn key_name(text: &str, ctrl: bool, alt: bool, shift: bool, win: bool) -> Option<String> {
    let mut all = text.chars();
    let (c, None) = (all.next()?, all.next()) else { return None };
    // The window's library gives keys without a letter these codes.
    let key = match c {
        'a'..='z' | 'A'..='Z' | '0'..='9' => c.to_ascii_uppercase().to_string(),
        '\u{F704}'..='\u{F71B}' => format!("F{}", u32::from(c) - 0xF704 + 1),
        ' ' => "Space".into(),
        '\t' => "Tab".into(),
        '\u{7f}' => "Delete".into(),
        '\u{F727}' => "Insert".into(),
        '\u{F729}' => "Home".into(),
        '\u{F72B}' => "End".into(),
        '\u{F72C}' => "PageUp".into(),
        '\u{F72D}' => "PageDown".into(),
        '\u{F72F}' => "ScrollLock".into(),
        '\u{F730}' => "Pause".into(),
        '\u{F731}' => "PrintScreen".into(),
        _ => return None,
    };
    let held = [(ctrl, "Ctrl+"), (alt, "Alt+"), (shift, "Shift+"), (win, "Win+")];
    Some(held.iter().filter(|(on, _)| *on).map(|(_, n)| *n).collect::<String>() + &key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_hold_the_present_value() {
        assert_eq!(with_present(&[15, 30, 60], 30), (vec![15, 30, 60], 1));
        assert_eq!(with_present(&[15, 30, 60], 45), (vec![15, 30, 45, 60], 2));
        assert_eq!(with_present(&[15], 99), (vec![15, 99], 1));
        assert_eq!([15, 60, 90, 1200].map(seconds), ["15 s", "1 min", "1 min 30 s", "20 min"]);
    }

    #[test]
    fn every_key_named_here_is_known_to_the_recorder() {
        let f = |t: &str| key_name(t, false, false, false, false);
        assert_eq!(f("\u{F704}").as_deref(), Some("F1"));
        assert_eq!(f("\u{F70B}").as_deref(), Some("F8"));
        assert_eq!(key_name("r", true, true, false, false).as_deref(), Some("Ctrl+Alt+R"));
        assert_eq!(key_name("R", true, false, true, false).as_deref(), Some("Ctrl+Shift+R"));
        for none in ["", "\u{11}", "ñ", "\u{F700}"] {
            assert_eq!(f(none), None, "{none:?}");
        }
        let all = (0..0x80u32).chain(0xF700..0xF760).filter_map(char::from_u32);
        let named: Vec<_> = all.filter_map(|c| key_name(&c.to_string(), true, false, false, false)).collect();
        assert!(named.len() > 60, "{}", named.len());
        for n in named {
            assert!(kept_platform::keys::parse(&n).is_ok(), "{n}");
        }
    }
}
