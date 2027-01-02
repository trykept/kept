//! Windows: Graphics Capture for the picture, Media Foundation for encoding, WASAPI for sound.

mod aac;
mod aac_decoder;
mod app_audio;
pub mod apps;
mod away;
mod capture;
mod clock;
mod d3d;
pub mod discord;
mod exclusive;
pub mod icons;
pub mod keys;
mod letters;
pub mod libraries;
pub mod paths;
pub mod pc;
mod pictures;
mod player;
mod processes;
mod screenshot;
pub mod secret;
mod share;
pub mod shell;
mod shrink;
mod stream;
pub mod update;
mod video;
mod video_encoder;
pub mod web;

pub use aac::new_aac_encoder;
pub use aac_decoder::new_aac_decoder;
pub use app_audio::{microphones, start_audio};
pub use clock::Clock;
pub use exclusive::{can_show_over_game, is_exclusive};
pub use letters::letters;
pub use pictures::{Picture, Pictures};
pub use player::Player;
pub use processes::{process_is_running, process_path, process_started};
pub use screenshot::{save_picture, take_picture};
pub use share::{copy_file, copy_text, drag_file};
pub use shrink::{encode_again, Again, Shape};
pub use video::{start_video, start_video_with};

use crate::PlatformError;

impl From<windows::core::Error> for PlatformError {
    fn from(e: windows::core::Error) -> Self {
        Self::Os(e.to_string())
    }
}
