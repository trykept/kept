//! The replay buffer: the last moments of encoded video and audio.

use crate::highlights::Highlight;
use crate::spill::SpillFile;
use crate::types::*;
use std::collections::{HashMap, VecDeque};
use std::io;
use std::path::PathBuf;
use std::sync::Arc;

pub struct BufferConfig {
    pub length: Micros,
    pub memory_limit: usize,
    /// A folder used for nothing else.
    pub spill_dir: PathBuf,
}

#[derive(Debug, Clone)]
pub struct TrackData {
    pub source: SourceInfo,
    pub packets: Vec<AudioPacket>,
}

/// Everything needed to write one clip. Cheap to make: it shares the buffer's data.
#[derive(Debug, Clone)]
pub struct ClipData {
    pub video_format: VideoFormat,
    pub audio_format: AudioFormat,
    pub video: Vec<VideoPacket>,
    pub tracks: Vec<TrackData>,
    pub start: Micros,
    pub end: Micros,
    /// Set when Kept saved the clip by itself.
    pub highlight: Option<Highlight>,
}

impl ClipData {
    /// Keeps the part between two moments, counted from the clip's start. The start moves back
    /// to a keyframe, since nothing is encoded again. Returns the part really kept.
    pub fn trim(&mut self, from: Micros, to: Micros) -> (Micros, Micros) {
        let old = self.start;
        let wanted = old + from;
        let keys = || self.video.iter().enumerate().filter(|(_, p)| p.keyframe);
        let Some((first, start)) =
            keys().take_while(|(n, p)| *n == 0 || p.pts <= wanted).last().map(|(n, p)| (n, p.pts))
        else {
            return (0, self.end - old);
        };
        self.video.drain(..first);
        let keep = self.video.iter().take_while(|p| p.pts < old + to).count().max(1);
        self.video.truncate(keep);
        self.start = start;
        self.end = self.video.last().map_or(start, |p| p.pts + p.duration);
        (self.start - old, self.end - old)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SnapshotError {
    #[error("nothing has been recorded yet")]
    Empty,
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// Footage kept beyond the requested length, so a clip can start on a keyframe.
const MARGIN: Micros = 1_000_000;
/// A pause in the video longer than this means the PC slept or capture stopped.
const BREAK: Micros = 3_000_000;

/// One keyframe, the frames that depend on it, and the audio that arrived with them.
struct Group {
    start: Micros,
    video: Vec<VideoPacket>,
    audio: Vec<(SourceId, AudioPacket)>,
    bytes_in_memory: usize,
}

impl Group {
    fn end(&self) -> Micros {
        self.video.last().map_or(self.start, |p| p.pts + p.duration)
    }

    fn spill(&mut self, dir: &std::path::Path) -> io::Result<()> {
        let mut slots: Vec<&mut PacketData> = self.video.iter_mut().map(|p| &mut p.data).collect();
        slots.extend(self.audio.iter_mut().map(|(_, p)| &mut p.data));
        slots.retain(|d| matches!(d, PacketData::Memory(_)));
        let pieces: Vec<_> = slots.iter().map(|d| d.load()).collect::<io::Result<_>>()?;
        let file = Arc::new(SpillFile::create(dir, &pieces)?);
        let mut offset = 0;
        for slot in slots {
            let len = slot.len() as u32;
            *slot = PacketData::File { file: file.clone(), offset, len };
            offset += u64::from(len);
        }
        self.bytes_in_memory = 0;
        Ok(())
    }
}

pub struct ReplayBuffer {
    cfg: BufferConfig,
    video_format: VideoFormat,
    audio_format: AudioFormat,
    sources: HashMap<SourceId, SourceInfo>,
    groups: VecDeque<Group>,
    /// Audio that arrived before the first keyframe.
    early_audio: Vec<(SourceId, AudioPacket)>,
    memory: usize,
}

impl ReplayBuffer {
    pub fn new(cfg: BufferConfig, video_format: VideoFormat, audio_format: AudioFormat) -> io::Result<Self> {
        std::fs::create_dir_all(&cfg.spill_dir)?;
        Ok(Self {
            cfg,
            video_format,
            audio_format,
            sources: HashMap::new(),
            groups: VecDeque::new(),
            early_audio: Vec::new(),
            memory: 0,
        })
    }

    pub fn add_source(&mut self, s: SourceInfo) {
        self.sources.insert(s.id, s);
    }

    pub fn push_video(&mut self, p: VideoPacket) -> io::Result<()> {
        let size = p.data.len();
        let now = p.pts;
        if p.keyframe {
            let audio = std::mem::take(&mut self.early_audio);
            let bytes = audio.iter().map(|(_, a)| a.data.len()).sum();
            self.groups.push_back(Group { start: p.pts, video: vec![], audio, bytes_in_memory: bytes });
            self.drop_old(now);
        }
        let Some(group) = self.groups.back_mut() else { return Ok(()) };
        group.video.push(p);
        group.bytes_in_memory += size;
        self.memory += size;
        self.enforce_limit()
    }

    pub fn push_audio(&mut self, id: SourceId, p: AudioPacket) -> io::Result<()> {
        let size = p.data.len();
        self.memory += size;
        match self.groups.back_mut() {
            Some(g) => {
                g.audio.push((id, p));
                g.bytes_in_memory += size;
            }
            None => self.early_audio.push((id, p)),
        }
        self.enforce_limit()
    }

    fn drop_old(&mut self, now: Micros) {
        while self.groups.len() > 1 && self.groups[1].start <= now - self.cfg.length - MARGIN {
            if let Some(g) = self.groups.pop_front() {
                self.memory -= g.bytes_in_memory;
            }
        }
    }

    /// Moves old footage to disk. When the disk fails, the oldest footage is given up
    /// instead, so recording goes on with a shorter buffer.
    fn enforce_limit(&mut self) -> io::Result<()> {
        let mut result = Ok(());
        while self.memory > self.cfg.memory_limit {
            // The newest group is still being filled, so it stays in memory.
            let finished = self.groups.len().saturating_sub(1);
            let next = self.groups.iter_mut().take(finished).find(|g| g.bytes_in_memory > 0);
            let Some(g) = next else { break };
            let size = g.bytes_in_memory;
            match g.spill(&self.cfg.spill_dir) {
                Ok(()) => self.memory -= size,
                Err(e) => {
                    result = Err(e);
                    if let Some(oldest) = self.groups.pop_front() {
                        self.memory -= oldest.bytes_in_memory;
                    }
                }
            }
        }
        result
    }

    pub fn video_format(&self) -> &VideoFormat {
        &self.video_format
    }

    /// When the newest picture ends.
    pub fn video_end(&self) -> Option<Micros> {
        self.groups.back().map(Group::end)
    }

    pub fn snapshot(&self, end: Micros, length: Micros) -> Result<ClipData, SnapshotError> {
        let wanted = end - length;
        let mut first = self.groups.iter().rposition(|g| g.start <= wanted).unwrap_or(0);
        while self.groups.get(first).is_some_and(|g| g.end() + BREAK < wanted) {
            first += 1;
        }
        let groups = || self.groups.iter().skip(first);
        let video: Vec<_> = groups().flat_map(|g| &g.video).filter(|p| p.pts < end).cloned().collect();
        let start = video.first().ok_or(SnapshotError::Empty)?.pts;

        // Encoder delay means the last sounds sit a few blocks after the end.
        let priming_blocks = i64::from(self.audio_format.priming_frames.div_ceil(BLOCK_FRAMES as u32));
        let blocks = micros_to_block(start)..=micros_to_block(end) + priming_blocks;
        let mut packets: HashMap<SourceId, Vec<AudioPacket>> = HashMap::new();
        for (id, p) in self.groups.iter().skip(first.saturating_sub(1)).flat_map(|g| &g.audio) {
            if blocks.contains(&p.block) {
                packets.entry(*id).or_default().push(p.clone());
            }
        }
        let mut tracks: Vec<_> = self
            .sources
            .values()
            .filter_map(|s| {
                let mut packets = packets.remove(&s.id).unwrap_or_default();
                packets.sort_by_key(|p| p.block);
                let keep = s.kind == SourceKind::Mix || !packets.is_empty();
                keep.then(|| TrackData { source: s.clone(), packets })
            })
            .collect();
        tracks.sort_by(|a, b| {
            let key = |t: &TrackData| (t.source.kind, t.source.name.to_lowercase(), t.source.id);
            key(a).cmp(&key(b))
        });
        Ok(ClipData {
            video_format: self.video_format.clone(),
            audio_format: self.audio_format.clone(),
            video,
            tracks,
            start,
            end,
            highlight: None,
        })
    }

    /// Encoded data held in memory, not counting what is on disk.
    pub fn memory_bytes(&self) -> usize {
        self.memory
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spill::remove_leftovers;
    use tempfile::TempDir;

    const S: Micros = 1_000_000;

    fn formats() -> (VideoFormat, AudioFormat) {
        (
            VideoFormat {
                codec: VideoCodec::H264,
                width: 1920,
                height: 1080,
                fps: 60,
                parameter_sets: vec![],
            },
            AudioFormat { asc: vec![], priming_frames: 1024, silence: vec![0].into() },
        )
    }

    fn buffer(dir: &TempDir, seconds: i64, limit: usize) -> ReplayBuffer {
        let (v, a) = formats();
        let cfg = BufferConfig { length: seconds * S, memory_limit: limit, spill_dir: dir.path().into() };
        ReplayBuffer::new(cfg, v, a).unwrap()
    }

    fn frame(n: i64, size: usize) -> VideoPacket {
        let bytes: Vec<u8> = (0..size).map(|i| (n as usize * 31 + i) as u8).collect();
        VideoPacket { pts: n * S / 60, duration: S / 60, keyframe: n % 60 == 0, data: bytes.into() }
    }

    fn fill(b: &mut ReplayBuffer, seconds: i64, size: usize) {
        for n in 0..seconds * 60 {
            b.push_video(frame(n, size)).unwrap();
        }
    }

    fn source(id: u32, kind: SourceKind, name: &str) -> SourceInfo {
        SourceInfo { id: SourceId(id), kind, name: name.into(), exe: None }
    }

    fn seg_files(dir: &TempDir) -> usize {
        std::fs::read_dir(dir.path()).unwrap().count()
    }

    #[test]
    fn snapshot_starts_at_keyframe_before_requested_start() {
        let dir = TempDir::new().unwrap();
        let mut b = buffer(&dir, 30, 100 << 20);
        fill(&mut b, 60, 10);
        let c = b.snapshot(60 * S, 30 * S).unwrap();
        assert!(c.video[0].keyframe);
        assert!((29 * S..=30 * S).contains(&c.video[0].pts), "{}", c.video[0].pts);
        assert_eq!(c.start, c.video[0].pts);
    }

    #[test]
    fn snapshot_ends_at_the_requested_moment() {
        let dir = TempDir::new().unwrap();
        let mut b = buffer(&dir, 30, 100 << 20);
        fill(&mut b, 20, 10);
        let c = b.snapshot(15 * S, 5 * S).unwrap();
        assert!(c.video.last().unwrap().pts < 15 * S);
        assert_eq!(c.end, 15 * S);
    }

    #[test]
    fn snapshot_early_in_session_returns_what_exists() {
        let dir = TempDir::new().unwrap();
        let mut b = buffer(&dir, 30, 100 << 20);
        fill(&mut b, 5, 10);
        let c = b.snapshot(5 * S, 30 * S).unwrap();
        assert_eq!(c.start, 0);
        assert_eq!(c.video.len(), 300);
    }

    #[test]
    fn snapshot_with_no_video_is_empty_error() {
        let dir = TempDir::new().unwrap();
        let b = buffer(&dir, 30, 100 << 20);
        assert!(matches!(b.snapshot(S, S), Err(SnapshotError::Empty)));
    }

    #[test]
    fn video_before_the_first_keyframe_is_ignored() {
        let dir = TempDir::new().unwrap();
        let mut b = buffer(&dir, 30, 100 << 20);
        for n in 30..90 {
            b.push_video(frame(n, 10)).unwrap();
        }
        assert_eq!(b.snapshot(2 * S, 30 * S).unwrap().start, S);
    }

    #[test]
    fn old_data_is_dropped() {
        let dir = TempDir::new().unwrap();
        let mut b = buffer(&dir, 30, 100 << 20);
        fill(&mut b, 600, 10);
        let c = b.snapshot(600 * S, 600 * S).unwrap();
        assert!(c.start >= 568 * S, "{}", c.start);
    }

    #[test]
    fn footage_from_before_a_sleep_is_not_joined_on() {
        let dir = TempDir::new().unwrap();
        let mut b = buffer(&dir, 30, 100 << 20);
        fill(&mut b, 40, 10);
        let night = 8 * 3600;
        for n in night * 60..(night + 5) * 60 {
            b.push_video(frame(n, 10)).unwrap();
        }
        let c = b.snapshot((night + 5) * S, 30 * S).unwrap();
        assert_eq!(c.start, night * S);
    }

    #[test]
    fn tracks_without_sound_in_range_are_left_out() {
        let dir = TempDir::new().unwrap();
        let mut b = buffer(&dir, 30, 100 << 20);
        b.add_source(source(1, SourceKind::App, "Spotify"));
        b.add_source(source(2, SourceKind::App, "Chrome"));
        b.add_source(source(3, SourceKind::Game, "Game"));
        b.add_source(source(0, SourceKind::Mix, "Mix"));
        let packet = |t: Micros| AudioPacket { block: micros_to_block(t), data: vec![1].into() };
        for n in 0..20 * 60 {
            b.push_video(frame(n, 10)).unwrap();
            if n == 60 {
                b.push_audio(SourceId(2), packet(S)).unwrap();
            }
            if n == 900 {
                b.push_audio(SourceId(1), packet(15 * S)).unwrap();
                b.push_audio(SourceId(3), packet(15 * S)).unwrap();
            }
        }
        let c = b.snapshot(20 * S, 10 * S).unwrap();
        let names: Vec<_> = c.tracks.iter().map(|t| t.source.name.as_str()).collect();
        assert_eq!(names, ["Mix", "Game", "Spotify"]);
    }

    #[test]
    fn spills_above_memory_limit() {
        let dir = TempDir::new().unwrap();
        let mut b = buffer(&dir, 30, 1 << 20);
        fill(&mut b, 20, 17_500); // about 20 MB
        assert!(b.memory_bytes() <= 2 << 20, "{}", b.memory_bytes());
        assert!(seg_files(&dir) > 0);
        let c = b.snapshot(20 * S, 20 * S).unwrap();
        assert_eq!(c.video.len(), 1200);
        for (n, p) in c.video.iter().enumerate() {
            let want = frame(n as i64, 17_500).data.load().unwrap();
            assert_eq!(p.data.load().unwrap(), want, "frame {n}");
        }
    }

    #[test]
    fn memory_stays_limited_when_the_disk_fails() {
        let dir = TempDir::new().unwrap();
        let mut b = buffer(&dir, 30, 1 << 20);
        std::fs::remove_dir(dir.path()).unwrap();
        let errors = (0..20 * 60).filter(|n| b.push_video(frame(*n, 17_500)).is_err()).count();
        assert!(errors > 0, "the caller should hear about it");
        assert!(b.memory_bytes() <= 2 << 20, "{}", b.memory_bytes());
        assert!(!b.snapshot(20 * S, 20 * S).unwrap().video.is_empty());
    }

    #[test]
    fn spill_files_are_removed_on_drop() {
        let dir = TempDir::new().unwrap();
        let mut b = buffer(&dir, 30, 1 << 20);
        fill(&mut b, 5, 17_500);
        let clip = b.snapshot(5 * S, 5 * S).unwrap();
        drop(b);
        assert!(clip.video[0].data.load().is_ok(), "a clip being saved keeps its data");
        drop(clip);
        assert_eq!(seg_files(&dir), 0);
    }

    #[test]
    fn leftovers_from_a_crash_are_removed() {
        let dir = TempDir::new().unwrap();
        for name in ["kept-11-0.seg", "kept-22-0.seg", "notes.txt"] {
            std::fs::write(dir.path().join(name), "x").unwrap();
        }
        remove_leftovers(dir.path(), |pid| pid == 22).unwrap();
        assert!(!dir.path().join("kept-11-0.seg").exists());
        assert!(dir.path().join("kept-22-0.seg").exists());
        assert!(dir.path().join("notes.txt").exists());
    }
}
