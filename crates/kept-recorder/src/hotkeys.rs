//! Global hotkeys.

use crate::window::Window;
use kept_core::tr;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

pub use kept_platform::keys::parse;

/// Registered hotkeys. Each is known by its place in the list it came from.
pub struct Hotkeys {
    window: windows::Win32::Foundation::HWND,
    active: Vec<usize>,
}

impl Hotkeys {
    /// Registers what it can, and returns a message for each one that failed.
    pub fn register(window: &Window, keys: &[String]) -> (Self, Vec<String>) {
        let mut all = Self { window: window.handle(), active: vec![] };
        let mut errors = vec![];
        // An empty one is turned off.
        for (n, text) in keys.iter().enumerate().filter(|(_, k)| !k.trim().is_empty()) {
            let result = parse(text).and_then(|(modifiers, key)| {
                let modifiers = HOT_KEY_MODIFIERS(modifiers) | MOD_NOREPEAT;
                unsafe { RegisterHotKey(Some(all.window), n as i32, modifiers, key) }.map_err(|_| {
                    tr!(
                        "Another program already uses the hotkey \"{text}\".",
                        "Otro programa ya usa el atajo \"{text}\"."
                    )
                })
            });
            match result {
                Ok(()) => all.active.push(n),
                Err(e) => errors.push(e),
            }
        }
        (all, errors)
    }

    pub fn active(&self) -> &[usize] {
        &self.active
    }
}

impl Drop for Hotkeys {
    fn drop(&mut self) {
        for n in &self.active {
            let _ = unsafe { UnregisterHotKey(Some(self.window), *n as i32) };
        }
    }
}
