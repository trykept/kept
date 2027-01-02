//! One recording session: a game's picture and sound, the buffer, and saving.
//!
//! One thread owns the buffer. It wakes 20 times a second, empties both queues and
//! hands finished clips to the save thread.

use crate::save::{Job, Saver};
use crate::tracks::{NewEncoder, Tracks};
use kept_core::buffer::{BufferConfig, ClipData, ReplayBuffer};
use kept_core::games::GameId;
use kept_core::highlights::{Highlight, Moment};
use kept_core::mp4::LongFile;
use kept_core::naming;
use kept_core::settings::{AudioSettings, Settings, VideoSettings};
use kept_core::tr;
use kept_core::voice::CleanVoice;
use kept_core::{AudioPacket, Micros, SourceId, VideoFormat};
use kept_platform::*;
use std::path::PathBuf;
use std::sync::mpsc::{channel, sync_channel, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const S: Micros = 1_000_000;
const WAKE_EVERY: Duration = Duration::from_millis(50);
const QUEUE: usize = 1_024;
const MEMORY_LIMIT: usize = 100 << 20;
/// Time for the last sounds and pictures of a clip to come out of the encoders.
const SETTLE: Micros = S / 2;
/// A clip is saved after this long even if its last pictures never came.
const GIVE_UP: Micros = 3 * S;
/// Footage kept beyond the longest clip, to cover `GIVE_UP`.
const SPARE: Micros = 5 * S;
const RETRY: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionStatus {
    Starting,
    Recording,
    /// The game closed its window but is still running.
    WaitingForWindow,
    Problem(String),
    Ended,
}

pub struct SaveRequest {
    pub pressed_at: Micros,
    /// Time to keep from before the key was pressed.
    pub seconds: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveResult {
    Saved(PathBuf),
    Failed(String),
}

type StartVideo = Box<
    dyn FnMut(&VideoSettings, SyncSender<VideoEvent>) -> Result<Box<dyn VideoRecorder>, PlatformError> + Send,
>;
type StartAudio = Box<
    dyn FnMut(&AudioSettings, SyncSender<AudioEvent>) -> Result<Box<dyn AudioRecorder>, PlatformError> + Send,
>;

/// Makes what takes noise out of the microphone. Called on a thread of its own, since it is slow.
pub type NewCleaner = Arc<dyn Fn() -> Result<Box<dyn CleanVoice>, String> + Send + Sync>;

/// What a session needs from the system. Tests pass in their own.
pub struct Backends {
    pub start_video: StartVideo,
    pub start_audio: StartAudio,
    pub new_encoder: NewEncoder,
    /// Used during long recordings, which are too long to clean afterwards.
    pub new_cleaner: Option<NewCleaner>,
    pub now: Box<dyn Fn() -> Micros + Send>,
    /// Asked when the window closes: games may replace their window.
    pub game_is_running: Box<dyn Fn() -> bool + Send>,
    /// For file names, such as `2027-01-01 21-30-05`.
    pub local_time: Box<dyn Fn() -> String + Send>,
    /// Seconds to hold even when no key needs them.
    pub footage: u32,
}

enum Command {
    Save(SaveRequest, Sender<SaveResult>),
    Keep(Moment, Sender<SaveResult>),
    NewWindow,
    StartLong(Sender<SaveResult>),
    StopLong,
    Finish,
    Stop,
}

struct Shared {
    status: SessionStatus,
    long: bool,
    notices: Vec<String>,
}

pub struct Session {
    commands: Sender<Command>,
    shared: Arc<Mutex<Shared>>,
    thread: Option<JoinHandle<()>>,
}

fn lock(s: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    s.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Session {
    /// `settings` are the ones for this game. `buffer_dir` is used for nothing else.
    pub fn start(
        game: GameId,
        settings: Settings,
        buffer_dir: PathBuf,
        mut backends: Backends,
    ) -> Result<Self, PlatformError> {
        let os = |e: std::io::Error| PlatformError::Os(e.to_string());
        let (commands, rx) = channel();
        let shared = Shared { status: SessionStatus::Starting, long: false, notices: vec![] };
        let shared = Arc::new(Mutex::new(shared));
        let new_encoder = std::mem::replace(
            &mut backends.new_encoder,
            Box::new(|| Err(PlatformError::Os("already started".into()))),
        );
        let tracks = Tracks::new(new_encoder)?;
        let saver = Saver::start(settings.clip_dir.clone()).map_err(os)?;
        let (video_tx, video_rx) = sync_channel(QUEUE);
        let video = (backends.start_video)(&settings.video, video_tx)?;
        let (audio_tx, audio_rx) = sync_channel(QUEUE);
        let audio = (backends.start_audio)(&settings.audio, audio_tx)?;
        let before = i64::from(settings.buffer_seconds());
        let after = i64::from(settings.after_hotkey_seconds);
        let worker = Worker {
            game,
            length: (before + after).max(i64::from(backends.footage)) * S + SPARE,
            after: after * S,
            settings,
            buffer_dir,
            backends,
            shared: shared.clone(),
            video: Some(video),
            video_rx,
            retry_at: None,
            audio,
            audio_rx,
            tracks,
            buffers: vec![],
            pending: vec![],
            long: None,
            saver,
            disk_problem: false,
        };
        let thread =
            std::thread::Builder::new().name("session".into()).spawn(move || worker.run(&rx)).map_err(os)?;
        Ok(Self { commands, shared, thread: Some(thread) })
    }

    pub fn save(&self, r: SaveRequest) -> Receiver<SaveResult> {
        let (tx, rx) = channel();
        if self.commands.send(Command::Save(r, tx.clone())).is_err() {
            let _ = tx.send(SaveResult::Failed(tr!("The recording has already ended.")));
        }
        rx
    }

    /// Saves a part of the recording that Kept chose by itself.
    pub fn keep(&self, m: Moment) -> Receiver<SaveResult> {
        let (tx, rx) = channel();
        let _ = self.commands.send(Command::Keep(m, tx));
        rx
    }

    pub fn status(&self) -> SessionStatus {
        lock(&self.shared).status.clone()
    }

    /// Messages for the user since the last call, such as a blocked microphone.
    pub fn take_notices(&self) -> Vec<String> {
        std::mem::take(&mut lock(&self.shared).notices)
    }

    /// Records everything from now on into one file. Each finished file is told to `done`:
    /// more than one when the picture had to start again.
    pub fn start_long(&self, done: Sender<SaveResult>) {
        let _ = self.commands.send(Command::StartLong(done));
    }

    pub fn stop_long(&self) {
        let _ = self.commands.send(Command::StopLong);
    }

    pub fn is_long(&self) -> bool {
        lock(&self.shared).long
    }

    /// Starts the picture again, keeping the footage. `start_video` picks the new window.
    pub fn use_new_window(&self) {
        let _ = self.commands.send(Command::NewWindow);
    }

    /// Stops recording. The footage can still be saved for about as long as it is.
    pub fn finish(&self) {
        let _ = self.commands.send(Command::Finish);
    }

    /// True when nothing can be saved any more.
    pub fn is_over(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Finishes clips that were asked for, then forgets the footage.
    pub fn stop(self) {}
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Pending {
    pressed_at: Micros,
    start: Micros,
    end: Micros,
    local_time: String,
    reply: Sender<SaveResult>,
    highlight: Option<Highlight>,
}

/// A long recording that is going on.
struct Long {
    /// None until there is a picture.
    file: Option<LongFile>,
    done: Sender<SaveResult>,
    /// Ends when everything up to this moment has come out of the encoders.
    ends: Option<Micros>,
    /// The microphone's cleaner, while it is being made.
    cleaner: Option<Receiver<Box<dyn CleanVoice>>>,
}

struct Worker {
    game: GameId,
    settings: Settings,
    length: Micros,
    after: Micros,
    buffer_dir: PathBuf,
    backends: Backends,
    shared: Arc<Mutex<Shared>>,
    /// None while waiting to start again.
    video: Option<Box<dyn VideoRecorder>>,
    video_rx: Receiver<VideoEvent>,
    retry_at: Option<Instant>,
    audio: Box<dyn AudioRecorder>,
    audio_rx: Receiver<AudioEvent>,
    tracks: Tracks,
    /// The newest is last. Older ones are from before a restart.
    buffers: Vec<ReplayBuffer>,
    pending: Vec<Pending>,
    long: Option<Long>,
    saver: Saver,
    disk_problem: bool,
}

impl Worker {
    fn run(mut self, commands: &Receiver<Command>) {
        let mut keep = true;
        loop {
            match commands.recv_timeout(WAKE_EVERY) {
                Ok(Command::Save(r, reply)) => self.add_save(&r, reply),
                Ok(Command::Keep(m, reply)) => self.add_moment(&m, reply),
                Err(RecvTimeoutError::Timeout) => {}
                Ok(Command::StartLong(done)) => self.start_long(done),
                Ok(Command::StopLong) => {
                    let now = (self.backends.now)();
                    if let Some(l) = &mut self.long {
                        l.ends = Some(now + SETTLE);
                    }
                }
                Ok(Command::NewWindow) => {
                    if self.switch_window() {
                        break;
                    }
                }
                Ok(Command::Finish) => break,
                Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => {
                    keep = false;
                    break;
                }
            }
            if self.step() {
                break;
            }
        }
        self.end_recording();
        let until = Instant::now() + Duration::from_micros(self.length as u64);
        while keep {
            match commands.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(Command::Save(r, reply)) => {
                    self.add_save(&r, reply);
                    self.save_all();
                }
                Ok(Command::Keep(m, reply)) => {
                    self.add_moment(&m, reply);
                    self.save_all();
                }
                Ok(Command::StartLong(done)) => {
                    let _ = done.send(SaveResult::Failed(tr!("The recording has already ended.")));
                }
                Ok(Command::NewWindow | Command::StopLong | Command::Finish) => {}
                Ok(Command::Stop) | Err(_) => keep = false,
            }
        }
        // Includes requests sent just before the stop.
        while let Ok(c) = commands.try_recv() {
            match c {
                Command::Save(r, reply) => self.add_save(&r, reply),
                Command::Keep(m, reply) => self.add_moment(&m, reply),
                _ => {}
            }
        }
        self.save_all();
        self.saver.finish();
    }

    fn end_recording(&mut self) {
        // Order matters: stop the sources, take what they already sent, then save.
        if let Some(mut v) = self.video.take() {
            stop_and_drain(|| v.stop(), &self.video_rx).into_iter().for_each(|e| {
                self.on_video(e);
            });
        }
        let (audio, rx) = (&mut self.audio, &self.audio_rx);
        let rest = stop_and_drain(|| audio.stop(), rx);
        let mut packets = vec![];
        rest.into_iter().for_each(|e| self.on_audio(e, &mut packets));
        self.tracks.stop_cleaning(&mut packets);
        self.tracks.flush((self.backends.now)(), &mut packets);
        self.keep_audio(packets);
        self.tracks.close();
        self.save_all();
        self.end_long();
        self.set_status(SessionStatus::Ended);
    }

    fn save_all(&mut self) {
        for p in std::mem::take(&mut self.pending) {
            self.save(p);
        }
    }

    /// Returns true when the session is over.
    fn switch_window(&mut self) -> bool {
        if let Some(mut v) = self.video.take() {
            stop_and_drain(|| v.stop(), &self.video_rx).into_iter().for_each(|e| {
                self.on_video(e);
            });
        }
        self.set_status(SessionStatus::Starting);
        self.restart_video()
    }

    /// Returns true when the session is over.
    fn step(&mut self) -> bool {
        // Read before emptying the queues, so everything up to this moment is in them.
        let now = (self.backends.now)();
        // Each queue is emptied at most once, so a fast source cannot hold us here.
        for _ in 0..QUEUE {
            let Ok(e) = self.video_rx.try_recv() else { break };
            if self.on_video(e) {
                return true;
            }
        }
        let mut packets = vec![];
        if let Some(c) = self.long.as_ref().and_then(|l| l.cleaner.as_ref()?.try_recv().ok()) {
            self.tracks.start_cleaning(c);
        }
        if self.long.is_none() {
            self.tracks.stop_cleaning(&mut packets);
        }
        for _ in 0..QUEUE {
            let Ok(e) = self.audio_rx.try_recv() else { break };
            self.on_audio(e, &mut packets);
        }
        self.tracks.advance(now, &mut packets);
        self.keep_audio(packets);
        self.write_long(now);

        if self.retry_at.is_some_and(|t| Instant::now() >= t) && self.restart_video() {
            return true;
        }
        let last = self.buffers.len().saturating_sub(1);
        let mut n = 0;
        self.buffers.retain(|b| {
            n += 1;
            n > last || b.video_end().is_some_and(|end| end > now - self.length)
        });

        let newest = self.buffers.last().and_then(ReplayBuffer::video_end);
        let (ready, waiting) = std::mem::take(&mut self.pending).into_iter().partition(|p: &Pending| {
            let complete = newest.is_some_and(|end| end + S / 10 >= p.end);
            now >= p.end + if complete { SETTLE } else { GIVE_UP }
        });
        self.pending = waiting;
        let ready: Vec<_> = ready;
        ready.into_iter().for_each(|p| self.save(p));
        false
    }

    /// Returns true when the session is over.
    fn on_video(&mut self, e: VideoEvent) -> bool {
        match e {
            VideoEvent::Format(f) => self.add_buffer(f),
            VideoEvent::Packet(p) => {
                if let Some(f) = self.long.as_mut().and_then(|l| l.file.as_mut()) {
                    f.video(p.clone());
                }
                if let [.., old, new] = &self.buffers[..] {
                    let lost = p.pts - old.video_end().unwrap_or(p.pts);
                    if new.video_end().is_none() && lost > 3 * S {
                        self.notice(tr!("Recording was interrupted for {} seconds.", lost / S));
                    }
                }
                if let Some(b) = self.buffers.last_mut() {
                    let result = b.push_video(p);
                    self.check_disk(result);
                }
            }
            // We asked for it, and already know why.
            VideoEvent::Stopped(StopReason::Requested) => {}
            VideoEvent::Stopped(StopReason::TargetClosed) => {
                self.video = None;
                return self.window_closed();
            }
            VideoEvent::Stopped(reason) => {
                tracing::warn!("video stopped: {reason:?}");
                self.video = None;
                self.retry_at = Some(Instant::now());
                // A graphics driver reset is normal. Anything else may keep failing.
                if let StopReason::Failed(why) = reason {
                    self.retry_at = Some(Instant::now() + RETRY);
                    self.set_status(SessionStatus::Problem(why));
                } else {
                    self.set_status(SessionStatus::Starting);
                }
            }
        }
        false
    }

    /// Returns true when the session is over.
    fn window_closed(&mut self) -> bool {
        if !(self.backends.game_is_running)() {
            return true;
        }
        self.set_status(SessionStatus::WaitingForWindow);
        false
    }

    /// Returns true when the session is over.
    fn restart_video(&mut self) -> bool {
        self.retry_at = None;
        let (tx, rx) = sync_channel(QUEUE);
        match (self.backends.start_video)(&self.settings.video, tx) {
            Ok(v) => {
                self.video = Some(v);
                self.video_rx = rx;
            }
            Err(PlatformError::TargetClosed) => return self.window_closed(),
            Err(e) => {
                self.retry_at = Some(Instant::now() + RETRY);
                self.set_status(SessionStatus::Problem(e.to_string()));
            }
        }
        false
    }

    fn add_buffer(&mut self, f: VideoFormat) {
        let cfg = BufferConfig {
            length: self.length,
            memory_limit: MEMORY_LIMIT,
            spill_dir: self.buffer_dir.clone(),
        };
        match ReplayBuffer::new(cfg, f, self.tracks.format()) {
            Ok(mut b) => {
                self.tracks.infos().iter().for_each(|s| b.add_source(s.clone()));
                self.buffers.push(b);
                self.set_status(SessionStatus::Recording);
                if self.long.is_some() {
                    // The new pictures may have another size, which one file cannot hold.
                    self.finish_part();
                    self.start_part();
                }
            }
            Err(e) => {
                self.video = None;
                self.retry_at = Some(Instant::now() + RETRY);
                self.set_status(SessionStatus::Problem(tr!("The buffer folder cannot be used: {}", e)));
            }
        }
    }

    fn on_audio(&mut self, e: AudioEvent, out: &mut Vec<(SourceId, AudioPacket)>) {
        match e {
            AudioEvent::SourceAdded(s) => {
                if let Some(info) = self.tracks.add(s) {
                    self.buffers.iter_mut().for_each(|b| b.add_source(info.clone()));
                    if let Some(f) = self.long.as_mut().and_then(|l| l.file.as_mut()) {
                        f.add_source(&info);
                    }
                }
            }
            AudioEvent::Samples { id, pts, data } => self.tracks.push(id, pts, &data, out),
            // Its last sound is finished like any other pause.
            AudioEvent::SourceEnded(_) => {}
            AudioEvent::Problem { source, message } => self.notice(format!("{source}: {message}")),
        }
    }

    fn keep_audio(&mut self, packets: Vec<(SourceId, AudioPacket)>) {
        let mut result = Ok(());
        for (id, p) in packets {
            if let Some(f) = self.long.as_mut().and_then(|l| l.file.as_mut()) {
                f.audio(id, p.clone());
            }
            if let Some((newest, older)) = self.buffers.split_last_mut() {
                // Sound comes out later than pictures, so some still belongs to the old buffer.
                for b in older {
                    if b.video_end().is_some_and(|end| kept_core::block_to_micros(p.block) <= end) {
                        result = b.push_audio(id, p.clone()).and(result);
                    }
                }
                result = newest.push_audio(id, p).and(result);
            }
        }
        if result.is_err() {
            self.check_disk(result);
        }
    }

    fn check_disk(&mut self, result: std::io::Result<()>) {
        if let Err(e) = result {
            if !std::mem::replace(&mut self.disk_problem, true) {
                self.notice(tr!("The disk cannot hold the whole buffer, so clips may be shorter: {}", e));
            }
        }
    }

    fn add_save(&mut self, r: &SaveRequest, reply: Sender<SaveResult>) {
        self.pending.push(Pending {
            pressed_at: r.pressed_at,
            start: r.pressed_at - i64::from(r.seconds) * S,
            end: r.pressed_at + self.after,
            local_time: (self.backends.local_time)(),
            reply,
            highlight: None,
        });
    }

    fn add_moment(&mut self, m: &Moment, reply: Sender<SaveResult>) {
        self.pending.push(Pending {
            pressed_at: m.end,
            start: m.start,
            end: m.end,
            local_time: (self.backends.local_time)(),
            reply,
            highlight: Some(m.highlight),
        });
    }

    fn save(&self, mut p: Pending) {
        // When the picture ended before the key was pressed, its last moments are wanted.
        let newest = self.buffers.iter().filter_map(ReplayBuffer::video_end).max();
        // A moment that Kept chose stays where it is, even if the game closed during it.
        let late = match p.highlight {
            Some(_) => 0,
            None => newest.map_or(0, |end| (p.pressed_at - end).max(0)),
        };
        p.start -= late;
        p.end -= late;
        let clips = self.buffers.iter().filter_map(|b| {
            let end = p.end.min(b.video_end()?);
            (end > p.start).then(|| b.snapshot(end, end - p.start).ok())?
        });
        let length = |c: &ClipData| c.end - c.start;
        let mut clips: Vec<_> = clips.collect();
        clips.sort_by_key(length);
        let Some(mut clip) = clips.pop() else {
            let _ = p.reply.send(SaveResult::Failed(tr!("There is no clip: nothing has been recorded yet.")));
            return;
        };
        for c in &clips {
            tracing::warn!("left {} ms out of a clip: recording restarted during it", length(c) / 1_000);
        }
        clip.highlight = p.highlight;
        let (game, local_time) = (self.game.name.clone(), p.local_time);
        self.saver.save(Job { clip, game, local_time, reply: p.reply });
    }

    fn start_long(&mut self, done: Sender<SaveResult>) {
        if self.long.is_none() {
            let cleaner = self.backends.new_cleaner.clone().map(make_cleaner);
            self.long = Some(Long { file: None, done, ends: None, cleaner });
            lock(&self.shared).long = true;
            self.start_part();
        }
    }

    /// Opens a file, and starts it with the last second, so nothing waits for a keyframe.
    fn start_part(&mut self) {
        let (Some(l), Some(b)) = (&mut self.long, self.buffers.last()) else { return };
        let dir = &self.settings.clip_dir;
        let taken = |n: &str| dir.join(n).exists() || dir.join(format!("{n}.partial")).exists();
        let name = naming::clip_file_name(&self.game.name, &(self.backends.local_time)(), taken);
        let (video, audio) = (b.video_format().clone(), self.tracks.format());
        match LongFile::create(&dir.join(name), video, audio, self.tracks.infos()) {
            Ok(mut f) => {
                let end = b.video_end().unwrap_or(0) + 1;
                if let Ok(past) = b.snapshot(end, 1) {
                    past.video.into_iter().for_each(|p| f.video(p));
                    for t in past.tracks {
                        t.packets.into_iter().for_each(|p| f.audio(t.source.id, p));
                    }
                }
                l.file = Some(f);
            }
            Err(e) => self.long_failed(&e),
        }
    }

    fn write_long(&mut self, now: Micros) {
        let Some(l) = &mut self.long else { return };
        if let Some(Err(e)) = l.file.as_mut().map(|f| f.advance(now)) {
            // What is already on the disk is kept.
            tracing::warn!("long recording: {e}");
            self.end_long();
            self.notice(tr!("The long recording stopped, because the disk cannot be written: {}", e));
        } else if l.ends.is_some_and(|t| now >= t) {
            self.end_long();
        }
    }

    fn finish_part(&mut self) {
        let Some(l) = &mut self.long else { return };
        if let Some(f) = l.file.take() {
            let _ = l.done.send(match f.finish() {
                Ok(path) => SaveResult::Saved(path),
                Err(e) => SaveResult::Failed(tr!("The long recording could not be saved: {}", e)),
            });
        }
    }

    fn end_long(&mut self) {
        if let Some(Long { file: None, done, .. }) = &self.long {
            let _ = done.send(SaveResult::Failed(tr!("There is no recording: no picture came.")));
        }
        self.finish_part();
        self.long = None;
        lock(&self.shared).long = false;
    }

    fn long_failed(&mut self, e: &std::io::Error) {
        if let Some(l) = self.long.take() {
            let _ = l.done.send(SaveResult::Failed(tr!("The long recording could not start: {}", e)));
        }
        lock(&self.shared).long = false;
    }

    fn set_status(&self, s: SessionStatus) {
        lock(&self.shared).status = s;
    }

    fn notice(&self, message: String) {
        tracing::warn!("{message}");
        lock(&self.shared).notices.push(message);
    }
}

fn make_cleaner(new: NewCleaner) -> Receiver<Box<dyn CleanVoice>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || match new() {
        Ok(c) => drop(tx.send(c)),
        Err(e) => tracing::warn!("the microphone is not cleaned: {e}"),
    });
    rx
}

/// Keeps reading while the source stops, since it may be waiting for room in a full queue.
fn stop_and_drain<T: Send>(stop: impl FnOnce() + Send, rx: &Receiver<T>) -> Vec<T> {
    let mut rest = vec![];
    std::thread::scope(|s| {
        let stopping = s.spawn(stop);
        while !stopping.is_finished() {
            rest.extend(rx.recv_timeout(Duration::from_millis(5)));
        }
    });
    rest.extend(rx.try_iter());
    rest
}
