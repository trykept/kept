//! Makes tracks of a saved clip again. The pictures and the other tracks stay as they are.

use crate::{new_aac_decoder, new_aac_encoder, PlatformError};
use kept_core::buffer::{ClipData, TrackData};
use kept_core::mixer::Mixer;
use kept_core::timeline::Block;
use kept_core::voice::{to_mono, CleanVoice};
use kept_core::*;

pub const MIX_BITRATE: u32 = 160_000;
/// Extra silent blocks that push the last real ones out of the encoder.
const FLUSH: i64 = 8;

fn os(e: std::io::Error) -> PlatformError {
    PlatformError::Os(e.to_string())
}

/// Makes the first track again. `gains` has one number for each other track, and 0 leaves it
/// out. `progress` goes from 0 to 1, and may return false to stop, which gives None.
pub fn mix_again(
    clip: &ClipData,
    gains: &[f32],
    bitrate: u32,
    mut progress: impl FnMut(f32) -> bool,
) -> Result<Option<TrackData>, PlatformError> {
    let mut encoder = new_aac_encoder(bitrate)?;
    let mut mixer = Mixer::new();
    let mut heard = vec![];
    for (t, gain) in clip.tracks.iter().skip(1).zip(gains).filter(|(_, g)| **g > 0.0) {
        mixer.set_source(t.source.id, true, *gain);
        heard.push((t, new_aac_decoder(&clip.audio_format)?, 0i64));
    }
    let count = clip.tracks.iter().map(|t| t.packets.len()).max().unwrap_or(0) as i64;
    let mut packets = vec![];
    for index in 0..count + FLUSH {
        for (t, decoder, next) in &mut heard {
            // After the last packet, silence pushes out what the decoder still holds.
            let packet = match t.packets.get(index as usize) {
                Some(p) => p.data.load().map_err(os)?,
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

/// Makes one voice track again without its noise, at the same moments as before.
pub fn clean_track(
    clip: &ClipData,
    track: &TrackData,
    cleaner: &mut dyn CleanVoice,
) -> Result<TrackData, PlatformError> {
    let mut encoder = new_aac_encoder(MIX_BITRATE)?;
    let mut decoder = new_aac_decoder(&clip.audio_format)?;
    let count = track.packets.len() as i64;
    let late = (cleaner.delay() + cleaner.waiting()).div_ceil(BLOCK_FRAMES) as i64 + 1;
    let mut skip = cleaner.delay();
    let (mut mono, mut clean, mut packets, mut next) = (vec![], vec![], vec![], 0);
    for index in 0..count + FLUSH + late {
        let packet = match track.packets.get(index as usize) {
            Some(p) => p.data.load().map_err(os)?,
            None => clip.audio_format.silence.clone(),
        };
        mono.clear();
        to_mono(&decoder.decode(&packet)?, &mut mono);
        cleaner.push(&mono, &mut clean);
        let gone = skip.min(clean.len());
        clean.drain(..gone);
        skip -= gone;
        let whole = clean.len() / BLOCK_FRAMES * BLOCK_FRAMES;
        for b in clean.drain(..whole).collect::<Vec<_>>().as_chunks::<BLOCK_FRAMES>().0 {
            let samples = b.iter().flat_map(|v| [*v; CHANNELS]).collect();
            packets.extend(encoder.encode(&Block { index: next, samples, silent: false })?);
            next += 1;
        }
    }
    packets.retain(|p| p.block < count);
    Ok(TrackData { source: track.source.clone(), packets })
}
