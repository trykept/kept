//! Makes a real clip smaller, and checks that nothing is lost on the way.

use kept_core::buffer::{ClipData, TrackData};
use kept_core::mp4::{self, codec_config};
use kept_core::settings::Quality;
use kept_core::*;
use kept_library::edit::{make_smaller, Smaller};
use kept_platform::{new_aac_encoder, PlatformError};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Two seconds of moving picture, in far more bytes than it needs.
fn clip(dir: &Path) -> PathBuf {
    let raw = dir.join("v.h264");
    let src = "testsrc2=s=640x360:r=30:d=2,format=yuv420p";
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
