//! A recording of any length, written to its file while it goes on.
//!
//! The encoded data goes to disk about once a second. What stays in memory is only each
//! packet's size, a few megabytes per hour.

use super::boxes::{self, make, Media, Track};
use super::{partial_path, ticks, SOURCES_ID};
use crate::types::*;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const S: Micros = 1_000_000;
/// Sound can come out of the encoders this much later than the picture.
const LATEST: Micros = 2 * S;
/// How often everything needed after a crash is saved.
const CHECKPOINT: Micros = 60 * S;
/// Where the size of the data stands: after `ftyp`, and after the size and type of `mdat`.
const SIZE_AT: u64 = 28 + 8;
const DATA_AT: u64 = 28 + 16;

struct Written {
    source: Option<SourceInfo>,
    /// Something other than silence was written.
    heard: bool,
    /// Sound that arrived but is not written yet, by block.
    waiting: BTreeMap<i64, PacketData>,
    sizes: Vec<u32>,
    chunk_samples: Vec<u32>,
    chunk_offsets: Vec<u64>,
}

impl Written {
    fn new(source: Option<SourceInfo>) -> Self {
        Self {
            source,
            heard: false,
            waiting: BTreeMap::new(),
            sizes: vec![],
            chunk_samples: vec![],
            chunk_offsets: vec![],
        }
    }
}

pub struct LongFile {
    path: PathBuf,
    /// None once the file is finished or has failed.
    out: Option<BufWriter<File>>,
    position: u64,
    video_format: VideoFormat,
    audio_format: AudioFormat,
    /// When the first picture was shown.
    start: Option<Micros>,
    /// Pictures that arrived but are not written yet.
    pictures: Vec<VideoPacket>,
    video: Written,
    /// When each written picture is shown, and when the last one ends.
    times: Vec<i64>,
    end: Micros,
    keyframes: Vec<u32>,
    tracks: Vec<Written>,
    /// Everything before this, counted from the start, is written.
    done: Micros,
    saved_at: Micros,
}

pub(super) fn checkpoint_path(partial: &Path) -> PathBuf {
    let mut name = partial.as_os_str().to_owned();
    name.push(".end");
    name.into()
}

impl LongFile {
    /// Nothing stands at `path` itself until the recording is finished.
    pub fn create(
        path: &Path,
        video_format: VideoFormat,
        audio_format: AudioFormat,
        sources: &[SourceInfo],
    ) -> io::Result<Self> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut out = BufWriter::with_capacity(1 << 20, File::create_new(partial_path(path))?);
        out.write_all(&make(b"ftyp", &[b"isom", &512u32.to_be_bytes(), b"isomiso2mp41"]))?;
        // The size is filled in at the end. Zero marks a recording that was cut off.
        out.write_all(&[&1u32.to_be_bytes()[..], b"mdat", &[0; 8]].concat())?;
        Ok(Self {
            path: path.into(),
            out: Some(out),
            position: DATA_AT,
            video_format,
            audio_format,
            start: None,
            pictures: vec![],
            video: Written::new(None),
            times: vec![],
            end: 0,
            keyframes: vec![],
            tracks: sources.iter().map(|s| Written::new(Some(s.clone()))).collect(),
            done: 0,
            saved_at: 0,
        })
    }

    /// An app that started during the recording. It is silent before.
    pub fn add_source(&mut self, s: &SourceInfo) {
        if self.track(s.id).is_none() {
            self.tracks.push(Written::new(Some(s.clone())));
        }
    }

    fn track(&mut self, id: SourceId) -> Option<&mut Written> {
        self.tracks.iter_mut().find(|t| t.source.as_ref().is_some_and(|s| s.id == id))
    }

    /// Pictures before the first keyframe are left out.
    pub fn video(&mut self, p: VideoPacket) {
        if self.start.is_none() && p.keyframe {
            self.start = Some(p.pts);
        }
        if self.start.is_some() {
            self.pictures.push(p);
        }
    }

    pub fn audio(&mut self, id: SourceId, p: AudioPacket) {
        if let Some(t) = self.track(id) {
            t.waiting.insert(p.block, p.data);
        }
    }

    /// Writes everything that is complete at this moment.
    pub fn advance(&mut self, now: Micros) -> io::Result<()> {
        let Some(start) = self.start else {
            // Sound from before the first picture is not needed.
            let old = micros_to_block(now - LATEST);
            self.tracks.iter_mut().for_each(|t| t.waiting = t.waiting.split_off(&old));
            return Ok(());
        };
        while self.done + S <= now - LATEST - start {
            self.write_until(self.done + S)?;
        }
        if self.done - self.saved_at >= CHECKPOINT {
            self.checkpoint()?;
        }
        Ok(())
    }

    fn put(&mut self, data: &PacketData) -> io::Result<u32> {
        let out = self.out.as_mut().ok_or(io::ErrorKind::NotFound)?;
        out.write_all(&data.load()?)?;
        self.position += data.len() as u64;
        Ok(data.len() as u32)
    }

    /// One part: the pictures, then each track's sound, up to this time from the start.
    fn write_until(&mut self, until: Micros) -> io::Result<()> {
        let start = self.start.unwrap_or(0);
        let ready = self.pictures.iter().take_while(|p| p.pts - start < until).count();
        let pictures: Vec<_> = self.pictures.drain(..ready).collect();
        if !pictures.is_empty() {
            let at = self.position;
            for p in &pictures {
                let size = self.put(&p.data)?;
                self.video.sizes.push(size);
                self.times.push(ticks(p.pts - start));
                self.end = p.pts + p.duration;
                if p.keyframe {
                    self.keyframes.push(self.video.sizes.len() as u32);
                }
            }
            self.video.chunk_samples.push(pictures.len() as u32);
            self.video.chunk_offsets.push(at);
        }
        let first = micros_to_block(start);
        let silence = PacketData::Memory(self.audio_format.silence.clone());
        for n in 0..self.tracks.len() {
            let (at, before) = (self.position, self.tracks[n].sizes.len());
            loop {
                let next = self.tracks[n].sizes.len() as i64;
                if block_to_micros(next) >= until {
                    break;
                }
                let data = self.tracks[n].waiting.remove(&(first + next));
                let size = self.put(data.as_ref().unwrap_or(&silence))?;
                self.tracks[n].heard |= data.is_some();
                self.tracks[n].sizes.push(size);
            }
            let t = &mut self.tracks[n];
            // What came too late can no longer be used.
            t.waiting = t.waiting.split_off(&(first + t.sizes.len() as i64));
            if t.sizes.len() > before {
                t.chunk_samples.push((t.sizes.len() - before) as u32);
                t.chunk_offsets.push(at);
            }
        }
        self.done = until;
        Ok(())
    }

    /// What follows the data in a finished file.
    fn ending(&self) -> io::Result<Vec<u8>> {
        let start = self.start.filter(|_| !self.times.is_empty());
        let start = start.ok_or_else(|| io::Error::other("nothing has been recorded yet"))?;
        let duration = ticks(self.end - start).max(1) as u32;
        let first = micros_to_block(start);
        let start_frame = (start * i64::from(SAMPLE_RATE) + 500_000).div_euclid(1_000_000);
        let lead = (start_frame - first * BLOCK_FRAMES as i64).max(0) as u32;
        let times = self.times.iter().copied().chain([i64::from(duration)]).collect::<Vec<_>>();
        let track = |w: &Written| (w.sizes.clone(), w.chunk_samples.clone(), w.chunk_offsets.clone());
        let (sizes, chunk_samples, chunk_offsets) = track(&self.video);
        let mut tracks = vec![Track {
            media: Media::Video(&self.video_format),
            name: "Video",
            enabled: true,
            media_start: 0,
            durations: times.windows(2).map(|w| (w[1] - w[0]).max(0) as u32).collect(),
            sizes,
            keyframes: self.keyframes.clone(),
            chunk_samples,
            chunk_offsets,
        }];
        let mut sources = vec![];
        // One that was added since the last part has nothing in the file yet.
        // As in clips, apps that were never heard are left out.
        let used =
            |w: &&Written, s: &SourceInfo| !w.sizes.is_empty() && (w.heard || s.kind == SourceKind::Mix);
        let named = self.tracks.iter().filter_map(|w| Some((w, w.source.as_ref()?)));
        let mut named: Vec<_> = named.filter(|(w, s)| used(w, s)).collect();
        named.sort_by_cached_key(|(_, s)| (s.kind, s.name.to_lowercase(), s.id));
        for (w, source) in named {
            let (sizes, chunk_samples, chunk_offsets) = track(w);
            sources.push(source);
            tracks.push(Track {
                media: Media::Audio(&self.audio_format),
                name: &source.name,
                enabled: source.kind == SourceKind::Mix,
                media_start: self.audio_format.priming_frames + lead,
                durations: vec![BLOCK_FRAMES as u32; sizes.len()],
                sizes,
                keyframes: vec![],
                chunk_samples,
                chunk_offsets,
            });
        }
        let large = self.position > u64::from(u32::MAX);
        let moov = boxes::moov(&tracks, duration, large)?;
        Ok([moov, make(b"uuid", &[&SOURCES_ID, &serde_json::to_vec(&sources)?])].concat())
    }

    /// Saves beside the recording what a crash would need to make it whole.
    pub fn checkpoint(&mut self) -> io::Result<()> {
        self.saved_at = self.done;
        let ending = self.ending()?;
        let position = self.position;
        let out = self.out.as_mut().ok_or(io::ErrorKind::NotFound)?;
        out.flush()?;
        out.get_ref().sync_data()?;
        let end = checkpoint_path(&partial_path(&self.path));
        let new = end.with_extension("new");
        fs::write(&new, [&position.to_be_bytes()[..], &ending].concat())?;
        fs::rename(new, end)
    }

    /// Writes what is left and gives the file its name. When the disk is full, the recording
    /// is kept up to where it was whole.
    pub fn finish(mut self) -> io::Result<PathBuf> {
        let partial = partial_path(&self.path);
        if self.start.is_none() {
            self.out = None;
            let _ = fs::remove_file(&partial);
            return Err(io::Error::other("nothing has been recorded yet"));
        }
        let last = self.pictures.last().map_or(self.end, |p| p.pts + p.duration);
        // The encoder's delay needs one more block.
        let until = last - self.start.unwrap_or(0) + 2 * block_to_micros(1);
        let written = self.write_until(until).and_then(|()| self.ending()).and_then(|ending| {
            let position = self.position;
            let out = self.out.take().ok_or(io::ErrorKind::NotFound)?;
            close(&out.into_inner()?, position, &ending)
        });
        self.out = None;
        let end = checkpoint_path(&partial);
        if let Err(e) = written {
            if !end.exists() {
                return Err(e);
            }
            restore(&partial)?;
        }
        let _ = fs::remove_file(&end);
        let stem = self.path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let others = (2..).map(|n| self.path.with_file_name(format!("{stem} ({n}).mp4")));
        let free = std::iter::once(self.path.clone()).chain(others).find(|p| !p.exists());
        let path = free.unwrap_or_else(|| self.path.clone());
        fs::rename(&partial, &path)?;
        Ok(path)
    }
}

/// Adds the ending, and then fills in the size that makes the file whole.
fn close(mut file: &File, position: u64, ending: &[u8]) -> io::Result<()> {
    file.set_len(position)?;
    file.seek(SeekFrom::Start(position))?;
    file.write_all(ending)?;
    file.sync_data()?;
    file.seek(SeekFrom::Start(SIZE_AT))?;
    file.write_all(&(position - DATA_AT + 16).to_be_bytes())?;
    file.sync_all()
}

/// Makes a recording that was cut off whole again, as it was at its last checkpoint.
pub(super) fn restore(partial: &Path) -> io::Result<()> {
    let end = checkpoint_path(partial);
    let mut saved = File::open(&end)?;
    let (mut position, mut ending) = ([0; 8], vec![]);
    saved.read_exact(&mut position)?;
    saved.read_to_end(&mut ending)?;
    drop(saved);
    let position = u64::from_be_bytes(position);
    let file = File::options().read(true).write(true).open(partial)?;
    if position < DATA_AT || file.metadata()?.len() < position {
        return Err(io::Error::other("the recording is shorter than expected"));
    }
    if close(&file, position, &ending).is_err() {
        // On a full disk, this makes the room that the ending needs.
        fs::remove_file(&end)?;
        close(&file, position, &ending)?;
    }
    let _ = fs::remove_file(&end);
    Ok(())
}
