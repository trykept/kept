//! The language of messages that are made outside the window.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

static SPANISH: AtomicBool = AtomicBool::new(false);

pub fn set_spanish(on: bool) {
    SPANISH.store(on, Relaxed);
}

pub fn spanish() -> bool {
    SPANISH.load(Relaxed)
}

/// A message in English and in Spanish, with the same things to fill in.
#[macro_export]
macro_rules! tr {
    ($en:literal, $es:literal $(, $arg:expr)* $(,)?) => {
        if $crate::texts::spanish() { format!($es $(, $arg)*) } else { format!($en $(, $arg)*) }
    };
}
