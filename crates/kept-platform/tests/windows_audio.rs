//! Plays quiet tones from separate programs and checks that each is recorded alone.
//! Run with: cargo test -p kept-platform --test windows_audio -- --ignored --test-threads=1
#![cfg(windows)]

use kept_core::buffer::{ClipData, TrackData};
use kept_core::timeline::SourceTimeline;
use kept_core::*;
use kept_platform::*;
use std::collections::HashMap;
use std::f32::consts::TAU;
use std::path::Path;
use std::process::{Child, Command};
use std::sync::mpsc::{sync_channel, Receiver};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;

/// Not a test: copies of this program run only this to play a tone.
#[test]
#[ignore = "helper"]
fn tone_player() {
    let Ok(hz) = std::env::var("KEPT_TONE") else { return };
    if std::env::var("KEPT_TONE_CHILD").is_ok() {
        std::env::remove_var("KEPT_TONE_CHILD");
        // The helper is this program again, or another one.
        let helper = std::env::var_os("KEPT_TONE_HELPER").map(std::path::PathBuf::from);
        if let Ok(hz) = std::env::var("KEPT_TONE_HELPER_HZ") {
            std::env::set_var("KEPT_TONE", hz);
        }
        let mut c = Command::new(helper.unwrap_or_else(|| std::env::current_exe().unwrap()))
            .args(["tone_player", "--exact", "--ignored"])
            .spawn()
            .unwrap();
        play(hz.parse().unwrap());
        let _ = c.kill();
        let _ = c.wait();
        return;
    }
    play(hz.parse().unwrap());
}

fn play(hz: f32) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
        let device = devices.GetDefaultAudioEndpoint(eRender, eConsole).unwrap();
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None).unwrap();
        let f = WAVEFORMATEX {
            wFormatTag: 3,
            nChannels: 2,
            nSamplesPerSec: 48_000,
            nAvgBytesPerSec: 384_000,
            nBlockAlign: 8,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        let convert = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, convert, 2_000_000, 0, &f, None).unwrap();
        let size = client.GetBufferSize().unwrap();
        let out: IAudioRenderClient = client.GetService().unwrap();
        client.Start().unwrap();
        let start = Instant::now();
        let mut n = 0u64;
        while start.elapsed() < Duration::from_secs(20) {
            let free = size - client.GetCurrentPadding().unwrap();
            let data = out.GetBuffer(free).unwrap() as *mut f32;
            for i in 0..free as usize {
                let v = (n as f32 / 48_000.0 * hz % 1.0 * TAU).sin() * 0.005;
                n += 1;
                data.add(i * 2).write(v);
                data.add(i * 2 + 1).write(v);
            }
            out.ReleaseBuffer(free, 0).unwrap();
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

struct Player(Child);

impl Player {
    fn start(dir: &Path, name: &str, hz: u32, with_child: bool) -> Self {
        let exe = dir.join(format!("{name}.exe"));
        if !exe.exists() {
            std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        }
        let mut c = Command::new(exe);
        c.args(["tone_player", "--exact", "--ignored"]).env("KEPT_TONE", hz.to_string());
        c.stdout(std::process::Stdio::null());
        if with_child {
            c.env("KEPT_TONE_CHILD", "1");
        }
        Self(c.spawn().unwrap())
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // Includes the helper that `with_child` starts.
        let pid = self.0.id().to_string();
        let _ = Command::new("taskkill").args(["/T", "/F", "/PID", &pid]).output();
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[derive(Default)]
struct Heard {
    sources: Vec<SourceInfo>,
    samples: HashMap<SourceId, Vec<f32>>,
    times: HashMap<SourceId, Vec<(Micros, usize)>>,
    problems: Vec<String>,
}

impl Heard {
    fn listen(&mut self, rx: &Receiver<AudioEvent>, time: Duration, mut enough: impl FnMut(&Self) -> bool) {
        let end = Instant::now() + time;
        while !enough(self) {
            let Ok(e) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) else { return };
            match e {
                AudioEvent::SourceAdded(s) => self.sources.push(s),
                AudioEvent::Samples { id, pts, data } => {
                    assert!(self.sources.iter().any(|s| s.id == id), "samples before the source");
                    self.times.entry(id).or_default().push((pts, data.len() / 2));
                    self.samples.entry(id).or_default().extend(data);
                }
                AudioEvent::SourceEnded(_) => {}
                AudioEvent::Problem { source, message } => self.problems.push(format!("{source}: {message}")),
            }
        }
    }

    /// Sources made by this test. Other programs may be playing sound too.
    fn ours(&self) -> Vec<&SourceInfo> {
        self.sources.iter().filter(|s| s.exe.as_deref().is_some_and(|e| e.contains("kepttone"))).collect()
    }

    fn named(&self, name: &str) -> &SourceInfo {
        let found = self.ours().into_iter().find(|s| s.exe.as_deref().is_some_and(|e| e.contains(name)));
        found.unwrap_or_else(|| panic!("{name} missing from {:?}; {:?}", self.sources, self.problems))
    }
}

/// How strong one frequency is, skipping the first half second.
fn level(samples: &[f32], hz: f32) -> f32 {
    let s: Vec<f32> = samples.chunks(2).skip(24_000).take(48_000).map(|f| f[0]).collect();
    assert!(s.len() >= 24_000, "too little sound: {}", s.len());
    let n = s.len() as f32;
    let (mut a, mut b) = (0.0, 0.0);
    for (i, v) in s.iter().enumerate() {
        let window = 0.5 - 0.5 * (TAU * i as f32 / n).cos();
        let angle = TAU * (hz * i as f32 / 48_000.0).fract();
        a += v * window * angle.cos();
        b += v * window * angle.sin();
    }
    (a * a + b * b).sqrt() * 4.0 / n
}

fn options() -> AudioOptions {
    AudioOptions { voice_apps: vec!["kepttone_voice".into()], ..Default::default() }
}

const NEVER: fn(&Heard) -> bool = |_| false;

#[test]
#[ignore = "needs an audio device"]
fn two_apps_get_separate_tracks() {
    let dir = TempDir::new().unwrap();
    let game = Player::start(dir.path(), "kepttone_game", 440, false);
    let _b = Player::start(dir.path(), "kepttone_voice", 1_000, false);
    let (tx, rx) = sync_channel(10_000);
    let clock = Clock::start();
    let o = AudioOptions { game_pid: Some(game.0.id()), ..options() };
    let mut r = start_audio(o, clock, tx).unwrap();
    let mut h = Heard::default();
    h.listen(&rx, Duration::from_secs(3), NEVER);
    r.stop();
    let (a, b) = (h.named("kepttone_game"), h.named("kepttone_voice"));
    assert_eq!((a.kind, b.kind), (SourceKind::Game, SourceKind::VoiceChat));
    let (sa, sb) = (&h.samples[&a.id], &h.samples[&b.id]);
    let levels = [level(sa, 440.0), level(sa, 1_000.0), level(sb, 1_000.0), level(sb, 440.0)];
    println!("{levels:?}");
    assert!(levels[0] > 100.0 * levels[1] && levels[0] > 0.001, "{levels:?}");
    assert!(levels[2] > 100.0 * levels[3] && levels[2] > 0.001, "{levels:?}");

    // Timestamps are on the session clock and match the amount of sound.
    let t = &h.times[&a.id];
    assert!(t[0].0 > 0 && t[0].0 < 1_500_000, "{}", t[0].0);
    let span = t.last().unwrap().0 - t[0].0;
    let frames: usize = t[..t.len() - 1].iter().map(|x| x.1).sum();
    assert!((span - frames as i64 * 1_000 / 48).abs() < 30_000, "{span} us for {frames} frames");
}

#[test]
#[ignore = "needs an audio device"]
fn app_started_later_is_added() {
    let dir = TempDir::new().unwrap();
    let (tx, rx) = sync_channel(10_000);
    let mut r = start_audio(options(), Clock::start(), tx).unwrap();
    let mut h = Heard::default();
    h.listen(&rx, Duration::from_millis(700), NEVER);
    assert!(h.ours().is_empty());
    let _p = Player::start(dir.path(), "kepttone_late", 440, false);
    let start = Instant::now();
    h.listen(&rx, Duration::from_secs(5), |h| !h.ours().is_empty());
    println!("noticed after {:?}", start.elapsed());
    assert!(start.elapsed() < Duration::from_millis(1_500), "{:?}", start.elapsed());
    r.stop();
}

#[test]
#[ignore = "needs an audio device"]
fn restarted_app_keeps_its_track() {
    let dir = TempDir::new().unwrap();
    let (tx, rx) = sync_channel(10_000);
    let mut r = start_audio(options(), Clock::start(), tx).unwrap();
    let mut h = Heard::default();
    let p = Player::start(dir.path(), "kepttone_again", 440, false);
    h.listen(&rx, Duration::from_secs(5), |h| !h.samples.is_empty() && !h.ours().is_empty());
    drop(p);
    h.listen(&rx, Duration::from_secs(1), NEVER);
    let before = h.samples[&h.ours()[0].id].len();
    let _p = Player::start(dir.path(), "kepttone_again", 440, false);
    h.listen(&rx, Duration::from_secs(2), NEVER);
    r.stop();
    assert!(h.ours().iter().all(|s| s.id == h.ours()[0].id), "{:?}", h.ours());
    assert!(h.samples[&h.ours()[0].id].len() > before + 48_000);
}

#[test]
#[ignore = "needs an audio device"]
fn never_record_is_respected() {
    let dir = TempDir::new().unwrap();
    let _p = Player::start(dir.path(), "kepttone_secret", 440, false);
    let _q = Player::start(dir.path(), "kepttone_open", 440, false);
    let (tx, rx) = sync_channel(10_000);
    let o = AudioOptions { never_record: vec!["KEPTTONE_Secret.exe".into()], ..options() };
    let mut r = start_audio(o, Clock::start(), tx).unwrap();
    let mut h = Heard::default();
    h.listen(&rx, Duration::from_secs(2), NEVER);
    r.stop();
    assert_eq!(h.ours().len(), 1);
    h.named("kepttone_open");
}

#[test]
#[ignore = "needs an audio device"]
fn child_processes_share_one_track() {
    let dir = TempDir::new().unwrap();
    let _p = Player::start(dir.path(), "kepttone_family", 440, true);
    let (tx, rx) = sync_channel(10_000);
    let mut r = start_audio(options(), Clock::start(), tx).unwrap();
    let mut h = Heard::default();
    h.listen(&rx, Duration::from_secs(3), NEVER);
    r.stop();
    assert_eq!(h.ours().len(), 1, "{:?}", h.ours());
}

/// A 440 Hz program that starts another program playing 1,000 Hz, as a launcher does.
fn launcher(dir: &Path) -> Player {
    let game = dir.join("kepttone_child.exe");
    std::fs::copy(std::env::current_exe().unwrap(), &game).unwrap();
    std::env::set_var("KEPT_TONE_HELPER", &game);
    std::env::set_var("KEPT_TONE_HELPER_HZ", "1000");
    let p = Player::start(dir, "kepttone_launcher", 440, true);
    std::env::remove_var("KEPT_TONE_HELPER");
    std::env::remove_var("KEPT_TONE_HELPER_HZ");
    std::thread::sleep(Duration::from_millis(700));
    p
}

#[test]
#[ignore = "needs an audio device"]
fn never_record_holds_for_programs_started_by_another() {
    let dir = TempDir::new().unwrap();
    let _p = launcher(dir.path());
    let (tx, rx) = sync_channel(10_000);
    let o = AudioOptions { never_record: vec!["kepttone_child".into()], ..options() };
    let mut r = start_audio(o, Clock::start(), tx).unwrap();
    let mut h = Heard::default();
    h.listen(&rx, Duration::from_secs(3), NEVER);
    r.stop();
    for s in h.ours() {
        let heard = h.samples.get(&s.id).map_or(0, Vec::len);
        assert_eq!(heard, 0, "{} may contain the private program", s.name);
    }
    assert!(h.problems.iter().any(|p| p.contains("kepttone_child")), "{:?}", h.problems);
}

#[test]
#[ignore = "needs an audio device"]
fn a_launcher_does_not_repeat_its_game() {
    let dir = TempDir::new().unwrap();
    let _p = launcher(dir.path());
    let (tx, rx) = sync_channel(10_000);
    let mut r = start_audio(options(), Clock::start(), tx).unwrap();
    let mut h = Heard::default();
    h.listen(&rx, Duration::from_secs(3), NEVER);
    r.stop();
    let child = &h.samples[&h.named("kepttone_child").id];
    assert!(level(child, 1_000.0) > 100.0 * level(child, 440.0));
    let others = h.ours().into_iter().filter(|s| !s.name.contains("child"));
    for s in others {
        assert_eq!(h.samples.get(&s.id).map_or(0, Vec::len), 0, "{} repeats the game", s.name);
    }
}

#[test]
#[ignore = "needs an audio device"]
fn seventeenth_app_goes_to_other_apps() {
    let dir = TempDir::new().unwrap();
    let _p: Vec<_> =
        (0..17).map(|n| Player::start(dir.path(), &format!("kepttone_{n}"), 300 + n * 50, false)).collect();
    let (tx, rx) = sync_channel(50_000);
    let mut r = start_audio(options(), Clock::start(), tx).unwrap();
    let mut h = Heard::default();
    h.listen(&rx, Duration::from_secs(8), |h| h.ours().len() == 17);
    r.stop();
    let of = |k| h.sources.iter().filter(|s| s.kind == k).count();
    assert_eq!(of(SourceKind::App), MAX_APP_TRACKS);
    assert!(of(SourceKind::OtherApps) >= 1);
    assert!(h.problems.is_empty(), "{:?}", h.problems);
}

#[test]
#[ignore = "needs an audio device"]
fn microphone_is_a_source_or_a_clear_problem() {
    let (tx, rx) = sync_channel(10_000);
    let o = AudioOptions { record_microphone: true, mic_mono: true, ..options() };
    let mut r = start_audio(o, Clock::start(), tx).unwrap();
    let mut h = Heard::default();
    h.listen(&rx, Duration::from_secs(1), NEVER);
    r.stop();
    match h.sources.iter().find(|s| s.kind == SourceKind::Microphone) {
        // Only the amount is checked. What was said is never looked at.
        Some(m) => assert!(h.samples[&m.id].len() > 48_000, "{}", h.samples[&m.id].len()),
        None => assert!(h.problems.iter().any(|p| p.starts_with("Microphone")), "{:?}", h.problems),
    }
}

#[test]
fn aac_round_trip() {
    let mut e = new_aac_encoder(160_000).unwrap();
    // A click at exactly 1 s, and a tone in the last second.
    let mut samples = vec![0.0f32; 48_000 * 3 * 2];
    samples[96_000..96_000 + 48].fill(0.8);
    for i in 96_000..144_000 {
        let v = (i as f32 * 440.0 / 48_000.0 % 1.0 * TAU).sin() * 0.5;
        samples[i * 2] = v;
        samples[i * 2 + 1] = v;
    }
    let mut blocks = vec![];
    SourceTimeline::new().push(0, &samples, &mut blocks);
    let packets: Vec<_> = blocks.iter().flat_map(|b| e.encode(b).unwrap()).collect();
    assert!(packets.windows(2).all(|w| w[1].block == w[0].block + 1));
    assert_eq!(packets[0].block, 0);

    let dir = TempDir::new().unwrap();
    let frame = |n: i64| VideoPacket {
        pts: n * 100_000,
        duration: 100_000,
        keyframe: n == 0,
        data: vec![0; 8].into(),
    };
    let clip = ClipData {
        highlight: None,
        video_format: VideoFormat {
            codec: VideoCodec::H264,
            width: 64,
            height: 64,
            fps: 10,
            // Any valid header works: only the sound is decoded.
            parameter_sets: vec![0, 0, 1, 0x67, 66, 0, 10, 0xf8, 0x41, 0xa2, 0, 0, 1, 0x68, 0xce, 0x38, 0x80],
        },
        audio_format: e.format().clone(),
        video: (0..30).map(frame).collect(),
        tracks: vec![TrackData {
            source: SourceInfo { id: SourceId(0), kind: SourceKind::Mix, name: "Mix".into(), exe: None },
            packets,
        }],
        start: 0,
        end: 3_000_000,
    };
    let path = dir.path().join("a.mp4");
    mp4::save_clip(&clip, &path).unwrap();
    let args = ["-v", "error", "-i", path.to_str().unwrap(), "-map", "0:a", "-f", "f32le", "-"];
    let out = Command::new("ffmpeg").args(args).output().expect("these tests need FFmpeg");
    // The pictures are placeholders, so only complaints about the sound count.
    let errors = String::from_utf8_lossy(&out.stderr).into_owned();
    let errors: Vec<_> = errors.lines().filter(|l| !l.contains("h264")).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let heard: Vec<f32> = out.stdout.chunks(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
    let first = heard[..180_000].chunks(2).map(|f| f[0].abs()).enumerate();
    let at = first.max_by(|a, b| a.1.total_cmp(&b.1)).unwrap().0 as i64;
    println!("click at {at}, priming {}", e.format().priming_frames);
    assert!((at - 48_012).abs() <= 32, "{at}");
    let tone = &heard[2 * 96_000 - 48_000..];
    assert!(level(tone, 440.0) > 0.4, "{}", level(tone, 440.0));
    assert!(level(tone, 1_000.0) < 0.004);
}
