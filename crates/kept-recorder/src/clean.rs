//! Takes noise out of the microphone in clips that are already saved.

use kept_core::mixer::default_in_mix;
use kept_core::voice::CleanVoice;
use kept_core::{mp4, SourceKind};
use kept_platform::{clean_track, mix_again, PlatformError, MIX_BITRATE};
use std::path::Path;
use std::time::{Duration, SystemTime};

/// A program that is reading the clip may keep it from being changed for a while.
const TRIES: u32 = 12;
const TRY_AGAIN: Duration = Duration::from_secs(5);

/// Returns false when there was nothing to clean, or the clip was changed meanwhile. The
/// clip stays as it is then, and also when anything goes wrong.
pub fn clean_clip(
    path: &Path,
    new_cleaner: impl Fn() -> Result<Box<dyn CleanVoice>, String>,
) -> Result<bool, PlatformError> {
    let os = |e: std::io::Error| PlatformError::Os(e.to_string());
    let before = version(path).map_err(os)?;
    let mut clip = mp4::open_clip(path).map_err(os)?;
    let voices: Vec<_> =
        (1..clip.tracks.len()).filter(|n| clip.tracks[*n].source.kind == SourceKind::Microphone).collect();
    if voices.is_empty() {
        return Ok(false);
    }
    for n in voices {
        let mut cleaner = new_cleaner().map_err(PlatformError::Os)?;
        clip.tracks[n] = clean_track(&clip, &clip.tracks[n], &mut *cleaner)?;
    }
    let in_mix = |k| if default_in_mix(k) { 1.0 } else { 0.0 };
    let gains: Vec<f32> = clip.tracks.iter().skip(1).map(|t| in_mix(t.source.kind)).collect();
    if let Some(mix) = mix_again(&clip, &gains, MIX_BITRATE, |_| true)? {
        clip.tracks[0] = mix;
    }
    for left in (0..TRIES).rev() {
        // The user may have edited, renamed or deleted it.
        if version(path).ok() != Some(before) {
            return Ok(false);
        }
        match mp4::replace_clip(&clip, path) {
            Ok(()) => return Ok(true),
            Err(e) if left == 0 => return Err(os(e)),
            Err(_) => std::thread::sleep(TRY_AGAIN),
        }
    }
    Ok(false)
}

fn version(path: &Path) -> std::io::Result<(u64, SystemTime)> {
    let m = path.metadata()?;
    Ok((m.len(), m.modified()?))
}
