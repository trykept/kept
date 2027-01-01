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
                Some(_) => {
                    return Err(tr!(
                        "The hotkey \"{text}\" has more than one key.",
                        "El atajo \"{text}\" tiene más de una tecla."
                    ))
                }
                None => {
                    return Err(tr!(
                        "The hotkey \"{text}\" is not a key Kept knows.",
                        "Kept no conoce la tecla del atajo \"{text}\"."
                    ))
                }
            },
        }
    }
    let (code, types) = key.ok_or_else(|| {
        tr!("The hotkey \"{text}\" has no key.", "El atajo \"{text}\" no tiene ninguna tecla.")
    })?;
    if types && modifiers & (MOD_CONTROL.0 | MOD_ALT.0 | MOD_WIN.0) == 0 {
        return Err(tr!(
            "The hotkey \"{text}\" would block typing. Add Ctrl or Alt.",
            "El atajo \"{text}\" impediría escribir. Añade Ctrl o Alt."
        ));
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
