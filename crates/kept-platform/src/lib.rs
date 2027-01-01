//! Screen capture, video encoding and sound, with one version per operating system.

use kept_core::timeline::Block;
use kept_core::tr;
use kept_core::{
    AudioFormat, AudioPacket, Micros, SourceId, SourceInfo, VideoCodec, VideoFormat, VideoPacket,
};

#[cfg(windows)]
#[path = "windows/mod.rs"]
mod os;

pub use os::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureTarget {
    /// The system's window handle.
    Window(u64),
    PrimaryMonitor,
}

#[derive(Debug, Clone)]
pub enum VideoEvent {
    /// Sent once, before any packet.
    Format(VideoFormat),
    Packet(VideoPacket),
    /// Always the last event.
    Stopped(StopReason),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopReason {
    Requested,
    TargetClosed,
    DeviceLost,
    Failed(String),
}

pub trait VideoRecorder: Send {
    fn stop(&mut self);
    fn adapter_name(&self) -> &str;
    /// True when frames are copied from one graphics chip to another.
    fn copies_between_gpus(&self) -> bool;
}

#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    #[error("{}", tr!("no graphics chip in this PC can encode {codec:?} video", "ninguna tarjeta gráfica de este PC puede codificar vídeo {codec:?}"))]
    NoHardwareEncoder { codec: VideoCodec },
    #[error("{}", tr!("this window or screen cannot be captured: {}", "no se puede capturar esta ventana o pantalla: {}", .0))]
    CaptureUnavailable(String),
    #[error("{}", tr!("the window is gone", "la ventana ya no está"))]
    TargetClosed,
    #[error("{0}")]
    Os(String),
}

/// Only tests and diagnostics change these.
#[derive(Debug, Clone, Default)]
pub struct VideoOptions {
    /// Part of the chip's name.
    pub adapter: Option<String>,
    /// Shows a text instead of the window while the user is in another program.
    pub hide_when_away: bool,
}

/// One keyframe at least this often, so clips can start close to the wanted moment.
pub const KEYFRAME_INTERVAL: Micros = 1_000_000;

#[derive(Debug, Clone)]
pub enum AudioEvent {
    /// Sent before any samples from this source. Apps past the limit each arrive as
    /// their own source of kind `OtherApps`, for the receiver to mix together.
    SourceAdded(SourceInfo),
    /// Interleaved stereo at 48 kHz. `pts` is when the first frame was heard.
    Samples {
        id: SourceId,
        pts: Micros,
        data: Vec<f32>,
    },
    SourceEnded(SourceId),
    Problem {
        source: String,
        message: String,
    },
}

#[derive(Debug, Clone, Default)]
pub struct AudioOptions {
    pub game_pid: Option<u32>,
    /// Programs treated as voice chat: file names without the extension, in lower case.
    pub voice_apps: Vec<String>,
    pub never_record: Vec<String>,
    pub record_microphone: bool,
    /// Part of a device name. The default device when not set.
    pub microphone: Option<String>,
    pub mic_mono: bool,
    /// Where the icons of the apps that are heard are kept, for the library to show.
    pub icons: Option<std::path::PathBuf>,
}

/// Apps that get a track of their own.
pub const MAX_APP_TRACKS: usize = 16;

pub trait AudioRecorder: Send {
    fn stop(&mut self);
}

pub trait AudioEncoder: Send {
    fn format(&self) -> &AudioFormat;
    /// Blocks may be skipped only after a few silent ones, since sound overlaps between packets.
    fn encode(&mut self, b: &Block) -> Result<Vec<AudioPacket>, PlatformError>;
}

pub trait AudioDecoder: Send {
    /// Interleaved stereo. The first packet's sound comes first, but may come only after the
    /// next packet has been given.
    fn decode(&mut self, packet: &[u8]) -> Result<Vec<f32>, PlatformError>;
}
