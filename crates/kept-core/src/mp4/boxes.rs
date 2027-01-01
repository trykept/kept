//! The boxes that make up an MP4 file.

use super::codec_config::config_box;
use crate::types::*;
use std::io;

pub const VIDEO_SCALE: u32 = 90_000;

pub fn make(kind: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let size = 8 + parts.iter().map(|p| p.len()).sum::<usize>();
    let mut out = Vec::with_capacity(size);
    out.extend((size as u32).to_be_bytes());
    out.extend(kind);
    parts.iter().for_each(|p| out.extend_from_slice(p));
    out
}

/// A box that starts with a version and flags.
fn full(kind: &[u8; 4], version: u8, flags: u32, parts: &[&[u8]]) -> Vec<u8> {
    let head = ((u32::from(version) << 24) | flags).to_be_bytes();
    make(kind, &[&[&head[..]], parts].concat())
}

fn words(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|w| w.to_be_bytes()).collect()
}

/// Consecutive equal values as (count, value) pairs.
fn runs(values: impl Iterator<Item = u32>) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = vec![];
    for v in values {
        match out.last_mut() {
            Some((n, last)) if *last == v => *n += 1,
            _ => out.push((1, v)),
        }
    }
    out
}

pub enum Media<'a> {
    Video(&'a VideoFormat),
    Audio(&'a AudioFormat),
}

pub struct Track<'a> {
    pub media: Media<'a>,
    pub name: &'a str,
    pub enabled: bool,
    /// Where playback starts inside the media, in the media's own time scale.
    pub media_start: u32,
    /// In the media's own time scale.
    pub durations: Vec<u32>,
    pub sizes: Vec<u32>,
    /// Numbers of the keyframes, counted from 1.
    pub keyframes: Vec<u32>,
    /// Samples in each chunk, and where each chunk starts.
    pub chunk_samples: Vec<u32>,
    pub chunk_offsets: Vec<u64>,
}

const MATRIX: [u32; 9] = [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x4000_0000];

/// `duration` is the clip's length in units of `VIDEO_SCALE`.
pub fn moov(tracks: &[Track], duration: u32, large: bool) -> io::Result<Vec<u8>> {
    let head = [
        words(&[0, 0, VIDEO_SCALE, duration, 0x10000, 0x0100_0000, 0, 0]),
        words(&MATRIX),
        words(&[0, 0, 0, 0, 0, 0, tracks.len() as u32 + 1]),
    ]
    .concat();
    let mut parts = vec![full(b"mvhd", 0, 0, &[&head])];
    for (n, t) in tracks.iter().enumerate() {
        parts.push(trak(t, n as u32 + 1, duration, large)?);
    }
    Ok(make(b"moov", &parts.iter().map(|p| &p[..]).collect::<Vec<_>>()))
}

fn trak(t: &Track, id: u32, duration: u32, large: bool) -> io::Result<Vec<u8>> {
    let (scale, handler, media_head) = match t.media {
        Media::Video(_) => (VIDEO_SCALE, b"vide", full(b"vmhd", 0, 1, &[&[0; 8]])),
        Media::Audio(_) => (SAMPLE_RATE, b"soun", full(b"smhd", 0, 0, &[&[0; 4]])),
    };
    let (group_and_volume, width, height) = match t.media {
        Media::Video(f) => ([0, 0, 0, 0, 0, 0, 0, 0], f.width << 16, f.height << 16),
        // Alternate group 1: a player picks one of the audio tracks.
        Media::Audio(_) => ([0, 0, 0, 1, 1, 0, 0, 0], 0, 0),
    };
    let tkhd = [
        words(&[0, 0, id, 0, duration, 0, 0]),
        group_and_volume.to_vec(),
        words(&MATRIX),
        words(&[width, height]),
    ]
    .concat();
    let elst = full(b"elst", 0, 0, &[&words(&[1, duration, t.media_start, 0x10000])]);
    let media_duration = t.durations.iter().sum();
    let mdhd = [words(&[0, 0, scale, media_duration]), vec![0x55, 0xc4, 0, 0]].concat();
    let hdlr = [&[0; 4], &handler[..], &[0; 12], t.name.as_bytes(), &[0]].concat();
    let url = full(b"url ", 0, 1, &[]);
    let minf = make(
        b"minf",
        &[&media_head, &make(b"dinf", &[&full(b"dref", 0, 0, &[&words(&[1]), &url])]), &stbl(t, large)?],
    );
    let mdia = make(b"mdia", &[&full(b"mdhd", 0, 0, &[&mdhd]), &full(b"hdlr", 0, 0, &[&hdlr]), &minf]);
    let flags = if t.enabled { 7 } else { 6 };
    Ok(make(b"trak", &[&full(b"tkhd", 0, flags, &[&tkhd]), &make(b"edts", &[&elst]), &mdia]))
}

fn stbl(t: &Track, large: bool) -> io::Result<Vec<u8>> {
    let entry = match t.media {
        Media::Video(f) => video_entry(f)?,
        Media::Audio(f) => audio_entry(f),
    };
    let time = runs(t.durations.iter().copied());
    let time_words: Vec<u32> = time.iter().flat_map(|(n, d)| [*n, *d]).collect();
    let mut chunk = 1;
    let mut chunks = vec![];
    for (n, samples) in runs(t.chunk_samples.iter().copied()) {
        chunks.extend([chunk, samples, 1]);
        chunk += n;
    }
    let mut out = [
        full(b"stsd", 0, 0, &[&words(&[1]), &entry]),
        full(b"stts", 0, 0, &[&words(&[time.len() as u32]), &words(&time_words)]),
        full(b"stsc", 0, 0, &[&words(&[chunks.len() as u32 / 3]), &words(&chunks)]),
        full(b"stsz", 0, 0, &[&words(&[0, t.sizes.len() as u32]), &words(&t.sizes)]),
    ]
    .concat();
    let count = words(&[t.chunk_offsets.len() as u32]);
    if large {
        let at: Vec<u8> = t.chunk_offsets.iter().flat_map(|o| o.to_be_bytes()).collect();
        out.extend(full(b"co64", 0, 0, &[&count, &at]));
    } else {
        let at: Vec<u32> = t.chunk_offsets.iter().map(|o| *o as u32).collect();
        out.extend(full(b"stco", 0, 0, &[&count, &words(&at)]));
    }
    if matches!(t.media, Media::Video(_)) {
        out.extend(full(b"stss", 0, 0, &[&words(&[t.keyframes.len() as u32]), &words(&t.keyframes)]));
    }
    Ok(make(b"stbl", &[&out]))
}

fn video_entry(f: &VideoFormat) -> io::Result<Vec<u8>> {
    let (entry, config_kind, config) = config_box(f)?;
    let size = [(f.width as u16).to_be_bytes(), (f.height as u16).to_be_bytes()].concat();
    let head = [&[0, 0, 0, 0, 0, 0, 0, 1][..], &[0; 16], &size].concat();
    // 72 dpi, one frame per sample, no compressor name, 24 bit colour.
    let rest = [&words(&[0x48_0000, 0x48_0000, 0])[..], &[0, 1], &[0; 32], &[0, 24, 0xff, 0xff]].concat();
    // BT.709, limited range.
    let colour = make(b"colr", &[b"nclx", &[0, 1, 0, 1, 0, 1, 0]]);
    Ok(make(entry, &[&head, &rest, &make(config_kind, &[&config]), &colour]))
}

fn audio_entry(f: &AudioFormat) -> Vec<u8> {
    let descriptor = |tag: u8, body: &[u8]| [&[tag, body.len() as u8][..], body].concat();
    let decoder = [&[0x40, 0x15, 0, 0, 0][..], &words(&[0, 0]), &descriptor(5, &f.asc)].concat();
    let stream = [&[0, 0, 0][..], &descriptor(4, &decoder), &descriptor(6, &[2])].concat();
    let esds = full(b"esds", 0, 0, &[&descriptor(3, &stream)]);
    let head = [&[0, 0, 0, 0, 0, 0, 0, 1][..], &[0; 8], &[0, 2, 0, 16, 0, 0, 0, 0]].concat();
    make(b"mp4a", &[&head, &words(&[SAMPLE_RATE << 16]), &esds])
}
