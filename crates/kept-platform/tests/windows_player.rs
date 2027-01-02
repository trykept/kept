//! Plays a test clip without making a sound: every volume is zero, or the sound is too quiet to hear.
#![cfg(windows)]

use kept_core::buffer::{ClipData, TrackData};
use kept_core::mp4::{self, codec_config};
use kept_core::settings::{Quality, VideoSettings};
use kept_core::*;
use kept_platform::*;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Four seconds at 60 fps. The picture gets brighter by a fixed step each second.
fn clip(dir: &Path) -> PathBuf {
    let raw = dir.join("v.h264");
    let src = "color=c=black:s=640x360:r=60:d=4,format=yuv420p,geq=lum='40+40*floor(T)':cb=128:cr=128";
    let x264 = ["-c:v", "libx264", "-x264-params", "bframes=0:keyint=60:min-keyint=60:scenecut=0:aud=1"];
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", src])
        .args(x264)
        .arg(&raw)
        .output()
        .expect("these tests need FFmpeg");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let stream = std::fs::read(raw).unwrap();
    let frames = codec_config::split_frames(VideoCodec::H264, &stream);
    let sets = codec_config::parameter_sets(VideoCodec::H264, &frames[0]);
    let e = new_aac_encoder(160_000).unwrap();
    let quiet = e.format().silence.clone();
    let packets: Vec<_> =
        (0..188).map(|block| AudioPacket { block, data: PacketData::Memory(quiet.clone()) }).collect();
    let track = |id, kind| TrackData {
        source: SourceInfo { id: SourceId(id), kind, name: "x".into(), exe: None },
        packets: packets.clone(),
    };
    let c = ClipData {
        highlight: None,
        video_format: VideoFormat {
            codec: VideoCodec::H264,
            width: 640,
            height: 360,
            fps: 60,
            parameter_sets: sets,
        },
        audio_format: e.format().clone(),
        video: (0..)
            .zip(&frames)
            .map(|(n, f)| VideoPacket {
                pts: n * 1_000_000 / 60,
                duration: 16_667,
                keyframe: n % 60 == 0,
                data: codec_config::to_sample(VideoCodec::H264, f).into(),
            })
            .collect(),
        tracks: vec![track(0, SourceKind::Mix), track(1, SourceKind::Game), track(2, SourceKind::App)],
        start: 0,
        end: 4_000_000,
    };
    let path = dir.join("clip.mp4");
    mp4::save_clip(&c, &path).unwrap();
    path
}

/// Which second a picture belongs to, from its brightness.
fn second(p: &Picture) -> i64 {
    let at = (p.width as usize * (p.height as usize / 2) + p.width as usize / 2) * 4;
    ((f32::from(p.pixels[at]) / 255.0 * 219.0 + 16.0 - 40.0) / 40.0).round() as i64
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(8), "waited too long for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_picture_from_any_moment() {
    let d = tempfile::tempdir().unwrap();
    let path = clip(d.path());
    for on_gpu in [false, true] {
        let mut p = Pictures::open(&path, (320, 320), on_gpu).unwrap();
        for at in [2_500_000, 0, 3_900_000, 1_000_000] {
            p.seek(at).unwrap();
            let got = p.next(at).unwrap().unwrap();
            assert_eq!((got.width, got.height), (320, 180));
            assert!((got.time - at).abs() < 20_000, "{} {at}", got.time);
            assert_eq!(second(&got), at / 1_000_000, "{at} gpu {on_gpu}");
        }
        // Past the end, the last picture stays.
        p.seek(3_990_000).unwrap();
        assert_eq!(second(&p.next(9_000_000).unwrap().unwrap()), 3);
        assert!(p.next(9_000_000).unwrap().is_none());
    }
}

#[test]
#[ignore = "needs an audio device"]
fn plays_pauses_and_seeks_in_step_with_the_sound() {
    let d = tempfile::tempdir().unwrap();
    let path = clip(d.path());
    let seen = Arc::new(Mutex::new(vec![]));
    let (to, started) = (seen.clone(), Instant::now());
    let show = move |p: Picture| to.lock().unwrap().push((p.time, second(&p), started.elapsed()));
    let p = Player::open(&path, mp4::open_clip(&path).unwrap(), (320, 320), show).unwrap();
    until("the first picture", || !seen.lock().unwrap().is_empty());
    assert_eq!((p.length(), p.is_playing(), p.position()), (4_000_000, false, 0));

    p.set_gain(0, 1.0);
    let begin = Instant::now();
    p.play();
    std::thread::sleep(Duration::from_millis(1_500));
    p.pause();
    let (real, at) = (begin.elapsed().as_micros() as i64, p.position());
    assert!((real - at).abs() < 200_000, "{real} {at}");
    std::thread::sleep(Duration::from_millis(150));
    let frames = seen.lock().unwrap().len();
    assert!(frames > 70, "only {frames} pictures");
    std::thread::sleep(Duration::from_millis(200));
    assert!(p.position() - at < 50_000 && seen.lock().unwrap().len() <= frames + 1);

    seen.lock().unwrap().clear();
    p.seek(3_200_000);
    until("the picture after a jump", || !seen.lock().unwrap().is_empty());
    assert_eq!(seen.lock().unwrap()[0].1, 3);
    p.play();
    until("the end", || !p.is_playing());
    assert!(p.position() >= 3_990_000);
    // Playing again starts over.
    p.play();
    until("the start", || p.position() > 100_000 && p.position() < 1_500_000);
}

#[test]
#[ignore = "needs a GPU"]
fn encoding_again_keeps_every_picture() {
    let d = tempfile::tempdir().unwrap();
    let path = clip(d.path());
    let c = mp4::open_clip(&path).unwrap();
    let s = VideoSettings { quality: Quality::Featherweight, ..Default::default() };
    let gpu = std::env::var("KEPT_TEST_ADAPTER").ok();
    let (format, video) =
        encode_again(&path, &Again::new(s.clone(), (640, 360), (640, 360)), gpu.as_deref(), |_| true)
            .unwrap()
            .unwrap();
    assert_eq!(video.len(), c.video.len());
    for (a, b) in video.iter().zip(&c.video) {
        assert!((a.pts - b.pts).abs() < 20);
    }
    assert!(video[0].keyframe && video.iter().filter(|p| p.keyframe).count() >= 4);
    let again = d.path().join("again.mp4");
    let c = ClipData { video_format: format, video, ..c };
    mp4::save_clip(&c, &again).unwrap();
    let mut p = Pictures::open(&again, (320, 320), false).unwrap();
    for at in [500_000, 2_500_000, 3_900_000] {
        p.seek(at).unwrap();
        assert_eq!(second(&p.next(at).unwrap().unwrap()), at / 1_000_000);
    }
    assert!(encode_again(&path, &Again::new(s, (640, 360), (640, 360)), gpu.as_deref(), |_| false)
        .unwrap()
        .is_none());
}

#[test]
#[ignore = "needs a GPU"]
fn encoding_again_can_be_smaller_and_only_a_part() {
    let d = tempfile::tempdir().unwrap();
    let path = clip(d.path());
    let c = mp4::open_clip(&path).unwrap();
    let gpu = std::env::var("KEPT_TEST_ADAPTER").ok();
    let s = VideoSettings { fps: 30, ..Default::default() };
    let how = Again {
        rate: Some(400_000),
        part: Some((1_000_000, 3_500_000)),
        ..Again::new(s, (640, 360), (320, 180))
    };
    let (format, video) = encode_again(&path, &how, gpu.as_deref(), |_| true).unwrap().unwrap();
    assert_eq!((format.width, format.height, format.fps), (320, 180, 30));
    assert_eq!(video.len(), 75);
    assert!(video[0].keyframe && video[0].pts.abs() < 20, "{}", video[0].pts);
    assert!(video.windows(2).all(|p| ((p[1].pts - p[0].pts) - 33_333).abs() < 20));
    let again = d.path().join("again.mp4");
    mp4::save_clip(&ClipData { video_format: format, video, end: 2_500_000, ..c }, &again).unwrap();
    let mut p = Pictures::open(&again, (320, 320), false).unwrap();
    // The colours must come through the smaller size unchanged, or the seconds would not match.
    for at in [500_000, 1_500_000, 2_300_000] {
        p.seek(at).unwrap();
        assert_eq!(second(&p.next(at).unwrap().unwrap()), at / 1_000_000 + 1);
    }
}
