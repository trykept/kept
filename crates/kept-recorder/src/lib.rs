//! Everything behind the tray icon.

pub mod clean;
#[cfg(windows)]
mod decide;
#[cfg(windows)]
pub mod feed;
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
pub mod overlay;
#[cfg(windows)]
mod scene;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
pub mod update;
#[cfg(windows)]
pub mod window;
