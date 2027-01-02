//! Changes to clips. Each makes new data and never touches the recorded apps.

use crate::choices::Sound;
use crate::fit::{any, plan, Plan};
use kept_core::buffer::{ClipData, TrackData};
use kept_core::settings::{Quality, VideoSettings};
use kept_core::*;
use kept_platform::{encode_again, mix_again, new_aac_decoder, Again, PlatformError, Shape, MIX_BITRATE};
use std::path::{Path, PathBuf};

/// How often a copy is made again when it came out too large.
const TRIES: u32 = 8;

pub fn apps(clip: &ClipData) -> Vec<SourceInfo> {
    clip.tracks.iter().skip(1).map(|t| t.source.clone()).collect()
}

/// Makes the first track again from the chosen apps. `progress` goes from 0 to 1, and may
/// return false to stop, which gives None.
pub fn remix(
    clip: &ClipData,
    sounds: &[Sound],
    progress: impl FnMut(f32) -> bool,
) -> Result<Option<TrackData>, PlatformError> {
    remix_at(clip, sounds, MIX_BITRATE, progress)
}

fn remix_at(
    clip: &ClipData,
    sounds: &[Sound],
    bitrate: u32,
    progress: impl FnMut(f32) -> bool,
) -> Result<Option<TrackData>, PlatformError> {
    let gains: Vec<f32> = sounds.iter().map(|s| s.gain()).collect();
    mix_again(clip, &gains, bitrate, progress)
}

/// A clip to share: only the chosen sound, and only the chosen part.
pub fn for_sharing(mut clip: ClipData, mix: TrackData, part: Option<(Micros, Micros)>) -> ClipData {
    clip.tracks = vec![mix];
    if let Some((from, to)) = part {
        clip.trim(from, to);
    }
    clip
}

/// A new clip with only a part of another. Every app stays in it.
pub fn as_new(mut clip: ClipData, mix: TrackData, part: Option<(Micros, Micros)>) -> ClipData {
    clip.tracks[0] = mix;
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
    let made = encode_again(path, &Again::new(s, (f.width, f.height), (f.width, f.height)), None, |t| {
        progress(t as f32 / length)
    })?;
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

/// What `fit_into` did.
#[derive(Debug, PartialEq, Eq)]
pub enum Fitted {
    /// The copy's size in bytes.
    Done(u64),
    /// Nothing that is worth watching would fit.
    TooLong,
    Stopped,
}

/// Makes a copy to share that is never larger than `limit` bytes. The clip stays as it is.
/// A copy that came out too large is made again, and is never given to anyone.
pub fn fit_into(
    path: &Path,
    sounds: &[Sound],
    part: Option<(Micros, Micros)>,
    limit: u64,
    to: &Path,
    mut progress: impl FnMut(f32) -> bool,
) -> Result<Fitted, PlatformError> {
    let io = |e: std::io::Error| PlatformError::Os(e.to_string());
    let clip = mp4::open_clip(path).map_err(io)?;
    let f = clip.video_format.clone();
    let mut cut = clip.clone();
    let (from, until) = match part {
        Some((a, b)) => cut.trim(a, b),
        None => (0, clip.end - clip.start),
    };
    let length = until - from;
    // The picture as it is, when that already fits. Every place can play H.264.
    let bytes: u64 = cut.video.iter().map(|p| p.data.len() as u64).sum();
    let as_it_is = f.codec == VideoCodec::H264 && bytes < limit;
    let good = plan(limit, length, (f.width, f.height), f.fps);
    if good.is_none() && !as_it_is {
        return Ok(Fitted::TooLong);
    }
    let mut p = good.unwrap_or_else(|| any(limit, length, (f.width, f.height), f.fps));
    let Some(mix) = remix_at(&clip, sounds, p.sound, |v| progress(v * 0.1))? else {
        return Ok(Fitted::Stopped);
    };
    let mut new = to.as_os_str().to_owned();
    new.push(".new");
    let new = PathBuf::from(new);
    let write = |video: Option<(VideoFormat, Vec<VideoPacket>)>| {
        let mut c = for_sharing(clip.clone(), mix.clone(), part);
        if let Some((format, video)) = video {
            c = with_video(c, format, video);
        }
        // An earlier try, or one from a day when the power went out.
        let _ = std::fs::remove_file(&new);
        mp4::save_clip(&c, &new)?;
        Ok(new.metadata()?.len())
    };
    let mut make = || {
        if as_it_is {
            let size = write(None).map_err(io)?;
            if size <= limit {
                return Ok(Fitted::Done(size));
            }
        }
        if good.is_none() {
            return Ok(Fitted::TooLong);
        }
        let mut room = limit as f64;
        for _ in 0..TRIES {
            let Plan { size, fps, rate, .. } = p;
            let s = VideoSettings { codec: VideoCodec::H264, fps, ..Default::default() };
            let how = Again {
                rate: Some(rate),
                part: Some((from, until)),
                ..Again::new(s, (f.width, f.height), size)
            };
            let made =
                encode_again(path, &how, None, |t| progress(0.1 + 0.9 * t as f32 / length.max(1) as f32))?;
            let Some(video) = made else { return Ok(Fitted::Stopped) };
            let size = write(Some(video)).map_err(io)?;
            if size <= limit {
                return Ok(Fitted::Done(size));
            }
            // Asks for less by as much as it went over, and then a little more. A smaller
            // picture follows when the rate gets too low for this one.
            room *= (limit as f64 / size as f64).min(0.95) * 0.92;
            p = any(room as u64, length, (f.width, f.height), f.fps);
        }
        Ok(Fitted::TooLong)
    };
    let result = make();
    if !matches!(result, Ok(Fitted::Done(_))) {
        let _ = std::fs::remove_file(&new);
        return result;
    }
    std::fs::rename(&new, to).map_err(io)?;
    result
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

/// A phone's shape.
const UPRIGHT: (u32, u32) = (1080, 1920);

/// Writes an upright copy of a clip, for the places where people watch on a phone.
pub fn upright(
    path: &Path,
    sounds: &[Sound],
    part: Option<(Micros, Micros)>,
    shape: Shape,
    limit: u64,
    to: &Path,
    mut progress: impl FnMut(f32) -> bool,
) -> Result<Fitted, PlatformError> {
    let io = |e: std::io::Error| PlatformError::Os(e.to_string());
    let clip = mp4::open_clip(path).map_err(io)?;
    let f = clip.video_format.clone();
    let (from, until) = match part {
        Some((a, b)) => clip.clone().trim(a, b),
        None => (0, clip.end - clip.start),
    };
    let length = (until - from).max(1);
    // Good enough for any phone, and no more than fits.
    let most = (limit as f64 * 8.0 * 0.9 / (length as f64 / 1e6)) as u64;
    let rate = most.saturating_sub(192_000).min(16_000_000) as u32;
    if rate < 1_500_000 {
        return Ok(Fitted::TooLong);
    }
    let Some(mix) = remix_at(&clip, sounds, 192_000, |v| progress(v * 0.1))? else {
        return Ok(Fitted::Stopped);
    };
    let s = VideoSettings { codec: VideoCodec::H264, fps: f.fps.min(60), ..Default::default() };
    let how = Again {
        rate: Some(rate),
        part: Some((from, until)),
        shape,
        ..Again::new(s, (f.width, f.height), UPRIGHT)
    };
    let made = encode_again(path, &how, None, |t| progress(0.1 + 0.9 * t as f32 / length as f32))?;
    let Some((format, video)) = made else { return Ok(Fitted::Stopped) };
    let c = with_video(for_sharing(clip, mix, part), format, video);
    mp4::save_clip(&c, to).map_err(io)?;
    Ok(Fitted::Done(to.metadata().map_err(io)?.len()))
}
