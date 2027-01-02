//! Checks edited clips with FFmpeg, as another program would hear them.

use kept_core::buffer::{ClipData, TrackData};
use kept_core::timeline::SourceTimeline;
use kept_core::*;
use kept_library::choices::{recorded, Sound};
use kept_library::edit::*;
use kept_platform::new_aac_encoder;
use std::f32::consts::TAU;
use std::process::Command;

const S: Micros = 1_000_000;

/// Four seconds: a tone for each app, and a click at 3 s in the game's track.
fn clip() -> ClipData {
    let mut format = None;
    let tones = [
        (SourceKind::Mix, 0.0),
        (SourceKind::Game, 440.0),
        (SourceKind::VoiceChat, 1_000.0),
        (SourceKind::App, 3_000.0),
    ];
    let tracks = (0..)
        .zip(tones)
        .map(|(id, (kind, hz))| {
            let mut e = new_aac_encoder(160_000).unwrap();
            let mut samples: Vec<f32> = (0..48_000 * 4 * 2)
                .map(|i| ((i / 2) as f32 * hz / 48_000.0 % 1.0 * TAU).sin() * 0.1)
                .collect();
            if kind == SourceKind::Game {
                samples[3 * 96_000..3 * 96_000 + 48].fill(0.9);
            }
            let mut blocks = vec![];
            SourceTimeline::new().push(0, &samples, &mut blocks);
            format.get_or_insert(e.format().clone());
            let source = SourceInfo { id: SourceId(id), kind, name: format!("{kind:?}"), exe: None };
            TrackData { source, packets: blocks.iter().flat_map(|b| e.encode(b).unwrap()).collect() }
        })
        .collect();
    let frame = |n: i64| VideoPacket {
        pts: n * S / 10,
        duration: S / 10,
        keyframe: n % 10 == 0,
        data: vec![0; 8].into(),
    };
    ClipData {
        highlight: None,
        video_format: VideoFormat {
            codec: VideoCodec::H264,
            width: 64,
            height: 64,
            fps: 10,
            parameter_sets: vec![0, 0, 1, 0x67, 66, 0, 10, 0xf8, 0x41, 0xa2, 0, 0, 1, 0x68, 0xce, 0x38, 0x80],
        },
        audio_format: format.unwrap(),
        video: (0..40).map(frame).collect(),
        tracks,
        start: 0,
        end: 4 * S,
    }
}

fn hear(c: &ClipData, track: usize) -> Vec<f32> {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("a.mp4");
    mp4::save_clip(c, &p).unwrap();
    let map = format!("0:a:{track}");
    let args = ["-v", "quiet", "-i", p.to_str().unwrap(), "-map", &map, "-f", "f32le", "-"];
    let out = Command::new("ffmpeg").args(args).output().expect("these tests need FFmpeg");
    out.stdout.as_chunks::<8>().0.iter().map(|b| f32::from_le_bytes(b[..4].try_into().unwrap())).collect()
}

fn level(v: &[f32], hz: f32) -> f32 {
    let part = &v[24_000..72_000];
    let (mut a, mut b) = (0.0, 0.0);
    for (i, s) in part.iter().enumerate() {
        let w = (i as f32 * hz / 48_000.0 % 1.0) * TAU;
        a += s * w.sin();
        b += s * w.cos();
    }
    (a * a + b * b).sqrt() * 2.0 / part.len() as f32
}

fn mixed(c: &ClipData, s: &[Sound]) -> ClipData {
    let mut c = c.clone();
    c.tracks[0] = remix(&c, s, |_| true).unwrap().unwrap();
    c
}

#[test]
fn only_the_chosen_apps_are_heard() {
    let c = clip();
    let on = |on, volume| Sound { on, volume };
    let m = mixed(&c, &[on(true, 100), on(false, 100), on(true, 50)]);
    let v = hear(&m, 0);
    assert!((level(&v, 440.0) - 0.1).abs() < 0.01, "{}", level(&v, 440.0));
    assert!(level(&v, 1_000.0) < 0.001, "{}", level(&v, 1_000.0));
    assert!((level(&v, 3_000.0) - 0.05).abs() < 0.005, "{}", level(&v, 3_000.0));
    // The muted app is still in the clip, and can come back.
    assert!((level(&hear(&m, 2), 1_000.0) - 0.1).abs() < 0.01);
    let back = hear(&mixed(&m, &recorded(&apps(&m))), 0);
    assert!((level(&back, 1_000.0) - 0.1).abs() < 0.01);
    assert!(level(&back, 3_000.0) < 0.001);
}

#[test]
fn a_new_mix_stays_in_time() {
    let c = clip();
    let peak = |v: &[f32]| (0..v.len()).max_by(|a, b| v[*a].abs().total_cmp(&v[*b].abs())).unwrap() as i64;
    let game = [Sound { on: true, volume: 100 }; 3];
    let once = mixed(&c, &game);
    assert!((peak(&hear(&once, 0)) - 144_000).abs() < 64, "{}", peak(&hear(&once, 0)));
    // Many edits in a row must not add up to a delay.
    let again = mixed(&mixed(&once, &game), &game);
    assert!((peak(&hear(&again, 0)) - 144_000).abs() < 64);
    let short = for_sharing(again.clone(), again.tracks[0].clone(), Some((S + S / 2, 4 * S)));
    assert!((peak(&hear(&short, 0)) - 96_000).abs() < 64, "{}", peak(&hear(&short, 0)));
}

#[test]
fn a_new_clip_keeps_every_app() {
    let c = clip();
    let game =
        [Sound { on: true, volume: 100 }, Sound { on: false, volume: 100 }, Sound { on: false, volume: 100 }];
    let mix = remix(&c, &game, |_| true).unwrap().unwrap();
    let new = as_new(c, mix, Some((S, 3 * S)));
    assert_eq!((new.end - new.start, new.tracks.len()), (2 * S, 4));
    assert!(level(&hear(&new, 0), 1_000.0) < 0.001);
    assert!((level(&hear(&new, 2), 1_000.0) - 0.1).abs() < 0.01);
}

#[test]
fn a_shared_clip_holds_nothing_that_was_muted() {
    let c = clip();
    let mix = remix(
        &c,
        &[
            Sound { on: true, volume: 100 },
            Sound { on: false, volume: 100 },
            Sound { on: false, volume: 100 },
        ],
        |_| true,
    );
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("a.mp4");
    mp4::save_clip(&for_sharing(c, mix.unwrap().unwrap(), None), &p).unwrap();
    assert_eq!(mp4::open_clip(&p).unwrap().tracks.len(), 1);
    let text = String::from_utf8_lossy(&std::fs::read(&p).unwrap()).into_owned();
    assert!(!text.contains("VoiceChat") && !text.contains("App"));
}

#[test]
fn everything_muted_is_silent_and_work_can_be_stopped() {
    let c = clip();
    let none = [Sound { on: false, volume: 100 }; 3];
    assert!(hear(&mixed(&c, &none), 0).iter().all(|s| s.abs() < 0.001));
    assert!(remix(&c, &none, |_| false).unwrap().is_none());
}

#[test]
fn peaks_show_where_the_sound_is() {
    let c = clip();
    let p = peaks(&c, 1, 40, || true).unwrap().unwrap();
    assert_eq!(p.len(), 40);
    assert!((0.08..0.13).contains(&p[10]), "{}", p[10]);
    // The click is at 3 s of 4.
    let loudest = (0..40).max_by(|a, b| p[*a].total_cmp(&p[*b])).unwrap();
    assert!((29..=31).contains(&loudest), "{loudest}");
    let silent = peaks(&c, 0, 40, || true).unwrap().unwrap();
    assert!(silent.iter().all(|v| *v < 0.001));
    assert!(peaks(&c, 1, 40, || false).unwrap().is_none());
}
