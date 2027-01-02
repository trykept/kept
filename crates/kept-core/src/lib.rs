//! Shared recording logic. Nothing in this crate depends on the operating system.

pub mod advice;
pub mod belongings;
pub mod buffer;
pub mod games;
pub mod highlights;
pub mod links;
pub mod mixer;
pub mod mp4;
pub mod naming;
pub mod presence;
pub mod settings;
pub mod spill;
pub mod status;
pub mod texts;
pub mod timeline;
pub mod types;
pub mod update;
pub mod voice;

pub use types::*;
