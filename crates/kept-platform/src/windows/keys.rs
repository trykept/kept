//! The names of keys, as they stand in the settings file.

use kept_core::tr;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// Reads a hotkey such as `Ctrl+Alt+R` into its modifiers and key code.
pub fn parse(text: &str) -> Result<(u32, u32), String> {
    let mut modifiers = 0;
    let mut key = None;
    for part in text.split('+').map(|p| p.trim().to_lowercase()) {
        match part.as_str() {
            "ctrl" | "control" => modifiers |= MOD_CONTROL.0,
            "alt" => modifiers |= MOD_ALT.0,
            "shift" => modifiers |= MOD_SHIFT.0,
            "win" => modifiers |= MOD_WIN.0,
            name => match key_code(name) {
                Some(k) if key.is_none() => key = Some(k),
                Some(_) => return Err(tr!("The hotkey \"{}\" has more than one key.", text)),
                None => return Err(tr!("The hotkey \"{}\" is not a key Kept knows.", text)),
            },
        }
    }
    let (code, types) = key.ok_or_else(|| tr!("The hotkey \"{}\" has no key.", text))?;
    if types && modifiers & (MOD_CONTROL.0 | MOD_ALT.0 | MOD_WIN.0) == 0 {
        return Err(tr!("The hotkey \"{}\" would block typing. Add Ctrl or Alt.", text));
    }
    Ok((modifiers, code))
}

/// The key's code, and whether it types something.
fn key_code(name: &str) -> Option<(u32, bool)> {
    if let &[c @ (b'a'..=b'z' | b'0'..=b'9')] = name.as_bytes() {
        return Some((c.to_ascii_uppercase().into(), true));
    }
    let number = |prefix: &str| name.strip_prefix(prefix)?.parse::<u32>().ok();
    if let Some(n @ 1..=24) = number("f") {
        return Some((u32::from(VK_F1.0) + n - 1, false));
    }
    if let Some(n @ 0..=9) = number("num") {
        return Some((u32::from(VK_NUMPAD0.0) + n, true));
    }
    let (key, types) = match name {
        "space" => (VK_SPACE, true),
        "tab" => (VK_TAB, true),
        "insert" => (VK_INSERT, false),
        "delete" => (VK_DELETE, true),
        "home" => (VK_HOME, true),
        "end" => (VK_END, true),
        "pageup" => (VK_PRIOR, true),
        "pagedown" => (VK_NEXT, true),
        "printscreen" => (VK_SNAPSHOT, false),
        "scrolllock" => (VK_SCROLL, false),
        "pause" => (VK_PAUSE, false),
        _ => return None,
    };
    Some((key.0.into(), types))
}

/// How the settings file names a key that was pressed in the window. None for keys that only
/// change others, and keys that have no name there.
pub fn pressed(text: &str, ctrl: bool, alt: bool, shift: bool, win: bool) -> Option<String> {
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
    fn every_key_named_here_is_known_to_the_recorder() {
        let f = |t: &str| pressed(t, false, false, false, false);
        assert_eq!(f("\u{F704}").as_deref(), Some("F1"));
        assert_eq!(f("\u{F70B}").as_deref(), Some("F8"));
        assert_eq!(pressed("r", true, true, false, false).as_deref(), Some("Ctrl+Alt+R"));
        assert_eq!(pressed("R", true, false, true, false).as_deref(), Some("Ctrl+Shift+R"));
        for none in ["", "\u{11}", "ñ", "\u{F700}"] {
            assert_eq!(f(none), None, "{none:?}");
        }
        let all = (0..0x80u32).chain(0xF700..0xF760).filter_map(char::from_u32);
        let named: Vec<_> = all.filter_map(|c| pressed(&c.to_string(), true, false, false, false)).collect();
        assert!(named.len() > 60, "{}", named.len());
        for n in named {
            assert!(parse(&n).is_ok(), "{n}");
        }
    }
}
