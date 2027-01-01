//! Changes to clips. Each makes new data and never touches the recorded apps.

use crate::choices::Sound;
use kept_core::buffer::{ClipData, TrackData};
use kept_core::mixer::Mixer;
use kept_core::settings::{Quality, VideoSettings};
use kept_core::timeline::Block;
use kept_core::*;
use kept_platform::{encode_again, new_aac_decoder, new_aac_encoder, PlatformError};
use std::path::{Path, PathBuf};

const MIX_BITRATE: u32 = 160_000;
/// Extra silent blocks that push the last real ones out of the encoder.
const FLUSH: i64 = 8;

pub fn apps(clip: &ClipData) -> Vec<SourceInfo> {
    clip.tracks.iter().skip(1).map(|t| t.source.clone()).collect()
}

/// Makes the first track again from the chosen apps. `progress` goes from 0 to 1, and may
/// return false to stop, which gives None.
pub fn remix(
    clip: &ClipData,
    sounds: &[Sound],
    mut progress: impl FnMut(f32) -> bool,
) -> Result<Option<TrackData>, PlatformError> {
    let io = |e: std::io::Error| PlatformError::Os(e.to_string());
    let mut encoder = new_aac_encoder(MIX_BITRATE)?;
    let mut mixer = Mixer::new();
    let mut heard = vec![];
    for (t, s) in clip.tracks.iter().skip(1).zip(sounds).filter(|(_, s)| s.gain() > 0.0) {
        mixer.set_source(t.source.id, true, s.gain());
        heard.push((t, new_aac_decoder(&clip.audio_format)?, 0i64));
    }
    let count = clip.tracks.iter().map(|t| t.packets.len()).max().unwrap_or(0) as i64;
    let mut packets = vec![];
    for index in 0..count + FLUSH {
        for (t, decoder, next) in &mut heard {
            // After the last packet, silence pushes out what the decoder still holds.
            let packet = match t.packets.get(index as usize) {
                Some(p) => p.data.load().map_err(io)?,
                None => clip.audio_format.silence.clone(),
            };
            for samples in decoder.decode(&packet)?.as_chunks::<{ BLOCK_FRAMES * CHANNELS }>().0 {
                mixer.push(t.source.id, &Block { index: *next, samples: samples[..].into(), silent: false });
                *next += 1;
            }
        }
        let ready = heard.iter().map(|h| h.2).min().unwrap_or(index + 1) - 1;
        for b in mixer.take_ready(ready) {
            packets.extend(encoder.encode(&b)?);
        }
        if index % 64 == 0 && !progress(index as f32 / count.max(1) as f32) {
            return Ok(None);
        }
    }
    packets.retain(|p| p.block < count);
    Ok(Some(TrackData { source: clip.tracks[0].source.clone(), packets }))
}

/// A clip to share: only the chosen sound, and only the chosen part.
pub fn for_sharing(mut clip: ClipData, mix: TrackData, part: Option<(Micros, Micros)>) -> ClipData {
    clip.tracks = vec![mix];
    if let Some((from, to)) = part {
        clip.trim(from, to);
    }
    clip
}

/// Puts new pictures, timed from zero, in a clip.
pub fn with_video(mut clip: ClipData, format: VideoFormat, mut video: Vec<VideoPacket>) -> ClipData {
    for p in &mut video {
        p.pts += clip.start;
    }
    clip.end = video.last().map_or(clip.end, |p| p.pts + p.duration);
    clip.video_format = format;
    clip.video = video;
    clip
}

/// The loudest moment in each of `count` equal parts, from 0 to 1. None when stopped.
pub fn peaks(
    clip: &ClipData,
    track: usize,
    count: usize,
    mut go_on: impl FnMut() -> bool,
) -> Result<Option<Vec<f32>>, PlatformError> {
    let io = |e: std::io::Error| PlatformError::Os(e.to_string());
    let t = &clip.tracks[track];
    let mut decoder = new_aac_decoder(&clip.audio_format)?;
    let first = i64::from(clip.audio_format.priming_frames) + clip.start * i64::from(SAMPLE_RATE) / 1_000_000;
    let frames = ((clip.end - clip.start) * i64::from(SAMPLE_RATE) / 1_000_000).max(1);
    let mut out = vec![0.0f32; count];
    let mut at = -first;
    for n in 0..=t.packets.len() {
        if n % 32 == 0 && !go_on() {
            return Ok(None);
        }
        let packet = match t.packets.get(n) {
            Some(p) => p.data.load().map_err(io)?,
            None => clip.audio_format.silence.clone(),
        };
        for s in decoder.decode(&packet)?.as_chunks::<CHANNELS>().0 {
            if (0..frames).contains(&at) {
                let part = &mut out[(at * count as i64 / frames) as usize];
                *part = s.iter().fold(*part, |m, v| m.max(v.abs()));
            }
            at += 1;
        }
    }
    Ok(Some(out))
}

/// Encodes a clip's picture again to take less space. `remove_old` takes the original away,
/// and the clip stays as it was if that or anything else fails.
pub fn make_smaller(
    path: &Path,
    quality: Quality,
    remove_old: impl FnOnce(&Path) -> Result<(), PlatformError>,
    mut progress: impl FnMut(f32) -> bool,
) -> Result<Smaller, PlatformError> {
    let io = |e: std::io::Error| PlatformError::Os(e.to_string());
    let clip = mp4::open_clip(path).map_err(io)?;
    let old = path.metadata().map_err(io)?.len();
    let (f, pictures) = (clip.video_format.clone(), clip.video.len());
    let length = (clip.end - clip.start).max(1) as f32;
    let s = VideoSettings { quality, codec: VideoCodec::H264, fps: f.fps, ..Default::default() };
    let made = encode_again(path, &s, (f.width, f.height), None, |t| progress(t as f32 / length))?;
    let Some((format, video)) = made else { return Ok(Smaller::Stopped) };
    if video.len() != pictures {
        return Err(PlatformError::Os(format!("{} of {pictures} pictures came back", video.len())));
    }
    let mut name = path.as_os_str().to_owned();
    name.push(".new");
    let new = PathBuf::from(name);
    let _ = std::fs::remove_file(&new);
    mp4::save_clip(&with_video(clip, format, video), &new).map_err(io)?;
    let swap = || {
        let size = new.metadata().map_err(io)?.len();
        mp4::open_clip(&new).map_err(io)?;
        // Losing quality for almost nothing is not worth it.
        if size > old / 10 * 9 {
            std::fs::remove_file(&new).map_err(io)?;
            return Ok(Smaller::NoGain);
        }
        remove_old(path)?;
        std::fs::rename(&new, path).map_err(io)?;
        Ok(Smaller::Done(old, size))
    };
    swap().inspect_err(|_| {
        // Once the original is gone, the new file is the only one left here.
        if path.exists() {
            let _ = std::fs::remove_file(&new);
        }
    })
}

/// What `make_smaller` did.
#[derive(Debug, PartialEq, Eq)]
pub enum Smaller {
    /// Bytes before and after.
    Done(u64, u64),
    /// It would not have been smaller, so the clip is as it was.
    NoGain,
    Stopped,
}
