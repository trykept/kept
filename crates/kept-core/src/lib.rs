//! Shared recording logic. Nothing in this crate depends on the operating system.

pub mod buffer;
pub mod games;
pub mod mixer;
pub mod mp4;
pub mod naming;
pub mod settings;
pub mod spill;
pub mod status;
pub mod texts;
pub mod timeline;
pub mod types;

pub use types::*;
