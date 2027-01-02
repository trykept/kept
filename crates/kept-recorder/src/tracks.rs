//! Turns live sound into encoded tracks, plus the mix.

use kept_core::mixer::{default_in_mix, Mixer};
use kept_core::timeline::{Block, SourceTimeline};
use kept_core::voice::{to_mono, CleanVoice};
use kept_core::*;
use kept_platform::{AudioEncoder, PlatformError};
use std::collections::HashMap;

pub type NewEncoder = Box<dyn Fn() -> Result<Box<dyn AudioEncoder>, PlatformError> + Send>;

pub const MIX: SourceId = SourceId(0);
const OTHERS: SourceId = SourceId(u32::MAX);

/// Sound can arrive this late and still be used.
const LATEST: Micros = 400_000;
/// Silent blocks that are still encoded, because sound overlaps between packets.
const SILENT_TAIL: u32 = 4;
/// Blocks of silence (about 10 seconds) before an encoder is closed. Windows needs
/// 9 MB for each open one.
const CLOSE_AFTER: i64 = 470;

/// One encoder. Long silence costs nothing: its blocks are left out of the clip's data.
struct Track {
    encoder: Option<Box<dyn AudioEncoder>>,
    next: i64,
    last_sound: i64,
    quiet: u32,
    failed: bool,
}

type Packets = Vec<(SourceId, AudioPacket)>;

impl Track {
    fn new() -> Self {
        Self { encoder: None, next: i64::MIN, last_sound: 0, quiet: SILENT_TAIL, failed: false }
    }

    fn push(&mut self, id: SourceId, b: &Block, new: &NewEncoder, out: &mut Packets) {
        if b.index < self.next {
            return;
        }
        self.fill_to(id, b.index, new, out);
        self.next = b.index + 1;
        if !b.silent {
            self.quiet = 0;
            self.last_sound = b.index;
        } else if self.quiet >= SILENT_TAIL {
            return;
        } else {
            self.quiet += 1;
        }
        self.encode(id, b, new, out);
    }

    fn close_if_silent(&mut self, now: i64) {
        if self.quiet >= SILENT_TAIL && now - self.last_sound > CLOSE_AFTER {
            self.encoder = None;
        }
    }

    /// Ends a sound whose source stopped sending before `end`.
    fn fill_to(&mut self, id: SourceId, end: i64, new: &NewEncoder, out: &mut Packets) {
        while self.quiet < SILENT_TAIL && self.next < end {
            let samples = vec![0.0; BLOCK_FRAMES * CHANNELS].into();
            self.encode(id, &Block { index: self.next, samples, silent: true }, new, out);
            self.next += 1;
            self.quiet += 1;
        }
    }

    fn encode(&mut self, id: SourceId, b: &Block, new: &NewEncoder, out: &mut Packets) {
        if self.failed {
            return;
        }
        let encoder = match self.encoder.take() {
            Some(e) => Ok(e),
            None => new(),
        };
        match encoder.and_then(|e| self.encoder.insert(e).encode(b)) {
            Ok(packets) => out.extend(packets.into_iter().map(|p| (id, p))),
            Err(e) => {
                tracing::warn!("a sound track stopped: {e}");
                self.failed = true;
            }
        }
    }
}

struct Source {
    timeline: SourceTimeline,
    /// None for apps that share the "Other apps" track.
    track: Option<Track>,
    microphone: bool,
}

/// A microphone whose noise is taken out while recording.
struct Voice {
    cleaner: Box<dyn CleanVoice>,
    /// Frames still to leave out, since they were already heard before the cleaning began.
    skip: usize,
    heard: Option<(SourceId, Micros)>,
}

impl Voice {
    /// Gives the clean sound, and when its first frame was heard.
    fn clean(&mut self, id: SourceId, pts: Micros, samples: &[f32]) -> (Micros, Vec<f32>) {
        let (mut mono, mut out) = (vec![], vec![]);
        to_mono(samples, &mut mono);
        let micros = |frames: usize| frames as i64 * 1_000_000 / i64::from(SAMPLE_RATE);
        let end = pts + micros(mono.len());
        self.heard = Some((id, end));
        self.cleaner.push(&mono, &mut out);
        let gone = self.skip.min(out.len());
        out.drain(..gone);
        self.skip -= gone;
        let start = end - micros(self.cleaner.waiting() + self.cleaner.delay() + out.len());
        (start, out.iter().flat_map(|v| [*v; CHANNELS]).collect())
    }
}

pub struct Tracks {
    new_encoder: NewEncoder,
    format: AudioFormat,
    sources: HashMap<SourceId, Source>,
    infos: Vec<SourceInfo>,
    mixer: Mixer,
    mix: Track,
    others_mixer: Mixer,
    others: Option<Track>,
    blocks: Vec<Block>,
    voice: Option<Voice>,
}

impl Tracks {
    pub fn new(new_encoder: NewEncoder) -> Result<Self, PlatformError> {
        let format = new_encoder()?.format().clone();
        let info = SourceInfo { id: MIX, kind: SourceKind::Mix, name: "Mix".into(), exe: None };
        Ok(Self {
            new_encoder,
            format,
            sources: HashMap::new(),
            infos: vec![info],
            mixer: Mixer::new(),
            mix: Track::new(),
            others_mixer: Mixer::new(),
            others: None,
            blocks: vec![],
            voice: None,
        })
    }

    pub fn format(&self) -> AudioFormat {
        self.format.clone()
    }

    /// Every track so far.
    pub fn infos(&self) -> &[SourceInfo] {
        &self.infos
    }

    /// Returns the track to add to the clip, if this source starts a new one.
    pub fn add(&mut self, s: SourceInfo) -> Option<SourceInfo> {
        let id = s.id;
        let shared = s.kind == SourceKind::OtherApps;
        let microphone = s.kind == SourceKind::Microphone;
        self.mixer.set_source(id, default_in_mix(s.kind), 1.0);
        let (track, info) = if shared {
            self.others_mixer.set_source(id, true, 1.0);
            let first = self.others.is_none();
            if first {
                self.others = Some(Track::new());
            }
            let info = SourceInfo { id: OTHERS, kind: s.kind, name: "Other apps".into(), exe: None };
            (None, first.then_some(info))
        } else {
            (Some(Track::new()), Some(s))
        };
        self.sources.insert(id, Source { timeline: SourceTimeline::new(), track, microphone });
        self.infos.extend(info.clone());
        info
    }

    pub fn push(&mut self, id: SourceId, pts: Micros, samples: &[f32], out: &mut Packets) {
        let Some(s) = self.sources.get_mut(&id) else { return };
        match &mut self.voice {
            Some(v) if s.microphone => {
                let (pts, clean) = v.clean(id, pts, samples);
                s.timeline.push(pts, &clean, &mut self.blocks);
            }
            _ => s.timeline.push(pts, samples, &mut self.blocks),
        }
        self.take_blocks(id, out);
    }

    /// Takes noise out of the microphone from now on.
    pub fn start_cleaning(&mut self, cleaner: Box<dyn CleanVoice>) {
        self.voice = Some(Voice { skip: cleaner.delay(), cleaner, heard: None });
    }

    /// Leaves the microphone as it is from now on.
    pub fn stop_cleaning(&mut self, out: &mut Packets) {
        let Some(mut v) = self.voice.take() else { return };
        let Some((id, end)) = v.heard else { return };
        // What the cleaner still holds comes out with as much silence.
        let held = v.cleaner.delay() + v.cleaner.waiting();
        let (pts, clean) = v.clean(id, end, &vec![0.0; held * CHANNELS]);
        if let Some(s) = self.sources.get_mut(&id) {
            s.timeline.push(pts, &clean, &mut self.blocks);
            self.take_blocks(id, out);
        }
    }

    fn take_blocks(&mut self, id: SourceId, out: &mut Packets) {
        let Some(s) = self.sources.get_mut(&id) else { return };
        for b in self.blocks.drain(..) {
            self.mixer.push(id, &b);
            match &mut s.track {
                Some(t) => t.push(id, &b, &self.new_encoder, out),
                None => self.others_mixer.push(id, &b),
            }
        }
    }

    /// Frees the encoders. Nothing may be added after this.
    pub fn close(&mut self) {
        self.sources.clear();
        self.mix.encoder = None;
        self.others = None;
    }

    /// Call regularly. Finishes everything heard up to shortly before `now`.
    pub fn advance(&mut self, now: Micros, out: &mut Packets) {
        self.finish_to(now, now - LATEST, out);
    }

    /// Finishes everything heard up to `now`, when no more sound will come.
    pub fn flush(&mut self, now: Micros, out: &mut Packets) {
        self.finish_to(now + LATEST, now + LATEST, out);
    }

    fn finish_to(&mut self, now: Micros, ready: Micros, out: &mut Packets) {
        let ids: Vec<_> = self.sources.keys().copied().collect();
        for id in ids {
            if let Some(s) = self.sources.get_mut(&id) {
                s.timeline.advance_to(now, &mut self.blocks);
            }
            self.take_blocks(id, out);
        }
        // The block containing `ready` is not complete yet.
        let end = micros_to_block(ready);
        for (id, s) in &mut self.sources {
            if let Some(t) = &mut s.track {
                t.fill_to(*id, end, &self.new_encoder, out);
                t.close_if_silent(end);
            }
        }
        if end <= 0 {
            return;
        }
        for b in self.mixer.take_ready(end - 1) {
            self.mix.push(MIX, &b, &self.new_encoder, out);
        }
        self.mix.close_if_silent(end);
        if let Some(t) = &mut self.others {
            for b in self.others_mixer.take_ready(end - 1) {
                t.push(OTHERS, &b, &self.new_encoder, out);
            }
            t.close_if_silent(end);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    struct Plain {
        format: AudioFormat,
        _open: Arc<()>,
    }
    impl AudioEncoder for Plain {
        fn format(&self) -> &AudioFormat {
            &self.format
        }
        /// The "packet" is the block's first sample.
        fn encode(&mut self, b: &Block) -> Result<Vec<AudioPacket>, PlatformError> {
            Ok(vec![AudioPacket { block: b.index, data: b.samples[0].to_le_bytes().to_vec().into() }])
        }
    }

    fn tracks() -> Tracks {
        counted().0
    }

    /// The second value is shared by every open encoder.
    fn counted() -> (Tracks, Arc<()>) {
        let open = Arc::new(());
        let each = open.clone();
        let format = AudioFormat { asc: vec![], priming_frames: 0, silence: vec![].into() };
        let new = move || {
            Ok(Box::new(Plain { format: format.clone(), _open: each.clone() }) as Box<dyn AudioEncoder>)
        };
        (Tracks::new(Box::new(new)).unwrap(), open)
    }

    fn source(id: u32, kind: SourceKind) -> SourceInfo {
        SourceInfo { id: SourceId(id), kind, name: format!("app {id}"), exe: None }
    }

    fn level(p: &AudioPacket) -> f32 {
        f32::from_le_bytes(p.data.load().unwrap()[..].try_into().unwrap())
    }

    #[test]
    fn long_silence_is_not_encoded() {
        let mut t = tracks();
        t.add(source(1, SourceKind::App));
        let mut out = vec![];
        t.push(SourceId(1), 0, &vec![0.5; 9_600], &mut out);
        t.push(SourceId(1), 100_000, &vec![0.0; 960_000], &mut out);
        t.advance(10_000_000, &mut out);
        assert_eq!(out.iter().filter(|(id, _)| *id == SourceId(1)).count(), 5 + 4);
        assert_eq!(out.iter().filter(|(id, _)| *id == MIX).count(), 0);
    }

    #[test]
    fn a_source_that_stops_sending_is_finished() {
        let mut t = tracks();
        t.add(source(1, SourceKind::Game));
        let mut out = vec![];
        t.push(SourceId(1), 0, &vec![0.5; BLOCK_FRAMES * CHANNELS * 3], &mut out);
        t.advance(2_000_000, &mut out);
        for id in [SourceId(1), MIX] {
            let blocks: Vec<_> = out.iter().filter(|(i, _)| *i == id).map(|(_, p)| p.block).collect();
            assert_eq!(blocks, [0, 1, 2, 3, 4, 5, 6], "{id:?}");
        }
    }

    #[test]
    fn silent_tracks_close_their_encoder() {
        let (mut t, open) = counted();
        // One for this test and one inside the function that makes encoders.
        let encoders = || Arc::strong_count(&open) - 2;
        t.add(source(1, SourceKind::Game));
        t.add(source(2, SourceKind::App));
        let mut out = vec![];
        let second = |v: f32| vec![v; 96_000];
        t.push(SourceId(1), 0, &second(0.5), &mut out);
        t.advance(1_000_000, &mut out);
        assert_eq!(encoders(), 2, "the mix and the game");
        for n in 1..20 {
            t.push(SourceId(1), n * 1_000_000, &second(0.0), &mut out);
            t.advance((n + 1) * 1_000_000, &mut out);
        }
        assert_eq!(encoders(), 0);
        out.clear();
        t.push(SourceId(1), 20_000_000, &second(0.5), &mut out);
        assert_eq!(encoders(), 1);
        assert_eq!(out[0].1.block, micros_to_block(20_000_000));
    }

    #[test]
    fn extra_apps_share_one_track() {
        let mut t = tracks();
        let first = t.add(source(1, SourceKind::OtherApps));
        assert_eq!(first.unwrap().name, "Other apps");
        assert!(t.add(source(2, SourceKind::OtherApps)).is_none());
        assert_eq!(t.infos().len(), 2);
        let mut out = vec![];
        for id in [1, 2] {
            t.push(SourceId(id), 0, &vec![0.25; 96_000], &mut out);
        }
        t.advance(1_000_000, &mut out);
        assert!(out.iter().all(|(id, _)| *id == OTHERS));
        assert!((level(&out[3].1) - 0.5).abs() < 1e-6);
    }
}
