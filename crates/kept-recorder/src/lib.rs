//! Everything behind the tray icon.

#[cfg(windows)]
mod decide;
mod save;
pub mod session;
mod tracks;

#[cfg(windows)]
pub mod app;
#[cfg(windows)]
pub mod hotkeys;
#[cfg(windows)]
mod libraries;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
pub mod window;
