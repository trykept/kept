//! What the installer does, without its window.

#[cfg(windows)]
pub mod install;
pub mod package;
#[cfg(windows)]
pub mod remove;
#[cfg(windows)]
pub mod stamp;
#[cfg(windows)]
mod system;
