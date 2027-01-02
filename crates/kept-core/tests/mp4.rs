//! Checks clips with FFmpeg, because other programs must be able to play them.

use kept_core::buffer::{ClipData, TrackData};
use kept_core::mp4::{self, codec_config};
use kept_core::*;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

const S: Micros = 1_000_000;

fn run(program: &str, args: &[&str]) -> Vec<u8> {
    let out = Command::new(program)
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("these tests need {program} on the path: {e}"));
    assert!(out.status.success(), "{program} {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    assert!(out.stderr.is_empty(), "{program} {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    out.stdout
}

fn ffmpeg(args: &[&str]) -> Vec<u8> {
    run("ffmpeg", &[&["-v", "error", "-y"], args].concat())
}

fn video(dir: &Path, codec: VideoCodec, seconds: i64) -> (VideoFormat, Vec<VideoPacket>) {
    let (enc, ext, params) = match codec {
        VideoCodec::H264 => ("libx264", "h264", ["-x264-params", "bframes=0:keyint=30:scenecut=0:aud=1"]),
        VideoCodec::Hevc => {
            ("libx265", "hevc", ["-x265-params", "bframes=0:keyint=30:scenecut=0:aud=1:log-level=none"])
        }
        VideoCodec::Av1 => ("libsvtav1", "obu", ["-svtav1-params", "keyint=30:pred-struct=1"]),
    };
    let path = dir.join(format!("v.{ext}"));
    let src = format!("testsrc2=size=320x180:rate=30:duration={seconds}");
    let p = path.to_str().unwrap();
    let mut args = vec!["-f", "lavfi", "-i", &src, "-pix_fmt", "yuv420p", "-c:v", enc];
    args.extend(params);
    args.push(p);
    // SVT-AV1 prints a banner that is not an error.
    std::env::set_var("SVT_LOG", "0");
    ffmpeg(&args);
    let stream = std::fs::read(&path).unwrap();
    let frames = codec_config::split_frames(codec, &stream);
    assert_eq!(frames.len() as i64, seconds * 30);
    let sets = codec_config::parameter_sets(codec, &frames[0]);
    let packets = frames
        .iter()
        .enumerate()
        .map(|(n, f)| VideoPacket {
            pts: n as i64 * S / 30,
            duration: S / 30,
            keyframe: n % 30 == 0,
            data: codec_config::to_sample(codec, f).into(),
        })
        .collect();
    (VideoFormat { codec, width: 320, height: 180, fps: 30, parameter_sets: sets }, packets)
}

/// Encodes mono samples and returns raw AAC packets. FFmpeg's encoder delays by 1,024 frames.
fn aac(dir: &Path, name: &str, samples: &[f32]) -> Vec<Vec<u8>> {
    let raw = dir.join(format!("{name}.f32"));
    let out = dir.join(format!("{name}.aac"));
    std::fs::write(&raw, samples.iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<_>>()).unwrap();
    let (raw, out) = (raw.to_str().unwrap(), out.to_str().unwrap());
    ffmpeg(&["-f", "f32le", "-ar", "48000", "-ac", "1", "-i", raw, "-ac", "2", "-c:a", "aac", out]);
    let data = std::fs::read(out).unwrap();
    let mut rest = &data[..];
    let mut packets = vec![];
    while rest.len() >= 7 {
        let len = (usize::from(rest[3] & 3) << 11) | (usize::from(rest[4]) << 3) | usize::from(rest[5] >> 5);
        packets.push(rest[7..len].to_vec());
        rest = &rest[len..];
    }
    packets
}

fn click_at(seconds: f64, length: i64) -> Vec<f32> {
    let mut v = vec![0.0; (length * 48_000) as usize];
    let at = (seconds * 48_000.0) as usize;
    v[at..at + 24].fill(0.9);
    v
}

fn track(
    id: u32,
    kind: SourceKind,
    name: &str,
    packets: &[Vec<u8>],
    skip: std::ops::Range<i64>,
) -> TrackData {
    TrackData {
        source: SourceInfo { id: SourceId(id), kind, name: name.into(), exe: Some(format!("{name}.exe")) },
        packets: packets
            .iter()
            .enumerate()
            .map(|(n, p)| AudioPacket { block: n as i64, data: p.clone().into() })
            .filter(|p| !skip.contains(&p.block))
            .collect(),
    }
}

fn clip(dir: &Path, codec: VideoCodec, from: i64) -> ClipData {
    let (video_format, video) = video(dir, codec, 5);
    let sound = aac(dir, "click", &click_at(3.0, 5));
    let silence = aac(dir, "none", &vec![0.0; 48_000])[5].clone();
    let t = |id, kind, name| track(id, kind, name, &sound, 0..0);
    ClipData {
        video_format,
        audio_format: AudioFormat { asc: vec![0x11, 0x90], priming_frames: 1024, silence: silence.into() },
        video: video.into_iter().filter(|p| p.pts >= from).collect(),
        tracks: vec![
            t(0, SourceKind::Mix, "Mix"),
            t(1, SourceKind::Game, "Dota 2"),
            t(2, SourceKind::VoiceChat, "Discord"),
            t(3, SourceKind::Microphone, "Microphone"),
            t(4, SourceKind::App, "Chrome"),
            t(5, SourceKind::App, "Spotify ünï"),
        ],
        start: from,
        end: 5 * S,
        highlight: None,
    }
}

fn save(dir: &Path, c: &ClipData) -> String {
    let p = dir.join("clip.mp4");
    mp4::save_clip(c, &p).unwrap();
    p.to_str().unwrap().into()
}

fn decode_audio(path: &str, track: usize) -> Vec<f32> {
    let map = format!("0:a:{track}");
    ffmpeg(&["-i", path, "-map", &map, "-ac", "1", "-ar", "48000", "-f", "f32le", "-"])
        .chunks(4)
        .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
        .collect()
}

fn peak(v: &[f32]) -> i64 {
    (0..v.len()).max_by(|a, b| v[*a].abs().total_cmp(&v[*b].abs())).unwrap() as i64
}

#[test]
fn ffprobe_sees_every_track() {
    let dir = TempDir::new().unwrap();
    let path = save(dir.path(), &clip(dir.path(), VideoCodec::H264, 0));
    let json = run("ffprobe", &["-v", "error", "-show_streams", "-show_format", "-of", "json", &path]);
    let v: serde_json::Value = serde_json::from_slice(&json).unwrap();
    let streams = v["streams"].as_array().unwrap();
    assert_eq!(streams[0]["codec_name"], "h264");
    assert_eq!((&streams[0]["width"], &streams[0]["height"]), (&320.into(), &180.into()));
    assert_eq!(streams[0]["avg_frame_rate"], "30/1");
    assert_eq!(streams[0]["color_space"], "bt709");
    let names: Vec<_> =
        streams[1..].iter().map(|s| s["tags"]["handler_name"].as_str().unwrap().to_string()).collect();
    assert_eq!(names, ["Mix", "Dota 2", "Discord", "Microphone", "Chrome", "Spotify ünï"]);
    let on: Vec<_> = streams[1..].iter().map(|s| s["disposition"]["default"].as_i64().unwrap()).collect();
    assert_eq!(on, [1, 0, 0, 0, 0, 0]);
    let length: f64 = v["format"]["duration"].as_str().unwrap().parse().unwrap();
    assert!((length - 5.0).abs() < 0.05, "{length}");
}

#[test]
fn decodes_without_errors() {
    for codec in [VideoCodec::H264, VideoCodec::Hevc, VideoCodec::Av1] {
        let dir = TempDir::new().unwrap();
        let path = save(dir.path(), &clip(dir.path(), codec, 0));
        ffmpeg(&["-i", &path, "-map", "0", "-f", "null", "-"]);
        let args = ["-v", "error", "-select_streams", "v", "-count_frames", "-show_entries"];
        let n = run("ffprobe", &[&args[..], &["stream=nb_read_frames", "-of", "csv=p=0", &path]].concat());
        assert_eq!(String::from_utf8(n).unwrap().trim(), "150", "{codec:?}");
    }
}

#[test]
fn tracks_stay_aligned() {
    // The second clip starts part-way through the recording, not on a block boundary.
    for from in [0, 2 * S] {
        let dir = TempDir::new().unwrap();
        let path = save(dir.path(), &clip(dir.path(), VideoCodec::H264, from));
        let want = (3 * S - from) * 48 / 1000;
        for t in 0..6 {
            let at = peak(&decode_audio(&path, t));
            assert!((at - want).abs() < 100, "track {t} from {from}: {at} instead of {want}");
        }
    }
}

#[test]
fn missing_blocks_become_silence() {
    let dir = TempDir::new().unwrap();
    let mut c = clip(dir.path(), VideoCodec::H264, 0);
    let tone: Vec<f32> = (0..240_000).map(|i| (i as f32 * 0.0576).sin() * 0.5).collect();
    let packets = aac(dir.path(), "tone", &tone);
    c.tracks[1] = track(1, SourceKind::Game, "Dota 2", &packets, 94..188);
    let heard = decode_audio(&save(dir.path(), &c), 1);
    assert!((heard.len() as i64 - 240_000).abs() < 2_048, "{}", heard.len());
    let loud = |r: std::ops::Range<usize>| heard[r].iter().any(|s| s.abs() > 0.3);
    assert!(loud(24_000..72_000));
    assert!(!loud(110_000..180_000));
    assert!(loud(200_000..230_000));
}

/// The quick way to read a clip's length must agree with the thorough one.
fn same_length(path: &Path) {
    let c = mp4::open_clip(path).unwrap();
    let quick = mp4::read_length(path).unwrap();
    assert!(quick > 1_000_000 && (quick - (c.end - c.start)).abs() < 50_000, "{quick}");
}

#[test]
fn sources_round_trip() {
    let dir = TempDir::new().unwrap();
    let c = clip(dir.path(), VideoCodec::H264, 0);
    let path = save(dir.path(), &c);
    let want: Vec<_> = c.tracks.iter().map(|t| t.source.clone()).collect();
    assert_eq!(mp4::read_sources(Path::new(&path)).unwrap(), want);
    same_length(Path::new(&path));
}

#[test]
fn failed_save_leaves_nothing_behind() {
    let dir = TempDir::new().unwrap();
    let mut c = clip(dir.path(), VideoCodec::H264, 0);
    let clips = dir.path().join("clips");
    let file = spill::SpillFile::create(dir.path(), &[vec![0; 10].into()]).unwrap();
    c.video[100].data = PacketData::File { file: file.into(), offset: 0, len: 5_000 };
    assert!(mp4::save_clip(&c, &clips.join("a.mp4")).is_err());
    assert_eq!(std::fs::read_dir(&clips).unwrap().count(), 0);
}

#[test]
fn crash_during_save_is_recovered_when_complete() {
    let dir = TempDir::new().unwrap();
    let path = save(dir.path(), &clip(dir.path(), VideoCodec::H264, 0));
    let whole = std::fs::read(&path).unwrap();
    let clips = dir.path().join("clips");
    std::fs::create_dir(&clips).unwrap();
    std::fs::write(clips.join("done.mp4.partial"), &whole).unwrap();
    std::fs::write(clips.join("cut.mp4.partial"), &whole[..whole.len() - 1]).unwrap();
    // Another clip took this name in the meantime.
    std::fs::write(clips.join("two.mp4"), "other").unwrap();
    std::fs::write(clips.join("two.mp4.partial"), &whole).unwrap();
    let mut found = mp4::recover_partials(&clips).unwrap();
    found.recovered.sort();
    assert_eq!(found.recovered, [clips.join("done.mp4"), clips.join("two (recovered).mp4")]);
    assert_eq!(found.incomplete, [clips.join("cut.mp4.incomplete")]);
    assert_eq!(std::fs::read(clips.join("two.mp4")).unwrap(), b"other");
    // Each file is reported only once.
    let again = mp4::recover_partials(&clips).unwrap();
    assert!(again.recovered.is_empty() && again.incomplete.is_empty());
    assert_eq!(std::fs::read(clips.join("done.mp4")).unwrap(), whole);
}

#[test]
fn existing_clip_is_never_overwritten() {
    let dir = TempDir::new().unwrap();
    let c = clip(dir.path(), VideoCodec::H264, 0);
    let p = dir.path().join("mine.mp4");
    std::fs::write(&p, "keep").unwrap();
    assert!(mp4::save_clip(&c, &p).is_err());
    assert_eq!(std::fs::read(&p).unwrap(), b"keep");
}

#[test]
fn large_file_offsets() {
    let dir = TempDir::new().unwrap();
    let small = clip(dir.path(), VideoCodec::H264, 0);
    let has = |h: &[u8], kind: &[u8]| h.windows(4).any(|w| w == kind);
    let h = mp4::header(&small).unwrap();
    assert!(has(&h, b"stco") && !has(&h, b"co64"));
    // Sizes come from the packet list, so no large file is needed.
    let mut big = small;
    let file = std::sync::Arc::new(spill::SpillFile::create(dir.path(), &[]).unwrap());
    for p in &mut big.video {
        p.data = PacketData::File { file: file.clone(), offset: 0, len: 40_000_000 };
    }
    let h = mp4::header(&big).unwrap();
    assert!(has(&h, b"co64") && !has(&h, b"stco"));
}

fn same(a: &PacketData, b: &PacketData) -> bool {
    a.load().unwrap() == b.load().unwrap()
}

#[test]
fn a_saved_clip_opens_as_it_was() {
    for (codec, from) in [(VideoCodec::H264, 0), (VideoCodec::Hevc, 1_010_000), (VideoCodec::Av1, 0)] {
        let d = TempDir::new().unwrap();
        // Frames before the clip's start would not be in a real clip.
        let mut c = clip(d.path(), codec, 0);
        c.video.retain(|p| p.pts >= from / S * S);
        c.start = c.video[0].pts;
        let path = save(d.path(), &c);
        let back = mp4::open_clip(path.as_ref()).unwrap();
        assert_eq!(back.video_format, c.video_format);
        assert_eq!(back.audio_format.asc, c.audio_format.asc);
        assert_eq!(back.audio_format.priming_frames, 1024);
        assert_eq!(back.video.len(), c.video.len());
        for (a, b) in back.video.iter().zip(&c.video) {
            assert!(a.keyframe == b.keyframe && same(&a.data, &b.data));
            assert!(((a.pts - back.start) - (b.pts - c.start)).abs() < 20, "{} {}", a.pts, b.pts);
        }
        assert_eq!(back.tracks.len(), c.tracks.len());
        assert_eq!(back.tracks[5].source, c.tracks[5].source);
        // Writing it again gives the same file, so nothing is lost by editing.
        let again = d.path().join("again.mp4");
        mp4::save_clip(&back, &again).unwrap();
        assert!(std::fs::read(&again).unwrap() == std::fs::read(&path).unwrap(), "{codec:?}");
    }
}

#[test]
fn trimming_keeps_sound_and_picture_together() {
    let d = TempDir::new().unwrap();
    let path = save(d.path(), &clip(d.path(), VideoCodec::H264, 0));
    let mut c = mp4::open_clip(path.as_ref()).unwrap();
    // Keyframes are one second apart, so the start moves back to 1 s.
    assert_eq!(c.trim(1_700_000, 4_000_000), (1_000_000, 4_000_000));
    let out = d.path().join("short.mp4");
    mp4::save_clip(&c, &out).unwrap();
    let out = out.to_str().unwrap();
    ffmpeg(&["-xerror", "-i", out, "-map", "0", "-f", "null", "-"]);
    let frames = run(
        "ffprobe",
        &[
            "-v",
            "error",
            "-count_frames",
            "-select_streams",
            "v",
            "-show_entries",
            "stream=nb_read_frames",
            "-of",
            "csv=p=0",
            out,
        ],
    );
    assert_eq!(String::from_utf8(frames).unwrap().trim(), "90");
    for t in [0, 2] {
        // The click was at 3 s, so it is now at 2 s.
        assert!((peak(&decode_audio(out, t)) - 96_000).abs() < 48, "{}", peak(&decode_audio(out, t)));
    }
}

#[test]
fn trimming_to_nothing_keeps_at_least_one_keyframe() {
    let d = TempDir::new().unwrap();
    let mut c = clip(d.path(), VideoCodec::H264, 0);
    c.trim(9 * S, 9 * S);
    assert!(!c.video.is_empty() && c.video[0].keyframe);
}

#[test]
fn files_that_are_not_clips_are_refused() {
    let d = TempDir::new().unwrap();
    let path = save(d.path(), &clip(d.path(), VideoCodec::H264, 0));
    let whole = std::fs::read(&path).unwrap();
    let bad = d.path().join("bad.mp4");
    for len in [0, 7, 40, 900, 5_000, whole.len() / 2, whole.len() - 1] {
        std::fs::write(&bad, &whole[..len]).unwrap();
        assert!(mp4::open_clip(&bad).is_err(), "{len}");
    }
    // Damaged numbers must give an error, not a crash or a huge allocation.
    let header = whole.len().min(20_000);
    for at in (30..header).step_by(37) {
        let mut b = whole.clone();
        b[at..at + 4].fill(0xff);
        std::fs::write(&bad, &b).unwrap();
        let _ = mp4::open_clip(&bad);
    }
    let other = d.path().join("other.mp4");
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=d=1", other.to_str().unwrap()]);
    assert!(mp4::open_clip(&other).is_err());
}

#[test]
fn replacing_a_clip_is_all_or_nothing() {
    let d = TempDir::new().unwrap();
    let path = save(d.path(), &clip(d.path(), VideoCodec::H264, 0));
    let before = std::fs::read(&path).unwrap();
    let mut c = mp4::open_clip(path.as_ref()).unwrap();
    let good = c.video.clone();
    c.video.clear();
    assert!(mp4::replace_clip(&c, path.as_ref()).is_err());
    assert!(std::fs::read(&path).unwrap() == before);
    c.video = good[..60].to_vec();
    mp4::replace_clip(&c, path.as_ref()).unwrap();
    assert_eq!(mp4::open_clip(path.as_ref()).unwrap().video.len(), 60);
    assert_eq!(
        std::fs::read_dir(d.path())
            .unwrap()
            .filter(|e| e.as_ref().unwrap().path().to_string_lossy().contains("clip.mp4."))
            .count(),
        0
    );
}

/// Plays a clip into a long recording the way it would arrive: sound later than pictures.
fn record(c: &ClipData, path: &Path, until: Micros) -> mp4::LongFile {
    let sources: Vec<_> = c.tracks.iter().map(|t| t.source.clone()).collect();
    // One app starts only later.
    let (late, first) = sources.split_last().unwrap();
    // This one is never heard.
    let quiet = SourceInfo { id: SourceId(99), kind: SourceKind::App, name: "Quiet".into(), exe: None };
    let first = [first, &[quiet]].concat();
    let mut long =
        mp4::LongFile::create(path, c.video_format.clone(), c.audio_format.clone(), &first).unwrap();
    for (n, p) in c.video.iter().filter(|p| p.pts < until).enumerate() {
        if n == 75 {
            long.add_source(late);
        }
        long.video(p.clone());
        for t in &c.tracks {
            let due = |a: &&AudioPacket| {
                let at = block_to_micros(a.block) + 400_000;
                (p.pts..p.pts + p.duration).contains(&at)
            };
            t.packets.iter().filter(due).for_each(|a| long.audio(t.source.id, a.clone()));
        }
        long.advance(p.pts).unwrap();
    }
    long
}

#[test]
fn a_long_recording_is_a_clip_like_any_other() {
    let dir = TempDir::new().unwrap();
    let c = clip(dir.path(), VideoCodec::H264, 0);
    let path = dir.path().join("long.mp4");
    let mut long = record(&c, &path, 5 * S);
    // Sound that was still on its way.
    for t in &c.tracks {
        for a in t.packets.iter().filter(|a| block_to_micros(a.block) + 400_000 >= 5 * S - S / 30) {
            long.audio(t.source.id, a.clone());
        }
    }
    assert_eq!(long.finish().unwrap(), path);
    assert!(std::fs::read_dir(dir.path()).unwrap().all(|e| {
        let name = e.unwrap().file_name().into_string().unwrap();
        !name.contains("partial")
    }));
    let opened = mp4::open_clip(&path).unwrap();
    assert_eq!(opened.video.len(), c.video.len());
    assert!(opened
        .video
        .iter()
        .zip(&c.video)
        .all(|(a, b)| same(&a.data, &b.data) && (a.pts - b.pts).abs() < 20));
    let names = |c: &ClipData| c.tracks.iter().map(|t| t.source.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&opened), names(&c));
    ffmpeg(&["-i", path.to_str().unwrap(), "-map", "0", "-f", "null", "-"]);
    for track in 0..6 {
        // A track that started late is silent before, and in step after.
        let at = peak(&decode_audio(path.to_str().unwrap(), track));
        assert!((at - 3 * 48_000).abs() < 100, "track {track}: {at}");
    }
}

#[test]
fn a_crash_loses_only_the_end_of_a_long_recording() {
    let dir = TempDir::new().unwrap();
    let c = clip(dir.path(), VideoCodec::H264, 0);
    let clips = dir.path().join("clips");
    std::fs::create_dir(&clips).unwrap();
    let path = clips.join("long.mp4");
    let mut long = record(&c, &path, 4 * S);
    long.checkpoint().unwrap();
    // What came after it is cut off, as in a power cut.
    c.video.iter().filter(|p| p.pts >= 4 * S).for_each(|p| long.video(p.clone()));
    std::mem::forget(long);
    let found = mp4::recover_partials(&clips).unwrap();
    assert_eq!((found.recovered, found.incomplete.len()), (vec![path.clone()], 0));
    let length = mp4::open_clip(&path).unwrap().video.len();
    assert!((30..=120).contains(&length), "{length}");
    ffmpeg(&["-i", path.to_str().unwrap(), "-map", "0", "-f", "null", "-"]);
    assert_eq!(std::fs::read_dir(&clips).unwrap().count(), 1);
}

#[test]
fn the_reason_for_a_clip_stays_with_it() {
    use kept_core::highlights::{Highlight, Play};
    let dir = TempDir::new().unwrap();
    let mut c = clip(dir.path(), VideoCodec::H264, 0);
    let path = save(dir.path(), &c);
    assert_eq!(mp4::read_highlight(Path::new(&path)).unwrap(), None);
    std::fs::remove_file(&path).unwrap();
    c.highlight = Some(Highlight { play: Play::Goal, count: 2 });
    let path = save(dir.path(), &c);
    let path = Path::new(&path);
    assert_eq!(mp4::read_highlight(path).unwrap(), c.highlight);
    assert_eq!(mp4::read_sources(path).unwrap().len(), c.tracks.len());
    // Writing it again keeps the reason, and the picture is where the file says.
    let again = mp4::open_clip(path).unwrap();
    mp4::replace_clip(&again, path).unwrap();
    assert_eq!(mp4::read_highlight(path).unwrap(), c.highlight);
    assert_eq!(mp4::open_clip(path).unwrap().video[3].data.load().unwrap(), c.video[3].data.load().unwrap());
}
