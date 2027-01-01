//! Turns encoder output into what MP4 files store, and describes the codec to players.

use crate::types::{VideoCodec, VideoFormat};
use std::io;

/// The units inside Annex B data, without their start codes.
fn nal_units(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = vec![];
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i..i + 3] == [0, 0, 1] {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let ends = starts.iter().skip(1).map(|s| s - 3).chain([data.len()]);
    starts
        .iter()
        .zip(ends)
        .map(|(s, e)| {
            let unit = &data[*s..e];
            // A unit never ends in zero; these belong to the next start code.
            &unit[..unit.iter().rposition(|b| *b != 0).map_or(0, |p| p + 1)]
        })
        .filter(|u| !u.is_empty())
        .collect()
}

fn nal_type(codec: VideoCodec, unit: &[u8]) -> u8 {
    if codec == VideoCodec::H264 {
        unit[0] & 31
    } else {
        (unit[0] >> 1) & 63
    }
}

fn is_parameter_set(codec: VideoCodec, unit: &[u8]) -> bool {
    match codec {
        VideoCodec::H264 => matches!(nal_type(codec, unit), 7 | 8),
        _ => matches!(nal_type(codec, unit), 32..=34),
    }
}

fn is_delimiter(codec: VideoCodec, unit: &[u8]) -> bool {
    nal_type(codec, unit) == if codec == VideoCodec::H264 { 9 } else { 35 }
}

const OBU_SEQUENCE: u8 = 1;
const OBU_DELIMITER: u8 = 2;

/// AV1 units as (type, whole unit, contents).
fn obus(mut data: &[u8]) -> Vec<(u8, &[u8], &[u8])> {
    let mut out = vec![];
    while let Some(&head) = data.first() {
        let mut at = if head & 4 != 0 { 2 } else { 1 };
        let mut size = data.len().saturating_sub(at);
        if head & 2 != 0 {
            size = 0;
            for shift in 0..8 {
                let Some(&b) = data.get(at) else { return out };
                at += 1;
                size |= usize::from(b & 127) << (shift * 7);
                if b & 128 == 0 {
                    break;
                }
            }
        }
        let Some(whole) = data.get(..at + size) else { return out };
        out.push(((head >> 3) & 15, whole, &whole[at..]));
        data = &data[at + size..];
    }
    out
}

/// Splits a stream into frames at its delimiters.
pub fn split_frames(codec: VideoCodec, stream: &[u8]) -> Vec<Vec<u8>> {
    let mut frames: Vec<Vec<u8>> = vec![];
    let mut add = |starts_frame: bool, prefix: &[u8], unit: &[u8]| {
        if starts_frame || frames.is_empty() {
            frames.push(vec![]);
        }
        if let Some(f) = frames.last_mut() {
            f.extend_from_slice(prefix);
            f.extend_from_slice(unit);
        }
    };
    if codec == VideoCodec::Av1 {
        obus(stream).iter().for_each(|(kind, whole, _)| add(*kind == OBU_DELIMITER, &[], whole));
    } else {
        nal_units(stream).iter().for_each(|u| add(is_delimiter(codec, u), &[0, 0, 0, 1], u));
    }
    frames
}

/// Finds the parameter sets in a keyframe, in the form `VideoFormat` holds.
pub fn parameter_sets(codec: VideoCodec, frame: &[u8]) -> Vec<u8> {
    if codec == VideoCodec::Av1 {
        return obus(frame).iter().find(|o| o.0 == OBU_SEQUENCE).map_or(vec![], |o| o.1.to_vec());
    }
    let sets = nal_units(frame).into_iter().filter(|u| is_parameter_set(codec, u));
    sets.flat_map(|u| [&[0, 0, 0, 1], u].concat()).collect()
}

/// Converts one encoded frame into an MP4 sample.
pub fn to_sample(codec: VideoCodec, frame: &[u8]) -> Vec<u8> {
    if codec == VideoCodec::Av1 {
        return obus(frame).iter().filter(|o| o.0 != OBU_DELIMITER).flat_map(|o| o.1).copied().collect();
    }
    let mut out = Vec::with_capacity(frame.len() + 16);
    for u in nal_units(frame) {
        if !is_parameter_set(codec, u) && !is_delimiter(codec, u) {
            out.extend_from_slice(&(u.len() as u32).to_be_bytes());
            out.extend_from_slice(u);
        }
    }
    out
}

fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_string())
}

/// The sample entry type, and the type and contents of its configuration box.
pub fn config_box(f: &VideoFormat) -> io::Result<(&'static [u8; 4], &'static [u8; 4], Vec<u8>)> {
    match f.codec {
        VideoCodec::H264 => Ok((b"avc1", b"avcC", avcc(&f.parameter_sets)?)),
        VideoCodec::Hevc => Ok((b"hvc1", b"hvcC", hvcc(&f.parameter_sets)?)),
        VideoCodec::Av1 => Ok((b"av01", b"av1C", av1c(&f.parameter_sets)?)),
    }
}

/// The reverse of `config_box`: the parameter sets in the form `VideoFormat` holds.
pub fn from_config(codec: VideoCodec, config: &[u8]) -> io::Result<Vec<u8>> {
    let short = || bad("short video configuration");
    if codec == VideoCodec::Av1 {
        return config.get(4..).map(<[u8]>::to_vec).ok_or_else(short);
    }
    let mut out = vec![];
    let mut at = if codec == VideoCodec::H264 { 5 } else { 23 };
    // H.264 has two lists of units. HEVC says how many lists, and marks each with its type.
    let lists = if codec == VideoCodec::H264 { 2 } else { *config.get(22).ok_or_else(short)? };
    for list in 0..lists {
        let count = if codec == VideoCodec::H264 {
            at += 1;
            usize::from(config.get(at - 1).ok_or_else(short)? & if list == 0 { 31 } else { 255 })
        } else {
            at += 3;
            let c = config.get(at - 2..at).ok_or_else(short)?;
            usize::from(u16::from_be_bytes([c[0], c[1]]))
        };
        for _ in 0..count {
            let len = config.get(at..at + 2).ok_or_else(short)?;
            let len = usize::from(u16::from_be_bytes([len[0], len[1]]));
            out.extend([0, 0, 0, 1]);
            out.extend_from_slice(config.get(at + 2..at + 2 + len).ok_or_else(short)?);
            at += 2 + len;
        }
    }
    Ok(out)
}

fn with_length(unit: &[u8]) -> Vec<u8> {
    [&(unit.len() as u16).to_be_bytes(), unit].concat()
}

fn avcc(sets: &[u8]) -> io::Result<Vec<u8>> {
    let units = nal_units(sets);
    let of = |kind| units.iter().filter(move |u| nal_type(VideoCodec::H264, u) == kind).collect::<Vec<_>>();
    let (sps, pps) = (of(7), of(8));
    let first = sps.first().filter(|s| s.len() >= 4).ok_or_else(|| bad("no H.264 SPS"))?;
    let mut out = vec![1, first[1], first[2], first[3], 0xff, 0xe0 | sps.len() as u8];
    sps.iter().for_each(|u| out.extend(with_length(u)));
    out.push(pps.len() as u8);
    pps.iter().for_each(|u| out.extend(with_length(u)));
    if matches!(first[1], 100 | 110 | 122 | 144) {
        // 4:2:0, 8 bits: the only kind our encoders produce.
        out.extend([0xfd, 0xf8, 0xf8, 0]);
    }
    Ok(out)
}

fn hvcc(sets: &[u8]) -> io::Result<Vec<u8>> {
    let units = nal_units(sets);
    let kind = |u: &[u8]| nal_type(VideoCodec::Hevc, u);
    let sps = units.iter().find(|u| kind(u) == 33).ok_or_else(|| bad("no HEVC SPS"))?;
    // Undo the padding that keeps start codes from appearing inside a unit.
    let mut raw: Vec<u8> = vec![];
    for &b in *sps {
        if !(b == 3 && raw.ends_with(&[0, 0])) {
            raw.push(b);
        }
    }
    let profile = raw.get(3..15).ok_or_else(|| bad("short HEVC SPS"))?;
    let layers = ((raw[2] >> 1) & 7) + 1;
    let nested = raw[2] & 1;
    let mut out = vec![1];
    out.extend(profile);
    // No spatial segmentation or parallelism hints, 4:2:0, 8 bits, 4 byte lengths.
    out.extend([0xf0, 0, 0xfc, 0xfd, 0xf8, 0xf8, 0, 0, (layers << 3) | (nested << 2) | 3, 3]);
    for t in 32..=34 {
        let of: Vec<_> = units.iter().filter(|u| kind(u) == t).collect();
        out.push(0x80 | t);
        out.extend((of.len() as u16).to_be_bytes());
        of.iter().for_each(|u| out.extend(with_length(u)));
    }
    Ok(out)
}

struct Bits<'a>(&'a [u8], usize);

impl Bits<'_> {
    fn take(&mut self, n: usize) -> io::Result<u32> {
        let mut v = 0;
        for _ in 0..n {
            let byte = self.0.get(self.1 / 8).ok_or_else(|| bad("short AV1 sequence header"))?;
            v = (v << 1) | u32::from((byte >> (7 - self.1 % 8)) & 1);
            self.1 += 1;
        }
        Ok(v)
    }
}

fn av1c(sequence: &[u8]) -> io::Result<Vec<u8>> {
    let units = obus(sequence);
    let (_, whole, body) =
        units.iter().find(|o| o.0 == OBU_SEQUENCE).ok_or_else(|| bad("no AV1 sequence header"))?;
    let mut b = Bits(body, 0);
    let profile = b.take(3)?;
    b.take(1)?;
    let (mut level, mut tier) = (0, 0);
    if b.take(1)? == 1 {
        level = b.take(5)?;
    } else {
        if b.take(1)? == 1 {
            b.take(32)?;
            b.take(32)?;
            if b.take(1)? == 1 {
                let mut zeros = 0;
                while b.take(1)? == 0 && zeros < 32 {
                    zeros += 1;
                }
                b.take(zeros)?;
            }
            if b.take(1)? == 1 {
                b.take(5 + 32 + 5 + 5)?;
            }
        }
        b.take(1 + 5 + 12)?;
        level = level.max(b.take(5)?);
        if level > 7 {
            tier = b.take(1)?;
        }
    }
    // 8 bits, 4:2:0.
    let mut out = vec![0x81, ((profile << 5) | level) as u8, ((tier << 7) | 0b1100) as u8, 0];
    out.extend_from_slice(whole);
    Ok(out)
}
