//! Makes a real clip smaller, and checks that nothing is lost on the way.

use kept_core::buffer::{ClipData, TrackData};
use kept_core::mp4::{self, codec_config};
use kept_core::settings::Quality;
use kept_core::*;
use kept_library::edit::{fit_into, make_smaller, upright, Fitted, Smaller};
use kept_platform::{new_aac_encoder, PlatformError, Shape};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Two seconds of moving picture, in far more bytes than it needs.
fn clip(dir: &Path) -> PathBuf {
    clip_of(dir, "testsrc2=s=640x360:r=30:d=2,format=yuv420p")
}

fn clip_of(dir: &Path, src: &str) -> PathBuf {
    let raw = dir.join("v.h264");
    let x264 = ["-c:v", "libx264", "-qp", "4", "-x264-params", "bframes=0:keyint=30:scenecut=0:aud=1"];
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", src])
        .args(x264)
        .arg(&raw)
        .output()
        .expect("these tests need FFmpeg");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let frames = codec_config::split_frames(VideoCodec::H264, &std::fs::read(&raw).unwrap());
    std::fs::remove_file(raw).unwrap();
    let e = new_aac_encoder(160_000).unwrap();
    let quiet = e.format().silence.clone();
    let packet = |block| AudioPacket { block, data: PacketData::Memory(quiet.clone()) };
    let source = SourceInfo { id: SourceId(0), kind: SourceKind::Mix, name: "Mix".into(), exe: None };
    let c = ClipData {
        highlight: None,
        video_format: VideoFormat {
            codec: VideoCodec::H264,
            width: 640,
            height: 360,
            fps: 30,
            parameter_sets: codec_config::parameter_sets(VideoCodec::H264, &frames[0]),
        },
        audio_format: e.format().clone(),
        video: (0..)
            .zip(&frames)
            .map(|(n, f)| VideoPacket {
                pts: n * 1_000_000 / 30,
                duration: 33_333,
                keyframe: n % 30 == 0,
                data: codec_config::to_sample(VideoCodec::H264, f).into(),
            })
            .collect(),
        tracks: vec![TrackData { source, packets: (0..95).map(packet).collect() }],
        start: 0,
        end: 2_000_000,
    };
    let path = dir.join("clip.mp4");
    mp4::save_clip(&c, &path).unwrap();
    path
}

fn files(d: &Path) -> Vec<String> {
    let mut v: Vec<_> =
        std::fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    v.sort();
    v
}

#[test]
#[ignore = "needs a GPU"]
fn a_clip_gets_smaller_and_the_original_is_kept_until_then() {
    let d = tempfile::tempdir().unwrap();
    let path = clip(d.path());
    let before = std::fs::read(&path).unwrap();
    let keep = |_: &Path| Err(PlatformError::Os("no bin".into()));

    // Stopped, or without a bin for the original: nothing changes.
    assert_eq!(make_smaller(&path, Quality::SweetSpot, keep, |_| false).unwrap(), Smaller::Stopped);
    assert!(make_smaller(&path, Quality::SweetSpot, keep, |_| true).is_err());
    assert_eq!((std::fs::read(&path).unwrap() == before, files(d.path())), (true, vec!["clip.mp4".into()]));

    let old = d.path().join("old");
    let bin = |p: &Path| std::fs::rename(p, &old).map_err(|e| PlatformError::Os(e.to_string()));
    let mut reached = 0.0;
    let done = make_smaller(&path, Quality::Featherweight, bin, |p| {
        reached = p;
        true
    });
    let Smaller::Done(was, is) = done.unwrap() else { panic!("not smaller") };
    assert!(is < was / 2 && is == path.metadata().unwrap().len(), "{was} {is}");
    assert!(reached > 0.9, "{reached}");
    assert!(std::fs::read(&old).unwrap() == before);
    let c = mp4::open_clip(&path).unwrap();
    assert_eq!((c.video.len(), c.tracks.len(), c.video_format.width), (60, 1, 640));
    assert!((c.end - 2_000_000).abs() < 1_000);

    // Again, there is little left to gain.
    assert_eq!(make_smaller(&path, Quality::NoLimits, keep, |_| true).unwrap(), Smaller::NoGain);
    assert_eq!(files(d.path()), ["clip.mp4", "old"]);
}

#[test]
#[ignore = "needs a GPU"]
fn a_copy_always_fits_the_limit() {
    let d = tempfile::tempdir().unwrap();
    // Noise is the worst that an encoder can get.
    let path = clip_of(d.path(), "testsrc2=s=640x360:r=30:d=2,noise=alls=60:allf=t,format=yuv420p");
    let before = std::fs::read(&path).unwrap();
    let to = d.path().join("copy.mp4");
    for limit in [1_500_000, 400_000, 150_000] {
        assert!(before.len() as u64 > limit, "{}", before.len());
        let Fitted::Done(size) = fit_into(&path, &[], None, limit, &to, |_| true).unwrap() else { panic!() };
        assert!(size <= limit && size == to.metadata().unwrap().len(), "{size} of {limit}");
        let c = mp4::open_clip(&to).unwrap();
        assert!((c.end - c.start - 2_000_000).abs() < 50_000 && c.tracks.len() == 1);
    }
    // Only a part, which then starts at zero.
    let Fitted::Done(_) = fit_into(&path, &[], Some((1_000_000, 2_000_000)), 300_000, &to, |_| true).unwrap()
    else {
        panic!()
    };
    let c = mp4::open_clip(&to).unwrap();
    assert!((c.end - c.start - 1_000_000).abs() < 50_000);
    // Already small enough: the picture is not touched.
    let Fitted::Done(_) = fit_into(&path, &[], None, 1 << 30, &to, |_| true).unwrap() else { panic!() };
    let (a, b) = (mp4::open_clip(&path).unwrap(), mp4::open_clip(&to).unwrap());
    assert_eq!(a.video[7].data.load().unwrap(), b.video[7].data.load().unwrap());
    // Too little room, or stopped: no copy, and nothing left behind.
    std::fs::remove_file(&to).unwrap();
    assert_eq!(fit_into(&path, &[], None, 20_000, &to, |_| true).unwrap(), Fitted::TooLong);
    assert_eq!(fit_into(&path, &[], None, 400_000, &to, |_| false).unwrap(), Fitted::Stopped);
    assert_eq!(files(d.path()), ["clip.mp4"]);
    assert!(std::fs::read(&path).unwrap() == before);
}

#[test]
fn a_long_clip_that_already_fits_is_not_refused() {
    let d = tempfile::tempdir().unwrap();
    let path = clip_of(d.path(), "color=black:s=640x360:r=30:d=2,format=yuv420p");
    let to = d.path().join("copy.mp4");
    // Too few bytes for a new picture, and still enough for the one it has.
    let Fitted::Done(size) = fit_into(&path, &[], None, 60_000, &to, |_| true).unwrap() else { panic!() };
    assert!(size <= 60_000, "{size}");
}

/// How bright a small part of the first picture is, from 0 to 255.
fn light(file: &Path, x: u32, y: u32) -> u8 {
    let crop = format!("crop=8:8:{x}:{y},scale=1:1:flags=area,format=gray");
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(file)
        .args(["-vf", &crop, "-frames:v", "1", "-f", "rawvideo", "-"])
        .output()
        .unwrap();
    out.stdout[0]
}

#[test]
#[ignore = "needs a GPU"]
fn an_upright_copy_fills_a_phone() {
    let d = tempfile::tempdir().unwrap();
    // White in the middle, grey at the sides.
    let path = clip_of(
        d.path(),
        "color=0x606060:s=640x360:r=30:d=2,drawbox=x=220:y=0:w=200:h=360:color=white:t=fill,format=yuv420p",
    );
    let to = d.path().join("up.mp4");
    let make = |shape, part| {
        let _ = std::fs::remove_file(&to);
        upright(&path, &[], part, shape, 250_000_000, &to, |_| true).unwrap()
    };
    let Fitted::Done(_) = make(Shape::Whole, Some((1_000_000, 2_000_000))) else { panic!() };
    let c = mp4::open_clip(&to).unwrap();
    assert_eq!((c.video_format.width, c.video_format.height, c.tracks.len()), (1080, 1920, 1));
    assert!((c.end - c.start - 1_000_000).abs() < 50_000);
    // All of it is there, sides too, and there is light above and below instead of black.
    let (side, middle, above) = (light(&to, 40, 950), light(&to, 540, 950), light(&to, 540, 200));
    assert!((70..130).contains(&side) && middle > 220 && above > 150, "{side} {middle} {above}");

    let Fitted::Done(_) = make(Shape::Fill, None) else { panic!() };
    for (x, y) in [(20, 20), (1050, 1900), (540, 950)] {
        assert!(light(&to, x, y) > 220, "{x} {y}");
    }
    std::fs::remove_file(&to).unwrap();
    assert_eq!(upright(&path, &[], None, Shape::Fill, 1_000, &to, |_| true).unwrap(), Fitted::TooLong);
    assert_eq!(upright(&path, &[], None, Shape::Fill, 1 << 28, &to, |_| false).unwrap(), Fitted::Stopped);
    assert_eq!(files(d.path()), ["clip.mp4"]);
}
