//! Types shared by every part of the recorder.

use crate::spill::SpillFile;
use serde::{Deserialize, Serialize};
use std::io;
use std::sync::Arc;

/// Microseconds on the session clock.
pub type Micros = i64;

pub const SAMPLE_RATE: u32 = 48_000;
pub const BLOCK_FRAMES: usize = 1_024;
pub const CHANNELS: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VideoCodec {
    H264,
    Hevc,
    Av1,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoFormat {
    pub codec: VideoCodec,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// Annex B parameter sets for H.264 and HEVC, or the AV1 sequence header OBU.
    pub parameter_sets: Vec<u8>,
}

/// Encoded bytes, either in memory or in a buffer file on disk.
#[derive(Debug, Clone)]
pub enum PacketData {
    Memory(Arc<[u8]>),
    File { file: Arc<SpillFile>, offset: u64, len: u32 },
}

impl PacketData {
    pub fn len(&self) -> usize {
        match self {
            Self::Memory(d) => d.len(),
            Self::File { len, .. } => *len as usize,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn load(&self) -> io::Result<Arc<[u8]>> {
        match self {
            Self::Memory(d) => Ok(d.clone()),
            Self::File { file, offset, len } => file.read(*offset, *len as usize),
        }
    }
}

impl From<Vec<u8>> for PacketData {
    fn from(v: Vec<u8>) -> Self {
        Self::Memory(v.into())
    }
}

/// One encoded frame. H.264 and HEVC data is length-prefixed, as MP4 stores it.
#[derive(Debug, Clone)]
pub struct VideoPacket {
    pub pts: Micros,
    pub duration: Micros,
    pub keyframe: bool,
    pub data: PacketData,
}

/// One raw AAC packet, without an ADTS header.
#[derive(Debug, Clone)]
pub struct AudioPacket {
    pub block: i64,
    pub data: PacketData,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioFormat {
    /// AudioSpecificConfig.
    pub asc: Vec<u8>,
    /// Frames of delay the encoder adds before the first real sample.
    pub priming_frames: u32,
    /// One encoded silent block.
    pub silence: Arc<[u8]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SourceId(pub u32);

/// Declared in the order tracks are stored in a clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum SourceKind {
    Mix,
    Game,
    VoiceChat,
    Microphone,
    App,
    OtherApps,
    AllSystem,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceInfo {
    pub id: SourceId,
    pub kind: SourceKind,
    pub name: String,
    pub exe: Option<String>,
}

/// When a block starts. Rounded up so that converting back gives the same block.
pub fn block_to_micros(block: i64) -> Micros {
    let n = i128::from(block) * BLOCK_FRAMES as i128 * 1_000_000;
    -((-n).div_euclid(i128::from(SAMPLE_RATE))) as Micros
}

/// The block that contains this moment.
pub fn micros_to_block(t: Micros) -> i64 {
    (i128::from(t) * i128::from(SAMPLE_RATE)).div_euclid(BLOCK_FRAMES as i128 * 1_000_000) as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_time_round_trips() {
        assert_eq!(block_to_micros(0), 0);
        assert_eq!(block_to_micros(375), 8_000_000);
        for b in [1, 7, 46_875, 10_000_000] {
            assert_eq!(micros_to_block(block_to_micros(b)), b);
        }
        assert_eq!(micros_to_block(-1), -1);
    }
}
