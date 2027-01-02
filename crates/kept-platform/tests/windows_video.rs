//! Records real windows. Run with: cargo test -p kept-platform --test windows_video -- --ignored
#![cfg(windows)]

use kept_core::settings::VideoSettings;
use kept_core::{VideoCodec, VideoFormat, VideoPacket};
use kept_platform::*;
use std::process::Command;
use std::sync::mpsc::{sync_channel, Receiver};
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

/// A small window that repaints constantly.
struct TestWindow(isize);

unsafe extern "system" fn window_proc(w: HWND, msg: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            let mut r = RECT::default();
            let _ = GetClientRect(w, &mut r);
            let dc = GetDC(Some(w));
            let t = GetTickCount64() as i32;
            let brush = CreateSolidBrush(COLORREF((t as u32 / 4 % 256) << 8 | 0x40));
            FillRect(dc, &r, brush);
            let _ = DeleteObject(brush.into());
            let x = t / 4 % r.right.max(1);
            let bar = RECT { left: x, top: 0, right: x + 60, bottom: r.bottom };
            FillRect(dc, &bar, HBRUSH(GetStockObject(WHITE_BRUSH).0));
            ReleaseDC(Some(w), dc);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(w, msg, a, b),
    }
}

use windows::Win32::System::SystemInformation::GetTickCount64;

impl TestWindow {
    fn open() -> Self {
        let (tx, rx) = sync_channel(1);
        std::thread::spawn(move || unsafe {
            let module = HINSTANCE(GetModuleHandleW(None).unwrap().0);
            let class = w!("KeptTestWindow");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: module,
                lpszClassName: class,
                ..Default::default()
            };
            RegisterClassW(&wc);
            let style = WS_OVERLAPPEDWINDOW | WS_VISIBLE;
            let title = w!("Kept test");
            let w = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                class,
                title,
                style,
                80,
                80,
                1280,
                720,
                None,
                None,
                Some(module),
                None,
            )
            .unwrap();
            SetTimer(Some(w), 1, 10, None);
            tx.send(w.0 as isize).unwrap();
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() {
                DispatchMessageW(&m);
            }
        });
        Self(rx.recv().unwrap())
    }

    fn hwnd(&self) -> HWND {
        HWND(self.0 as *mut _)
    }

    fn resize(&self, w: i32, h: i32) {
        unsafe {
            SetWindowPos(self.hwnd(), None, 0, 0, w, h, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE).unwrap()
        }
    }

    fn close(&self) {
        unsafe {
            let _ = PostMessageW(Some(self.hwnd()), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        self.close();
    }
}

fn options() -> VideoOptions {
    VideoOptions { adapter: std::env::var("KEPT_TEST_ADAPTER").ok(), ..Default::default() }
}

fn settings(codec: VideoCodec) -> VideoSettings {
    VideoSettings { codec, ..Default::default() }
}

fn collect(
    rx: &Receiver<VideoEvent>,
    time: Duration,
) -> (Option<VideoFormat>, Vec<VideoPacket>, Option<StopReason>) {
    let end = Instant::now() + time;
    let (mut format, mut packets) = (None, vec![]);
    while let Ok(e) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
        match e {
            VideoEvent::Format(f) => {
                assert!(format.is_none(), "the format must not change: {f:?}");
                assert!(packets.is_empty(), "the format comes first");
                format = Some(f);
            }
            VideoEvent::Packet(p) => packets.push(p),
            VideoEvent::Stopped(r) => return (format, packets, Some(r)),
        }
    }
    (format, packets, None)
}

/// Writes a clip and checks it with FFmpeg. Returns the average colour of a frame's edge and centre.
fn check(format: VideoFormat, packets: Vec<VideoPacket>) -> (String, [u8; 3], [u8; 3]) {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("v.mp4");
    let last = packets.last().unwrap();
    let clip = kept_core::buffer::ClipData {
        highlight: None,
        video_format: format,
        audio_format: kept_core::AudioFormat {
            asc: vec![0x11, 0x90],
            priming_frames: 0,
            silence: vec![0].into(),
        },
        start: packets[0].pts,
        end: last.pts + last.duration,
        tracks: vec![],
        video: packets,
    };
    kept_core::mp4::save_clip(&clip, &path).unwrap();
    let p = path.to_str().unwrap();
    let run = |program: &str, args: &[&str]| {
        let o = Command::new(program).args(args).output().expect("these tests need FFmpeg");
        assert!(o.status.success() && o.stderr.is_empty(), "{}", String::from_utf8_lossy(&o.stderr));
        o.stdout
    };
    run("ffmpeg", &["-v", "error", "-i", p, "-f", "null", "-"]);
    let show =
        ["-v", "error", "-show_entries", "stream=codec_name,width,height,has_b_frames", "-of", "csv=p=0", p];
    let info = String::from_utf8(run("ffprobe", &show)).unwrap();
    let colour = |crop: &str| -> [u8; 3] {
        let f = format!("crop={crop},scale=1:1:flags=area,format=rgb24");
        let seek =
            ["-v", "error", "-sseof", "-0.5", "-i", p, "-frames:v", "1", "-vf", &f, "-f", "rawvideo", "-"];
        run("ffmpeg", &seek)[..3].try_into().unwrap()
    };
    (info.trim().into(), colour("8:200:0:400"), colour("400:400"))
}

fn record(codec: VideoCodec) {
    let _w = TestWindow::open();
    std::thread::sleep(Duration::from_millis(300));
    let (tx, rx) = sync_channel(1_000);
    let clock = Clock::start();
    let started = clock.now();
    let mut r =
        start_video_with(CaptureTarget::PrimaryMonitor, &settings(codec), clock, tx, options()).unwrap();
    println!("{} (copies between chips: {})", r.adapter_name(), r.copies_between_gpus());
    let (format, packets, stopped) = collect(&rx, Duration::from_secs(4));
    assert_eq!(stopped, None);
    r.stop();
    assert_eq!(collect(&rx, Duration::from_secs(2)).2, Some(StopReason::Requested));

    assert!(packets.len() > 170, "only {} frames in 4 s", packets.len());
    assert!(packets.len() < 250, "{} frames in 4 s", packets.len());
    assert!(packets[0].keyframe);
    assert!(packets[0].pts >= started && packets[0].pts < started + 2_000_000, "{}", packets[0].pts);
    assert!(packets.windows(2).all(|w| w[0].pts < w[1].pts));
    let keys: Vec<_> = packets.iter().filter(|p| p.keyframe).map(|p| p.pts).collect();
    assert!(keys.windows(2).all(|w| w[1] - w[0] <= 1_100_000), "{keys:?}");
    let format = format.unwrap();
    assert_eq!(format.height % 2 + format.width % 2, 0);
    let (info, _, _) = check(format, packets);
    println!("{info}");
    assert!(info.ends_with(",0"), "B-frames must be off: {info}");
}

#[test]
#[ignore = "needs a GPU and display"]
fn records_h264() {
    record(VideoCodec::H264);
}

#[test]
#[ignore = "needs a GPU and display"]
fn records_hevc() {
    record(VideoCodec::Hevc);
}

#[test]
#[ignore = "needs a GPU and display"]
fn records_av1() {
    record(VideoCodec::Av1);
}

#[test]
#[ignore = "needs a GPU and display"]
fn resizing_window_keeps_format() {
    let w = TestWindow::open();
    let (tx, rx) = sync_channel(1_000);
    let target = CaptureTarget::Window(w.0 as u64);
    let mut r = start_video_with(target, &settings(VideoCodec::H264), Clock::start(), tx, options()).unwrap();
    let (format, mut packets, _) = collect(&rx, Duration::from_secs(1));
    w.resize(900, 900);
    let (second, more, stopped) = collect(&rx, Duration::from_secs(2));
    r.stop();
    assert_eq!((second, stopped), (None, None));
    assert!(more.len() > 60, "{}", more.len());
    packets.extend(more);
    let (_, edge, centre) = check(format.unwrap(), packets);
    assert!(edge.iter().all(|c| *c < 12), "a square window needs black sides: {edge:?}");
    assert!(centre.iter().any(|c| *c > 30), "the window should be visible: {centre:?}");
}

#[test]
#[ignore = "needs a GPU and display"]
fn still_picture_keeps_sending_frames() {
    let w = TestWindow::open();
    unsafe { KillTimer(Some(w.hwnd()), 1).ok() };
    let (tx, rx) = sync_channel(1_000);
    let target = CaptureTarget::Window(w.0 as u64);
    let mut r = start_video_with(target, &settings(VideoCodec::H264), Clock::start(), tx, options()).unwrap();
    let (_, packets, _) = collect(&rx, Duration::from_secs(4));
    r.stop();
    assert!(packets.len() >= 4, "{}", packets.len());
    assert!(packets.windows(2).all(|w| w[1].pts - w[0].pts <= 1_100_000));
}

#[test]
#[ignore = "needs a GPU and display"]
fn closing_window_reports_target_closed() {
    let w = TestWindow::open();
    let (tx, rx) = sync_channel(1_000);
    let target = CaptureTarget::Window(w.0 as u64);
    let _r = start_video_with(target, &settings(VideoCodec::H264), Clock::start(), tx, options()).unwrap();
    collect(&rx, Duration::from_millis(500));
    w.close();
    assert_eq!(collect(&rx, Duration::from_secs(3)).2, Some(StopReason::TargetClosed));
}

#[test]
#[ignore = "needs a GPU and display"]
fn missing_encoder_is_reported() {
    let (tx, _rx) = sync_channel(10);
    let none = VideoOptions { adapter: Some("no such chip".into()), ..Default::default() };
    let s = settings(VideoCodec::Hevc);
    let r = start_video_with(CaptureTarget::PrimaryMonitor, &s, Clock::start(), tx, none);
    assert!(matches!(r.err(), Some(PlatformError::NoHardwareEncoder { codec: VideoCodec::Hevc })));
}

/// The test window never has the focus, so its picture must not be seen.
#[test]
#[ignore = "needs a GPU and display"]
fn a_game_without_focus_shows_a_text_instead() {
    let w = TestWindow::open();
    let (tx, rx) = sync_channel(1024);
    let target = CaptureTarget::Window(w.0 as u64);
    let o = VideoOptions { hide_when_away: true, ..options() };
    let mut v = start_video_with(target, &settings(VideoCodec::H264), Clock::start(), tx, o).unwrap();
    let (format, packets, stopped) = collect(&rx, Duration::from_secs(3));
    v.stop();
    assert_eq!(stopped, None);
    assert!(packets.len() >= 5, "only {} pictures", packets.len());
    // The window itself is green and white all over.
    let (_, edge, centre) = check(format.unwrap(), packets);
    assert!(edge.iter().all(|c| *c < 4), "{edge:?}");
    // Purple, from the ghost: neither the green nor the white of the window.
    let [r, g, b] = [centre[0], centre[1], centre[2]];
    assert!(b > r && b > g + 10 && b < 120, "{centre:?}");
}

#[test]
#[ignore = "needs a GPU and display"]
fn takes_a_picture_of_a_window() {
    let w = TestWindow::open();
    std::thread::sleep(Duration::from_millis(300));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("new folder").join("ñ 1.png");
    take_picture(CaptureTarget::Window(w.0 as u64), &path).unwrap();
    let p = path.to_str().unwrap();
    let args = ["-v", "error", "-i", p, "-vf", "crop=200:200,scale=1:1:flags=area,format=rgb24"];
    let out = Command::new("ffmpeg").args(args).args(["-f", "rawvideo", "-"]).output().unwrap();
    assert!(out.stderr.is_empty() && out.stdout.len() == 3, "{}", String::from_utf8_lossy(&out.stderr));
    w.close();
    std::thread::sleep(Duration::from_millis(300));
    assert!(take_picture(CaptureTarget::Window(w.0 as u64), &path).is_err());
}
