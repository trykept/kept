//! Opens clips that Kept wrote, ready to be changed and written again.

use super::{codec_config, read_highlight, read_sources, walk};
use crate::buffer::{ClipData, TrackData};
use crate::spill::SpillFile;
use crate::types::*;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use std::sync::Arc;

const MAX_HEADER: u64 = 256 << 20;

fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("this is not a whole Kept clip: {what}"))
}

/// Reads numbers in order, and gives an error at the end instead of stopping the program.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> io::Result<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n).ok_or_else(|| bad("a part is too short"))?;
        self.0 = b;
        Ok(a)
    }

    fn u16(&mut self) -> io::Result<u16> {
        self.take(2).map(|b| u16::from_be_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> io::Result<u32> {
        self.take(4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// A table: how many entries, then that many entries of `words` numbers each.
    fn table(&mut self, words: usize) -> io::Result<Vec<u32>> {
        let count = self.u32()? as usize;
        let bytes = self.take(count.checked_mul(words * 4).ok_or_else(|| bad("a table is too long"))?)?;
        Ok(bytes.as_chunks::<4>().0.iter().map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]])).collect())
    }
}

fn children(data: &[u8]) -> io::Result<Vec<([u8; 4], &[u8])>> {
    let (mut out, mut b) = (vec![], Bytes(data));
    while !b.0.is_empty() {
        let size = b.u32()? as usize;
        let kind = b.take(4)?;
        let body = b.take(size.checked_sub(8).ok_or_else(|| bad("a box is too short"))?)?;
        out.push(([kind[0], kind[1], kind[2], kind[3]], body));
    }
    Ok(out)
}

fn child<'a>(data: &'a [u8], path: &[&[u8; 4]]) -> io::Result<&'a [u8]> {
    path.iter().try_fold(data, |d, kind| {
        let found = children(d)?.into_iter().find(|(k, _)| k == *kind);
        found.map(|(_, body)| body).ok_or_else(|| bad("a part is missing"))
    })
}

/// A box's contents after its version and flags.
fn full<'a>(data: &'a [u8], path: &[&[u8; 4]]) -> io::Result<Bytes<'a>> {
    let mut b = Bytes(child(data, path)?);
    b.take(4)?;
    Ok(b)
}

struct Samples {
    data: Vec<PacketData>,
    durations: Vec<u32>,
}

fn samples(stbl: &[u8], file: &Arc<SpillFile>, file_size: u64) -> io::Result<Samples> {
    let mut stsz = full(stbl, &[b"stsz"])?;
    stsz.u32()?;
    let sizes = stsz.table(1)?;

    let mut durations = Vec::with_capacity(sizes.len());
    for run in full(stbl, &[b"stts"])?.table(2)?.as_chunks::<2>().0 {
        if run[0] as usize > sizes.len() - durations.len() {
            return Err(bad("the times do not match the pictures"));
        }
        durations.resize(durations.len() + run[0] as usize, run[1]);
    }

    let chunks: Vec<u64> = match child(stbl, &[b"stco"]) {
        Ok(_) => full(stbl, &[b"stco"])?.table(1)?.into_iter().map(u64::from).collect(),
        Err(_) => {
            let pairs = full(stbl, &[b"co64"])?.table(2)?;
            pairs.as_chunks::<2>().0.iter().map(|p| (u64::from(p[0]) << 32) | u64::from(p[1])).collect()
        }
    };
    let runs = full(stbl, &[b"stsc"])?.table(3)?;
    let mut data = Vec::with_capacity(sizes.len());
    for (n, run) in runs.as_chunks::<3>().0.iter().enumerate() {
        let next = runs.get(n * 3 + 3).map_or(chunks.len(), |f| (*f as usize).saturating_sub(1));
        let range = (run[0] as usize).saturating_sub(1)..next;
        for start in chunks.get(range).ok_or_else(|| bad("its chunks do not match"))? {
            let mut offset = *start;
            for _ in 0..run[1] {
                let len = *sizes.get(data.len()).ok_or_else(|| bad("its chunks do not match"))?;
                let end = offset.checked_add(u64::from(len)).filter(|e| *e <= file_size);
                data.push(PacketData::File { file: file.clone(), offset, len });
                offset = end.ok_or_else(|| bad("its data is cut off"))?;
            }
        }
    }
    if data.len() != sizes.len() || durations.len() != sizes.len() || data.is_empty() {
        return Err(bad("its tables do not match"));
    }
    Ok(Samples { data, durations })
}

fn video_format(stsd: &[u8], durations: &[u32]) -> io::Result<VideoFormat> {
    let mut b = Bytes(stsd);
    b.take(8)?;
    let (kind, entry) = *children(b.0)?.first().ok_or_else(|| bad("no video format"))?;
    let (codec, config) = match &kind {
        b"avc1" => (VideoCodec::H264, b"avcC"),
        b"hvc1" => (VideoCodec::Hevc, b"hvcC"),
        b"av01" => (VideoCodec::Av1, b"av1C"),
        _ => return Err(bad("an unknown video format")),
    };
    let mut e = Bytes(entry);
    e.take(24)?;
    let (width, height) = (u32::from(e.u16()?), u32::from(e.u16()?));
    e.take(50)?;
    let parameter_sets = codec_config::from_config(codec, child(e.0, &[config])?)?;
    // Pauses in the game make some frames longer, so the usual length counts.
    let mut sorted = durations.to_vec();
    let middle = sorted.len() / 2;
    let usual = *sorted.select_nth_unstable(middle).1;
    let fps = (super::boxes::VIDEO_SCALE + usual / 2) / usual.max(1);
    Ok(VideoFormat { codec, width, height, fps, parameter_sets })
}

fn audio_asc(stsd: &[u8]) -> io::Result<Vec<u8>> {
    let mut b = Bytes(stsd);
    b.take(8)?;
    let entry = child(b.0, &[b"mp4a"])?;
    let mut esds = full(entry.get(28..).ok_or_else(|| bad("no sound format"))?, &[b"esds"])?;
    // The fixed layout that `boxes::audio_entry` writes.
    let body = esds.take(5 + 2 + 13 + 2)?;
    if body[20] != 5 {
        return Err(bad("an unknown sound format"));
    }
    Ok(esds.take(usize::from(body[21]))?.to_vec())
}

fn to_micros(ticks: i64, scale: u32) -> Micros {
    (ticks * 1_000_000 + i64::from(scale) / 2).div_euclid(i64::from(scale))
}

/// Opens a clip without loading its picture or sound. Fails for files that Kept did not write.
pub fn open_clip(path: &Path) -> io::Result<ClipData> {
    let mut input = File::open(path)?;
    let size = input.metadata()?.len();
    let (mut moov, mut has_data) = (vec![], false);
    let whole = walk(&mut input, |file, kind, len| {
        has_data |= kind == *b"mdat";
        if kind == *b"moov" && len <= MAX_HEADER {
            moov = vec![0; len as usize];
            file.read_exact(&mut moov)?;
        }
        Ok(false)
    })?;
    if !whole || !has_data {
        return Err(bad("it is cut off"));
    }
    let sources = read_sources(path)?;
    let file = Arc::new(SpillFile::borrow(path)?);

    let (mut video, mut audio_format, mut tracks, mut start) = (None, None, vec![], 0);
    for (_, trak) in children(&moov)?.into_iter().filter(|(k, _)| k == b"trak") {
        let stbl = child(trak, &[b"mdia", b"minf", b"stbl"])?;
        let s = samples(stbl, &file, size)?;
        let stsd = child(stbl, &[b"stsd"])?;
        if video.is_none() {
            video = Some((video_format(stsd, &s.durations)?, s, full(stbl, &[b"stss"])?.table(1)?));
            continue;
        }
        let source = sources.get(tracks.len()).ok_or_else(|| bad("its apps are not listed"))?.clone();
        if audio_format.is_none() {
            let mut elst = full(trak, &[b"edts", b"elst"])?;
            elst.take(8)?;
            let skipped = elst.u32()?;
            // Whole blocks are the encoder's delay. The rest is where the clip starts in a block.
            let lead = skipped % BLOCK_FRAMES as u32;
            start = to_micros(i64::from(lead), SAMPLE_RATE);
            // Silent packets are the smallest.
            let quiet = s.data.iter().min_by_key(|d| d.len()).map(PacketData::load).transpose()?;
            audio_format = Some(AudioFormat {
                asc: audio_asc(stsd)?,
                priming_frames: skipped - lead,
                silence: quiet.unwrap_or_else(|| Vec::new().into()),
            });
        }
        let packets = (0..).zip(s.data).map(|(block, data)| AudioPacket { block, data }).collect();
        tracks.push(TrackData { source, packets });
    }
    let (video_format, s, keys) = video.ok_or_else(|| bad("no picture"))?;
    let audio_format = audio_format.ok_or_else(|| bad("no sound"))?;
    if tracks.len() != sources.len() || tracks[0].source.kind != SourceKind::Mix {
        return Err(bad("its apps are not listed"));
    }
    let scale = super::boxes::VIDEO_SCALE;
    let mut at = 0i64;
    let mut video = Vec::with_capacity(s.data.len());
    for (data, d) in s.data.into_iter().zip(s.durations) {
        let pts = start + to_micros(at, scale);
        at += i64::from(d);
        let duration = start + to_micros(at, scale) - pts;
        video.push(VideoPacket { pts, duration, keyframe: false, data });
    }
    for k in keys {
        let p = (k as usize).checked_sub(1).and_then(|k| video.get_mut(k));
        p.ok_or_else(|| bad("its keyframes do not match"))?.keyframe = true;
    }
    if !video[0].keyframe {
        return Err(bad("it does not start with a whole picture"));
    }
    let end = start + to_micros(at, scale);
    Ok(ClipData { video_format, audio_format, video, tracks, start, end, highlight: read_highlight(path)? })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_parts_are_errors() {
        assert!(Bytes(&[1, 2]).u32().is_err());
        assert!(Bytes(&[255; 8]).table(3).is_err());
        assert!(children(&[0, 0, 0, 4, 1, 2, 3, 4]).is_err());
    }
}
