//! Clip files: one video track, the mix, and a track for every app.

mod boxes;
pub mod codec_config;
mod long;
mod read;

pub use long::LongFile;
pub use read::open_clip;

use crate::buffer::ClipData;
use crate::highlights::Highlight;
use crate::types::*;
use boxes::{make, Media, Track, VIDEO_SCALE};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Marks the box that lists a clip's sources.
const SOURCES_ID: [u8; 16] = *b"kept-audio-track";
/// Marks the box that says why Kept saved a clip by itself.
const HIGHLIGHT_ID: [u8; 16] = *b"kept-highlight-1";
const PARTIAL: &str = "partial";

struct Layout<'a> {
    header: Vec<u8>,
    /// Every sample in file order.
    samples: Vec<&'a PacketData>,
}

fn ticks(t: Micros) -> i64 {
    (t * i64::from(VIDEO_SCALE) + 500_000) / 1_000_000
}

fn layout<'a>(clip: &'a ClipData, silence: &'a PacketData) -> io::Result<Layout<'a>> {
    let last = clip.video.last().ok_or_else(|| io::Error::other("a clip needs video"))?;
    let end = last.pts + last.duration;
    let duration = ticks(end - clip.start) as u32;

    // Each track's samples, and when each one is played, in microseconds from the start.
    let mut data: Vec<Vec<(&PacketData, Micros)>> = vec![];
    let mut tracks = vec![];

    let mut times: Vec<i64> = clip.video.iter().map(|p| ticks(p.pts - clip.start)).collect();
    times.push(i64::from(duration));
    data.push(clip.video.iter().map(|p| (&p.data, p.pts - clip.start)).collect());
    tracks.push(Track {
        media: Media::Video(&clip.video_format),
        name: "Video",
        enabled: true,
        media_start: 0,
        durations: times.windows(2).map(|w| (w[1] - w[0]) as u32).collect(),
        sizes: vec![],
        keyframes: (1..).zip(&clip.video).filter(|(_, p)| p.keyframe).map(|(n, _)| n).collect(),
        chunk_samples: vec![],
        chunk_offsets: vec![],
    });

    let priming = clip.audio_format.priming_frames;
    let first = micros_to_block(clip.start);
    let count = micros_to_block(end) + i64::from(priming.div_ceil(BLOCK_FRAMES as u32)) - first + 1;
    let start_frame = (clip.start * i64::from(SAMPLE_RATE) + 500_000).div_euclid(1_000_000);
    let lead = (start_frame - first * BLOCK_FRAMES as i64).max(0) as u32;
    for t in &clip.tracks {
        let packets: HashMap<i64, &PacketData> = t.packets.iter().map(|p| (p.block, &p.data)).collect();
        let sample = |n| (*packets.get(&(first + n)).unwrap_or(&silence), block_to_micros(n));
        data.push((0..count).map(sample).collect());
        tracks.push(Track {
            media: Media::Audio(&clip.audio_format),
            name: &t.source.name,
            enabled: t.source.kind == SourceKind::Mix,
            media_start: priming + lead,
            durations: vec![BLOCK_FRAMES as u32; count as usize],
            sizes: vec![],
            keyframes: vec![],
            chunk_samples: vec![],
            chunk_offsets: vec![],
        });
    }
    for (t, d) in tracks.iter_mut().zip(&data) {
        t.sizes = d.iter().map(|(p, _)| p.len() as u32).collect();
    }

    // Store about a second of each track in turn, so players need not jump around.
    let mut samples = vec![];
    let mut position = 0u64;
    let mut next = vec![0; data.len()];
    let mut until = 1_000_000;
    while next.iter().zip(&data).any(|(n, d)| *n < d.len()) {
        for ((t, d), n) in tracks.iter_mut().zip(&data).zip(&mut next) {
            let chunk = &d[*n..];
            let chunk = &chunk[..chunk.iter().take_while(|(_, at)| *at < until).count()];
            if chunk.is_empty() {
                continue;
            }
            t.chunk_samples.push(chunk.len() as u32);
            t.chunk_offsets.push(position);
            position += chunk.iter().map(|(p, _)| p.len() as u64).sum::<u64>();
            samples.extend(chunk.iter().map(|(p, _)| *p));
            *n += chunk.len();
        }
        until += 1_000_000;
    }

    let ftyp = make(b"ftyp", &[b"isom", &512u32.to_be_bytes(), b"isomiso2mp41"]);
    let list: Vec<&SourceInfo> = clip.tracks.iter().map(|t| &t.source).collect();
    let sources = make(b"uuid", &[&SOURCES_ID, &serde_json::to_vec(&list)?]);
    let highlight = match &clip.highlight {
        Some(h) => make(b"uuid", &[&HIGHLIGHT_ID, &serde_json::to_vec(h)?]),
        None => vec![],
    };
    // Offsets count from the start of the file, so the header's size must be known first.
    let large = position > u64::from(u32::MAX) - (64 << 20);
    let fixed = ftyp.len() + sources.len() + highlight.len() + 16;
    let base = (fixed + boxes::moov(&tracks, duration, large)?.len()) as u64;
    for t in &mut tracks {
        t.chunk_offsets.iter_mut().for_each(|o| *o += base);
    }
    let moov = boxes::moov(&tracks, duration, large)?;
    let mdat = [&1u32.to_be_bytes()[..], b"mdat", &(position + 16).to_be_bytes()].concat();
    Ok(Layout { header: [ftyp, moov, sources, highlight, mdat].concat(), samples })
}

/// Everything that comes before the encoded data.
pub fn header(clip: &ClipData) -> io::Result<Vec<u8>> {
    let silence = PacketData::Memory(clip.audio_format.silence.clone());
    Ok(layout(clip, &silence)?.header)
}

pub fn write_clip(clip: &ClipData, out: &mut impl Write) -> io::Result<()> {
    let silence = PacketData::Memory(clip.audio_format.silence.clone());
    let l = layout(clip, &silence)?;
    out.write_all(&l.header)?;
    for s in l.samples {
        out.write_all(&s.load()?)?;
    }
    Ok(())
}

fn partial_path(p: &Path) -> PathBuf {
    let mut name = p.as_os_str().to_owned();
    name.push(".");
    name.push(PARTIAL);
    name.into()
}

/// Saves a clip under a temporary name, then renames it once it is safely on disk.
pub fn save_clip(clip: &ClipData, final_path: &Path) -> io::Result<()> {
    if final_path.exists() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    if let Some(dir) = final_path.parent() {
        fs::create_dir_all(dir)?;
    }
    let partial = partial_path(final_path);
    let write = || {
        let mut out = BufWriter::with_capacity(1 << 20, File::create(&partial)?);
        write_clip(clip, &mut out)?;
        out.into_inner()?.sync_all()?;
        fs::rename(&partial, final_path)
    };
    write().inspect_err(|_| {
        let _ = fs::remove_file(&partial);
    })
}

/// Puts a changed clip in place of the old file, which stays untouched if anything goes wrong.
pub fn replace_clip(clip: &ClipData, path: &Path) -> io::Result<()> {
    let mut name = path.as_os_str().to_owned();
    name.push(".new");
    let new = PathBuf::from(name);
    let _ = fs::remove_file(&new);
    save_clip(clip, &new)?;
    let swap = || {
        let written = open_clip(&new)?;
        if written.video.len() != clip.video.len() || written.tracks.len() != clip.tracks.len() {
            return Err(io::Error::other("the new file did not read back correctly"));
        }
        drop(written);
        // Deleted or renamed meanwhile, which must not bring it back.
        if !path.exists() {
            return Err(io::ErrorKind::NotFound.into());
        }
        fs::rename(&new, path)
    };
    swap().inspect_err(|_| {
        let _ = fs::remove_file(&new);
    })
}

/// Calls `visit` with each top-level box: its type, where its contents start, and their size.
/// Returns whether the boxes fill the file exactly.
fn walk(
    file: &mut File,
    mut visit: impl FnMut(&mut File, [u8; 4], u64) -> io::Result<bool>,
) -> io::Result<bool> {
    let end = file.metadata()?.len();
    let mut at = 0;
    while at + 8 <= end {
        file.seek(SeekFrom::Start(at))?;
        let mut head = [0; 8];
        file.read_exact(&mut head)?;
        let mut size = u64::from(u32::from_be_bytes([head[0], head[1], head[2], head[3]]));
        let mut used = 8;
        if size == 1 && at + 16 <= end {
            let mut large = [0; 8];
            file.read_exact(&mut large)?;
            size = u64::from_be_bytes(large);
            used = 16;
        }
        if size < used || at.checked_add(size).is_none_or(|e| e > end) {
            return Ok(false);
        }
        if visit(file, [head[4], head[5], head[6], head[7]], size - used)? {
            break;
        }
        at += size;
    }
    Ok(at == end)
}

/// The contents of a box that Kept wrote.
fn read_own(path: &Path, id: [u8; 16]) -> io::Result<Option<Vec<u8>>> {
    let mut found = None;
    walk(&mut File::open(path)?, |file, kind, size| {
        if kind != *b"uuid" || !(16..1 << 20).contains(&size) {
            return Ok(false);
        }
        let mut body = vec![0; size as usize];
        file.read_exact(&mut body)?;
        if body[..16] != id {
            return Ok(false);
        }
        found = Some(body.split_off(16));
        Ok(true)
    })?;
    Ok(found)
}

/// Lists the sources of a clip's audio tracks, in track order. Empty for other MP4 files.
pub fn read_sources(path: &Path) -> io::Result<Vec<SourceInfo>> {
    let found = read_own(path, SOURCES_ID)?;
    Ok(found.map(|b| serde_json::from_slice(&b)).transpose()?.unwrap_or_default())
}

/// Why Kept saved a clip by itself. None for other clips, and for plays of a newer Kept.
pub fn read_highlight(path: &Path) -> io::Result<Option<Highlight>> {
    Ok(read_own(path, HIGHLIGHT_ID)?.and_then(|b| serde_json::from_slice(&b).ok()))
}

/// How long a clip is, read from its first few bytes of description. Zero when it does not say.
pub fn read_length(path: &Path) -> io::Result<Micros> {
    let mut found = 0;
    walk(&mut File::open(path)?, |file, kind, size| {
        if kind != *b"moov" || size < 28 {
            return Ok(false);
        }
        // Clips that Kept writes start with this box, in its short form.
        let mut head = [0; 28];
        file.read_exact(&mut head)?;
        let number =
            |at: usize| i64::from(u32::from_be_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]));
        if head[4..9] == *b"mvhd\0" && number(20) > 0 {
            found = number(24) * 1_000_000 / number(20);
        }
        Ok(true)
    })?;
    Ok(found)
}

/// What a crash during saving left behind.
#[derive(Debug, Default)]
pub struct Interrupted {
    /// Clips that were whole after all, under their final names.
    pub recovered: Vec<PathBuf>,
    /// Files that stop part of the way, kept under a name that is not looked at again.
    pub incomplete: Vec<PathBuf>,
}

/// Finishes saves that a crash interrupted after all data was written.
pub fn recover_partials(dir: &Path) -> io::Result<Interrupted> {
    let mut found = Interrupted::default();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().is_none_or(|e| e != PARTIAL) {
            continue;
        }
        let whole = || {
            let mut has_data = false;
            let ends_well = walk(&mut File::open(&path)?, |_, kind, _| {
                has_data |= kind == *b"mdat";
                Ok(false)
            })?;
            io::Result::Ok(ends_well && has_data)
        };
        let saved = long::checkpoint_path(&path);
        let good = whole()? || (saved.exists() && long::restore(&path).is_ok());
        if good {
            let _ = fs::remove_file(&saved);
        }
        let clip = path.with_extension("");
        let (list, mut target) = if good {
            (&mut found.recovered, clip.clone())
        } else {
            (&mut found.incomplete, path.with_extension("incomplete"))
        };
        if target.exists() {
            let (stem, end) = (clip.file_stem().unwrap_or_default(), target.extension().unwrap_or_default());
            target = dir.join(format!("{} (recovered).{}", stem.to_string_lossy(), end.to_string_lossy()));
        }
        if !target.exists() {
            fs::rename(&path, &target)?;
            list.push(target);
        }
    }
    Ok(found)
}
