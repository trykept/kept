//! Runs whole sessions with made-up pictures and sound, faster than real time.
#![cfg(windows)]

use kept_core::games::GameId;
use kept_core::highlights::{Highlight, Moment, Play, FOOTAGE};
use kept_core::settings::Settings;
use kept_core::voice::CleanVoice;
use kept_core::*;
use kept_platform::*;
use kept_recorder::clean::clean_clip;
use kept_recorder::session::*;
use std::f32::consts::TAU;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tempfile::TempDir;

const S: Micros = 1_000_000;

struct Fake;
impl VideoRecorder for Fake {
    fn stop(&mut self) {}
    fn adapter_name(&self) -> &str {
        "fake"
    }
    fn copies_between_gpus(&self) -> bool {
        false
    }
}
impl AudioRecorder for Fake {
    fn stop(&mut self) {}
}

/// Stands in for the voice model: everything comes out at half the loudness, and late.
struct Quieter {
    input: Vec<f32>,
    late: Vec<f32>,
}

fn quieter() -> Box<dyn CleanVoice> {
    Box::new(Quieter { input: vec![], late: vec![0.0; 2_400] })
}

impl CleanVoice for Quieter {
    fn push(&mut self, mono: &[f32], out: &mut Vec<f32>) {
        self.input.extend(mono);
        let whole = self.input.len() / 480 * 480;
        self.late.extend(self.input.drain(..whole).map(|v| v / 2.0));
        out.extend(self.late.drain(..whole));
    }
    fn delay(&self) -> usize {
        2_400
    }
    fn waiting(&self) -> usize {
        self.input.len()
    }
}

/// Stands in for the screen and sound devices.
struct Sim {
    dir: TempDir,
    now: Arc<AtomicI64>,
    video: Arc<Mutex<Option<SyncSender<VideoEvent>>>>,
    audio: Arc<Mutex<Option<SyncSender<AudioEvent>>>>,
    starts: Arc<AtomicUsize>,
    game_runs: Arc<AtomicBool>,
    frame: i64,
}

const SOURCES: [(u32, SourceKind, &str, f32); 4] = [
    (1, SourceKind::Game, "Dota 2", 400.0),
    (2, SourceKind::VoiceChat, "Discord", 800.0),
    (3, SourceKind::App, "Spotify", 1_600.0),
    (4, SourceKind::Microphone, "Microphone", 3_200.0),
];

impl Sim {
    fn start(change: impl FnOnce(&mut Settings)) -> (Self, Session) {
        let sim = Self {
            dir: TempDir::new().unwrap(),
            now: Arc::default(),
            video: Arc::default(),
            audio: Arc::default(),
            starts: Arc::default(),
            game_runs: Arc::default(),
            frame: 0,
        };
        let mut settings = Settings { clip_dir: sim.dir.path().join("clips"), ..Default::default() };
        change(&mut settings);
        let clean = settings.audio.isolate_voice;
        let (now, video, audio, starts) =
            (sim.now.clone(), sim.video.clone(), sim.audio.clone(), sim.starts.clone());
        let game_runs = sim.game_runs.clone();
        let backends = Backends {
            game_is_running: Box::new(move || game_runs.load(Ordering::SeqCst)),
            start_video: Box::new(move |_, tx| {
                starts.fetch_add(1, Ordering::SeqCst);
                let parameter_sets =
                    vec![0, 0, 1, 0x67, 66, 0, 10, 0xf8, 0x41, 0xa2, 0, 0, 1, 0x68, 0xce, 0x38, 0x80];
                let codec = VideoCodec::H264;
                let f = VideoFormat { codec, width: 64, height: 64, fps: 60, parameter_sets };
                tx.send(VideoEvent::Format(f)).unwrap();
                *video.lock().unwrap() = Some(tx);
                Ok(Box::new(Fake))
            }),
            start_audio: Box::new(move |_, tx| {
                for (id, kind, name, _) in SOURCES {
                    let s = SourceInfo { id: SourceId(id), kind, name: name.into(), exe: None };
                    tx.send(AudioEvent::SourceAdded(s)).unwrap();
                }
                *audio.lock().unwrap() = Some(tx);
                Ok(Box::new(Fake))
            }),
            new_encoder: Box::new(|| new_aac_encoder(160_000)),
            new_cleaner: clean.then(|| Arc::new(|| Ok(quieter())) as NewCleaner),
            now: Box::new(move || now.load(Ordering::SeqCst)),
            local_time: Box::new(|| "2027-01-01 21-30-05".into()),
            footage: FOOTAGE,
        };
        let game = GameId { id: "dota 2".into(), name: "Dota 2".into() };
        let spill = sim.dir.path().join("buffer");
        let session = Session::start(game, settings, spill, backends).unwrap();
        (sim, session)
    }

    fn send_video(&self, e: VideoEvent) {
        // The session may be between two recorders.
        let tx = self.video.lock().unwrap().clone();
        if let Some(tx) = tx {
            let _ = tx.send(e);
        }
    }

    /// Plays this much time. Each source is a steady tone.
    fn play(&mut self, seconds: f64) {
        let end = self.frame + (seconds * 60.0) as i64;
        while self.frame < end {
            let n = self.frame;
            let pts = n * S / 60;
            let data: PacketData = vec![0, 0, 0, 4, 0x65, 1, 2, n as u8].into();
            self.send_video(VideoEvent::Packet(VideoPacket {
                pts,
                duration: S / 60,
                keyframe: n % 60 == 0,
                data,
            }));
            let audio = self.audio.lock().unwrap().clone().unwrap();
            for (id, _, _, hz) in SOURCES {
                let tone = |i: i64| (((n * 800 + i) as f32 * hz / 48_000.0) % 1.0 * TAU).sin() * 0.1;
                let data = (0..1_600).map(|i| tone(i / 2)).collect();
                audio.send(AudioEvent::Samples { id: SourceId(id), pts, data }).unwrap();
            }
            self.frame += 1;
            self.now.store(self.frame * S / 60, Ordering::SeqCst);
        }
    }

    fn now(&self) -> Micros {
        self.now.load(Ordering::SeqCst)
    }

    fn files(&self) -> Vec<PathBuf> {
        let Ok(d) = std::fs::read_dir(self.dir.path().join("clips")) else { return vec![] };
        d.map(|e| e.unwrap().path()).collect()
    }
}

fn saved(rx: Receiver<SaveResult>) -> PathBuf {
    match rx.recv_timeout(Duration::from_secs(10)) {
        Ok(SaveResult::Saved(p)) => p,
        other => panic!("{other:?}"),
    }
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(10), "waited too long for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn decode(path: &Path, track: usize) -> Vec<f32> {
    let map = format!("0:a:{track}");
    let args = [
        "-v",
        "error",
        "-i",
        path.to_str().unwrap(),
        "-map",
        &map,
        "-af",
        "pan=mono|c0=c0",
        "-f",
        "f32le",
        "-",
    ];
    let out = Command::new("ffmpeg").args(args).output().expect("these tests need FFmpeg");
    out.stdout.chunks(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect()
}

fn level(s: &[f32], hz: f32) -> f32 {
    let s = &s[48_000..96_000];
    let (mut a, mut b) = (0.0, 0.0);
    for (i, v) in s.iter().enumerate() {
        let angle = TAU * (hz * i as f32 / 48_000.0).fract();
        a += v * angle.cos();
        b += v * angle.sin();
    }
    (a * a + b * b).sqrt() * 2.0 / s.len() as f32
}

fn video_packets(path: &Path) -> usize {
    let args = ["-v", "quiet", "-select_streams", "v", "-count_packets", "-show_entries"];
    let more = ["stream=nb_read_packets", "-of", "csv=p=0", path.to_str().unwrap()];
    let out = Command::new("ffprobe").args(args).args(more).output().unwrap();
    String::from_utf8(out.stdout).unwrap().trim().parse().unwrap()
}

#[test]
fn saves_clip_with_all_tracks() {
    let (mut sim, session) = Sim::start(|_| {});
    sim.play(20.0);
    assert_eq!(session.status(), SessionStatus::Recording);
    let rx = session.save(SaveRequest { pressed_at: sim.now(), seconds: 15 });
    sim.play(2.0);
    let path = saved(rx);
    assert_eq!(path.file_name().unwrap(), "Dota 2 2027-01-01 21-30-05.mp4");
    let names: Vec<_> = mp4::read_sources(&path).unwrap().into_iter().map(|s| s.name).collect();
    assert_eq!(names, ["Mix", "Dota 2", "Discord", "Microphone", "Spotify"]);
    let mix = decode(&path, 0);
    for (_, kind, name, hz) in SOURCES {
        let heard = level(&mix, hz);
        let want = if kind == SourceKind::App { 0.0 } else { 0.1 };
        assert!((heard - want).abs() < 0.01, "{name} in the mix: {heard}");
        let track = names.iter().position(|n| n == name).unwrap();
        assert!((level(&decode(&path, track), hz) - 0.1).abs() < 0.01, "{name}'s own track");
    }
    let length = mix.len() as f64 / 48_000.0;
    assert!((15.0..16.2).contains(&length), "{length}");
}

#[test]
fn two_quick_saves_make_two_files() {
    let (mut sim, session) = Sim::start(|_| {});
    sim.play(10.0);
    let a = session.save(SaveRequest { pressed_at: sim.now(), seconds: 15 });
    sim.play(0.05);
    let b = session.save(SaveRequest { pressed_at: sim.now(), seconds: 15 });
    sim.play(2.0);
    assert_ne!(saved(a), saved(b));
    assert_eq!(sim.files().len(), 2);
}

#[test]
fn clip_ends_at_the_keypress_plus_the_chosen_time() {
    for (after, want) in [(0, 15.0), (5, 20.0)] {
        let (mut sim, session) = Sim::start(|s| s.after_hotkey_seconds = after);
        sim.play(20.0);
        let rx = session.save(SaveRequest { pressed_at: sim.now(), seconds: 15 });
        sim.play(10.0);
        let frames = video_packets(&saved(rx)) as f64 / 60.0;
        assert!((want..want + 1.1).contains(&frames), "{frames} s instead of {want}");
    }
}

#[test]
fn recording_continues_during_save() {
    let (mut sim, session) = Sim::start(|_| {});
    sim.play(20.0);
    let a = session.save(SaveRequest { pressed_at: sim.now(), seconds: 30 });
    sim.play(5.0);
    let b = session.save(SaveRequest { pressed_at: sim.now(), seconds: 30 });
    sim.play(2.0);
    saved(a);
    assert_eq!(video_packets(&saved(b)), 25 * 60);
}

#[test]
fn device_loss_restarts_and_keeps_buffer() {
    let (mut sim, session) = Sim::start(|_| {});
    sim.play(20.0);
    sim.send_video(VideoEvent::Stopped(StopReason::DeviceLost));
    *sim.video.lock().unwrap() = None;
    let rx = session.save(SaveRequest { pressed_at: sim.now(), seconds: 15 });
    wait_for("a restart", || sim.starts.load(Ordering::SeqCst) == 2);
    sim.play(3.0);
    let frames = video_packets(&saved(rx));
    assert!((15 * 60..=16 * 60 + 1).contains(&frames), "{frames}");
    sim.play(17.0);
    assert_eq!(session.status(), SessionStatus::Recording);
    let rx = session.save(SaveRequest { pressed_at: sim.now(), seconds: 15 });
    sim.play(2.0);
    assert!(video_packets(&saved(rx)) >= 15 * 60);
}

#[test]
fn save_failure_is_reported_and_recording_continues() {
    let (mut sim, session) = Sim::start(|_| {});
    // A file where the clip folder should be.
    let clips = sim.dir.path().join("clips");
    std::fs::write(&clips, "").unwrap();
    sim.play(5.0);
    let rx = session.save(SaveRequest { pressed_at: sim.now(), seconds: 15 });
    sim.play(2.0);
    assert!(matches!(rx.recv_timeout(Duration::from_secs(10)), Ok(SaveResult::Failed(_))));
    std::fs::remove_file(&clips).unwrap();
    let rx = session.save(SaveRequest { pressed_at: sim.now(), seconds: 15 });
    sim.play(2.0);
    saved(rx);
}

#[test]
fn nothing_recorded_yet_is_a_clear_failure() {
    let (sim, session) = Sim::start(|_| {});
    let rx = session.save(SaveRequest { pressed_at: 0, seconds: 15 });
    sim.now.store(5 * S, Ordering::SeqCst);
    match rx.recv_timeout(Duration::from_secs(10)) {
        Ok(SaveResult::Failed(m)) => assert!(m.contains("nothing has been recorded"), "{m}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn game_exit_finishes_pending_saves() {
    let (mut sim, session) = Sim::start(|s| s.after_hotkey_seconds = 10);
    sim.play(20.0);
    let rx = session.save(SaveRequest { pressed_at: sim.now(), seconds: 15 });
    sim.play(1.0);
    sim.send_video(VideoEvent::Stopped(StopReason::TargetClosed));
    let path = saved(rx);
    assert!(video_packets(&path) >= 15 * 60);
    wait_for("the end", || session.status() == SessionStatus::Ended);
    session.stop();
    assert_eq!(std::fs::read_dir(sim.dir.path().join("buffer")).unwrap().count(), 0);
}

#[test]
fn footage_can_be_saved_after_the_game_closes() {
    let (mut sim, session) = Sim::start(|_| {});
    sim.play(20.0);
    sim.send_video(VideoEvent::Stopped(StopReason::TargetClosed));
    wait_for("the end", || session.status() == SessionStatus::Ended);
    // Pressed ten seconds later: the last moments are still what the user wants.
    sim.now.fetch_add(10 * S, Ordering::SeqCst);
    let path = saved(session.save(SaveRequest { pressed_at: sim.now(), seconds: 15 }));
    assert!(video_packets(&path) >= 15 * 60, "{}", video_packets(&path));
}

#[test]
fn finishing_keeps_the_footage_too() {
    let (mut sim, session) = Sim::start(|_| {});
    sim.play(20.0);
    session.finish();
    wait_for("the end", || session.status() == SessionStatus::Ended);
    saved(session.save(SaveRequest { pressed_at: sim.now(), seconds: 15 }));
}

#[test]
fn a_new_window_of_the_same_game_keeps_the_footage() {
    let (mut sim, session) = Sim::start(|_| {});
    sim.game_runs.store(true, Ordering::SeqCst);
    sim.play(20.0);
    sim.send_video(VideoEvent::Stopped(StopReason::TargetClosed));
    *sim.video.lock().unwrap() = None;
    wait_for("the status", || session.status() == SessionStatus::WaitingForWindow);
    session.use_new_window();
    wait_for("a restart", || sim.starts.load(Ordering::SeqCst) == 2);
    sim.play(2.0);
    wait_for("the status", || session.status() == SessionStatus::Recording);
    let path = saved({
        let rx = session.save(SaveRequest { pressed_at: sim.now(), seconds: 15 });
        sim.play(2.0);
        rx
    });
    assert!(video_packets(&path) >= 12 * 60, "{}", video_packets(&path));
}

#[test]
fn stopping_finishes_pending_saves() {
    let (mut sim, session) = Sim::start(|_| {});
    sim.play(20.0);
    let rx = session.save(SaveRequest { pressed_at: sim.now(), seconds: 15 });
    session.stop();
    saved(rx);
}

#[test]
fn a_long_recording_goes_on_while_clips_are_saved() {
    let (mut sim, session) = Sim::start(|_| {});
    sim.play(5.0);
    // Made-up time runs faster than the session, which has to catch up first.
    std::thread::sleep(Duration::from_millis(600));
    let (tx, done) = channel();
    session.start_long(tx);
    wait_for("the long recording", || session.is_long());
    sim.play(20.0);
    let clip = session.save(SaveRequest { pressed_at: sim.now(), seconds: 15 });
    sim.play(10.0);
    let clip = saved(clip);
    std::thread::sleep(Duration::from_millis(600));
    session.stop_long();
    std::thread::sleep(Duration::from_millis(600));
    sim.play(1.0);
    wait_for("the end", || !session.is_long());
    let long = saved(done);
    assert_ne!(long, clip);
    let seconds = video_packets(&long) as f64 / 60.0;
    assert!((30.0..33.0).contains(&seconds), "{seconds}");
    let names: Vec<_> = mp4::read_sources(&long).unwrap().into_iter().map(|s| s.name).collect();
    assert_eq!(names, ["Mix", "Dota 2", "Discord", "Microphone", "Spotify"]);
    assert!((level(&decode(&long, 1), 400.0) - 0.1).abs() < 0.01);
    assert_eq!(sim.files().len(), 2);
}

#[test]
fn a_long_recording_survives_a_restart_and_the_end_of_the_game() {
    let (mut sim, session) = Sim::start(|_| {});
    sim.play(3.0);
    // Made-up time runs faster than the session, which has to catch up first.
    std::thread::sleep(Duration::from_millis(600));
    let (tx, done) = channel();
    session.start_long(tx);
    wait_for("the long recording", || session.is_long());
    sim.play(5.0);
    sim.send_video(VideoEvent::Stopped(StopReason::DeviceLost));
    wait_for("the restart", || sim.starts.load(Ordering::SeqCst) == 2);
    wait_for("the picture", || session.status() == SessionStatus::Recording);
    sim.play(5.0);
    session.stop();
    let files: Vec<_> = done.iter().collect();
    assert_eq!(files.len(), 2, "{files:?}");
    for f in files {
        let SaveResult::Saved(p) = f else { panic!("{f:?}") };
        assert!(video_packets(&p) >= 240, "{}", video_packets(&p));
    }
}

#[test]
fn a_moment_is_kept_with_its_reason_long_after_it_happened() {
    let (mut sim, session) = Sim::start(|s| s.after_hotkey_seconds = 10);
    sim.play(55.0);
    let highlight = Highlight { play: Play::Goal, count: 2 };
    // Longer ago than the key could reach.
    let path = saved(session.keep(Moment { start: 6 * S, end: 34 * S, highlight }));
    assert!((28 * 60..=29 * 60 + 1).contains(&video_packets(&path)), "{}", video_packets(&path));
    assert_eq!(mp4::read_highlight(&path).unwrap(), Some(highlight));
}

#[test]
fn a_moment_cut_short_by_the_game_closing_is_not_moved() {
    let (mut sim, session) = Sim::start(|_| {});
    sim.play(30.0);
    sim.send_video(VideoEvent::Stopped(StopReason::TargetClosed));
    wait_for("the end", || session.status() == SessionStatus::Ended);
    let highlight = Highlight { play: Play::OvertimeGoal, count: 1 };
    let path = saved(session.keep(Moment { start: 8 * S, end: 36 * S, highlight }));
    assert_eq!(video_packets(&path), 22 * 60);
}

/// Where a steady tone is in its swing, from 0 to 1, in the second that starts at `from`.
fn phase(s: &[f32], hz: f32, from: usize) -> f32 {
    let (mut a, mut b) = (0.0, 0.0);
    for (i, v) in s[from..from + 48_000].iter().enumerate() {
        let angle = TAU * (hz * i as f32 / 48_000.0).fract();
        a += v * angle.cos();
        b += v * angle.sin();
    }
    a.atan2(b) / TAU
}

#[test]
fn a_saved_clip_is_cleaned_without_moving_anything() {
    let (mut sim, session) = Sim::start(|_| {});
    sim.play(12.0);
    let rx = session.save(SaveRequest { pressed_at: sim.now(), seconds: 10 });
    sim.play(2.0);
    let path = saved(rx);
    let before: Vec<_> = (0..5).map(|n| decode(&path, n)).collect();
    let pictures = video_packets(&path);

    assert!(clean_clip(&path, || Ok(quieter())).unwrap());

    let after: Vec<_> = (0..5).map(|n| decode(&path, n)).collect();
    assert_eq!(video_packets(&path), pictures);
    // The microphone is the fourth track, and is heard in the mix.
    for (track, hz, want) in [(3, 3_200.0, 0.05), (0, 3_200.0, 0.05), (0, 400.0, 0.1), (0, 800.0, 0.1)] {
        let (was, is) = (&before[track], &after[track]);
        assert!((level(is, hz) - want).abs() < 0.005, "{hz} on track {track}: {}", level(is, hz));
        for second in [1, 5, 8] {
            let moved = phase(is, hz, second * 48_000) - phase(was, hz, second * 48_000);
            let moved = (moved - moved.round()).abs();
            assert!(moved < 0.05, "{hz} on track {track} moved {moved} of a swing");
        }
    }
    assert!(level(&after[0], 1_600.0) < 0.01, "music stays out of the mix");
    assert_eq!(before[4], after[4], "other tracks are not touched");
}

#[test]
fn a_clip_changed_or_deleted_meanwhile_is_left_alone() {
    let (mut sim, session) = Sim::start(|_| {});
    sim.play(5.0);
    let rx = session.save(SaveRequest { pressed_at: sim.now(), seconds: 3 });
    sim.play(2.0);
    let path = saved(rx);
    let edited = mp4::open_clip(&path).unwrap();
    let edit = || {
        let mut short = edited.clone();
        short.trim(0, S);
        mp4::replace_clip(&short, &path).unwrap();
        Ok(quieter())
    };
    assert!(!clean_clip(&path, edit).unwrap());
    let length = decode(&path, 0).len();
    assert!(length < 2 * 48_000, "the edit is kept: {length}");

    let delete = || {
        std::fs::remove_file(&path).unwrap();
        Ok(quieter())
    };
    assert!(!clean_clip(&path, delete).unwrap());
    assert!(sim.files().is_empty());

    // A failure leaves the clip as it was.
    let rx = session.save(SaveRequest { pressed_at: sim.now(), seconds: 3 });
    sim.play(2.0);
    let path = saved(rx);
    let before = std::fs::read(&path).unwrap();
    assert!(clean_clip(&path, || Err("no model".into())).is_err());
    assert!(before == std::fs::read(&path).unwrap());
}

#[test]
fn the_microphone_is_cleaned_during_a_long_recording() {
    for clean in [true, false] {
        let (mut sim, session) = Sim::start(|s| s.audio.isolate_voice = clean);
        sim.play(5.0);
        // Made-up time runs faster than the session, which has to catch up first.
        let catch_up = || std::thread::sleep(Duration::from_millis(600));
        catch_up();
        let (tx, rx) = channel();
        session.start_long(tx);
        wait_for("the recording", || session.is_long());
        // The cleaner is made on another thread.
        catch_up();
        sim.play(10.0);
        catch_up();
        session.stop_long();
        catch_up();
        sim.play(2.0);
        let path = saved(rx);
        let microphone = decode(&path, 3);
        let want = if clean { 0.05 } else { 0.1 };
        let late = &microphone[3 * 48_000..];
        assert!((level(late, 3_200.0) - want).abs() < 0.005, "{clean}: {}", level(late, 3_200.0));
        assert!((level(&decode(&path, 0)[3 * 48_000..], 3_200.0) - want).abs() < 0.005);
        // One steady tone from the first second to the last means that nothing was lost or moved.
        let moved = phase(&microphone, 3_200.0, 0) - phase(&microphone, 3_200.0, 8 * 48_000);
        assert!((moved - moved.round()).abs() < 0.05, "{clean}: moved {moved} of a swing");

        // Afterwards the microphone is as loud as before.
        sim.play(8.0);
        catch_up();
        let rx = session.save(SaveRequest { pressed_at: sim.now(), seconds: 5 });
        sim.play(2.0);
        let after = decode(&saved(rx), 3);
        // The last seconds, which came at an even pace.
        assert!((level(&after[2 * 48_000..], 3_200.0) - 0.1).abs() < 0.005);
    }
}
