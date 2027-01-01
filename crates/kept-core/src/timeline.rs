//! Puts every audio source on the same grid of blocks, which keeps tracks aligned.

use crate::types::*;

#[derive(Debug, Clone)]
pub struct Block {
    pub index: i64,
    /// Interleaved stereo.
    pub samples: Box<[f32]>,
    pub silent: bool,
}

const SILENCE: f32 = 0.000_1;
/// Timing errors above this (10 ms) are corrected gradually.
const TOLERANCE: f64 = 480.0;
/// Errors above this (200 ms) mean the source stopped and started again.
const GAP: i64 = 9_600;
/// While correcting, one frame in this many is repeated or dropped.
const CORRECT_EVERY: usize = 480;

pub struct SourceTimeline {
    /// The block being filled, and its samples so far.
    index: i64,
    samples: Vec<f32>,
    running: bool,
    /// Average timing error in frames. Positive when we are behind the clock.
    error: f64,
    correcting: bool,
}

impl Default for SourceTimeline {
    fn default() -> Self {
        Self::new()
    }
}

impl SourceTimeline {
    pub fn new() -> Self {
        Self { index: i64::MIN, samples: Vec::new(), running: false, error: 0.0, correcting: false }
    }

    fn position(&self) -> i64 {
        self.index * BLOCK_FRAMES as i64 + (self.samples.len() / CHANNELS) as i64
    }

    /// Adds samples whose first frame was heard at `pts`.
    pub fn push(&mut self, pts: Micros, interleaved: &[f32], out: &mut Vec<Block>) {
        let frames = interleaved.len() / CHANNELS;
        if frames == 0 {
            return;
        }
        let target = (pts * i64::from(SAMPLE_RATE) + 500_000).div_euclid(1_000_000);
        if self.running && (target - self.position()).abs() > GAP {
            self.finish_block(out);
        }
        if !self.running {
            return self.start(target, interleaved, out);
        }
        let error = (target - self.position()) as f64;
        self.error += (error - self.error) * (frames as f64 / f64::from(SAMPLE_RATE)).min(1.0);
        if self.error.abs() > TOLERANCE {
            self.correcting = true;
        } else if self.error.abs() < TOLERANCE / 10.0 {
            self.correcting = false;
        }
        if !self.correcting {
            return self.append(interleaved, out);
        }
        let behind = self.error > 0.0;
        for part in interleaved.chunks(CORRECT_EVERY * CHANNELS) {
            if behind {
                self.append(part, out);
                self.append(&part[part.len() - CHANNELS..], out);
                self.error -= 1.0;
            } else {
                self.append(&part[..part.len() - CHANNELS], out);
                self.error += 1.0;
            }
        }
    }

    /// Finishes a block whose source has gone quiet, so others need not wait for it.
    pub fn advance_to(&mut self, now: Micros, out: &mut Vec<Block>) {
        if self.running && now >= block_to_micros(self.index + 1) + 200_000 {
            self.finish_block(out);
        }
    }

    fn start(&mut self, target: i64, samples: &[f32], out: &mut Vec<Block>) {
        // Blocks already sent out cannot be changed.
        let earliest = if self.index == i64::MIN { i64::MIN } else { self.index * BLOCK_FRAMES as i64 };
        let skip = earliest.saturating_sub(target).max(0) as usize;
        if skip * CHANNELS >= samples.len() {
            return;
        }
        let target = target + skip as i64;
        self.index = target.div_euclid(BLOCK_FRAMES as i64);
        self.samples = vec![0.0; target.rem_euclid(BLOCK_FRAMES as i64) as usize * CHANNELS];
        self.running = true;
        self.error = 0.0;
        self.correcting = false;
        self.append(&samples[skip * CHANNELS..], out);
    }

    fn append(&mut self, mut samples: &[f32], out: &mut Vec<Block>) {
        const FULL: usize = BLOCK_FRAMES * CHANNELS;
        while !samples.is_empty() {
            let n = samples.len().min(FULL - self.samples.len());
            self.samples.extend_from_slice(&samples[..n]);
            samples = &samples[n..];
            if self.samples.len() == FULL {
                self.emit(out);
            }
        }
    }

    fn emit(&mut self, out: &mut Vec<Block>) {
        let next = Vec::with_capacity(BLOCK_FRAMES * CHANNELS);
        let samples = std::mem::replace(&mut self.samples, next).into_boxed_slice();
        let silent = samples.iter().all(|s| s.abs() < SILENCE);
        out.push(Block { index: self.index, samples, silent });
        self.index += 1;
    }

    fn finish_block(&mut self, out: &mut Vec<Block>) {
        if !self.samples.is_empty() {
            self.samples.resize(BLOCK_FRAMES * CHANNELS, 0.0);
            self.emit(out);
        }
        self.running = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Micros = 1_000_000;

    fn at(frame: i64) -> Micros {
        frame * S / 48_000
    }

    /// Finds the loudest frame, as an absolute frame number.
    fn peak(blocks: &[Block]) -> i64 {
        let mut best = (0.0f32, 0);
        for b in blocks {
            for (i, f) in b.samples.chunks(2).enumerate() {
                if f[0].abs() > best.0 {
                    best = (f[0].abs(), b.index * 1024 + i as i64);
                }
            }
        }
        best.1
    }

    #[test]
    fn irregular_chunks_make_whole_blocks() {
        let mut t = SourceTimeline::new();
        let mut out = vec![];
        let all: Vec<f32> = (0..48_000 * 2).map(|i| i as f32 / 96_000.0).collect();
        for (n, c) in all.chunks(960).enumerate() {
            t.push(at(n as i64 * 480), c, &mut out);
        }
        assert_eq!(out.len(), 46);
        for (n, b) in out.iter().enumerate() {
            assert_eq!(b.index, n as i64);
            assert_eq!(&b.samples[..], &all[n * 2048..(n + 1) * 2048]);
        }
    }

    #[test]
    fn late_source_starts_on_shared_grid() {
        let mut t = SourceTimeline::new();
        let mut out = vec![];
        t.push(5 * S, &[0.5; 4096], &mut out);
        let first = micros_to_block(5 * S);
        assert_eq!(out[0].index, first);
        let lead = (240_000 - first * 1024) as usize;
        assert!(out[0].samples[..lead * 2].iter().all(|s| *s == 0.0));
        assert!(out[0].samples[lead * 2..].iter().all(|s| *s == 0.5));
    }

    #[test]
    fn small_jitter_is_ignored() {
        let mut t = SourceTimeline::new();
        let mut out = vec![];
        let all: Vec<f32> = (0..480_000 * 2).map(|i| (i % 1000) as f32 / 1000.0).collect();
        for (n, c) in all.chunks(960).enumerate() {
            let jitter = if n == 0 { 0 } else { [5_000, -5_000, 2_000, -2_000][n % 4] };
            t.push(at(n as i64 * 480) + jitter, c, &mut out);
        }
        for (n, b) in out.iter().enumerate() {
            assert_eq!(&b.samples[..], &all[n * 2048..(n + 1) * 2048], "block {n}");
        }
    }

    #[test]
    fn clock_drift_is_corrected() {
        for direction in [1.0001f64, 0.9999] {
            let mut t = SourceTimeline::new();
            let mut out = vec![];
            let chunk = [0.0f32; 960];
            let last = 2 * 3600 * 100;
            // The device delivers 480 frames in slightly more or less than 10 ms.
            let when = |n: i64| (n as f64 * 10_000.0 * direction) as Micros;
            for n in 0..last {
                out.clear();
                t.push(when(n), &chunk, &mut out);
            }
            let mut click = chunk;
            click[0] = 1.0;
            t.push(when(last), &click, &mut out);
            t.advance_to(when(last) + S, &mut out);
            let error = peak(&out) - when(last) * 48 / 1000;
            assert!(error.abs() < 960, "{error} frames off");
        }
    }

    #[test]
    fn long_gap_emits_nothing() {
        let mut t = SourceTimeline::new();
        let mut out = vec![];
        t.push(0, &[0.5; 960], &mut out);
        let night = 8 * 3600 * S;
        t.push(night, &[0.5; 4096], &mut out);
        assert!(out.len() <= 4, "{}", out.len());
        assert_eq!(out[0].index, 0);
        assert_eq!(out[1].index, micros_to_block(night));
    }

    #[test]
    fn stalled_source_finishes_its_block() {
        let mut t = SourceTimeline::new();
        let mut out = vec![];
        t.push(0, &[0.5; 960], &mut out);
        t.advance_to(100_000, &mut out);
        assert!(out.is_empty());
        t.advance_to(300_000, &mut out);
        assert_eq!(out.len(), 1);
        // Late samples for a finished block must not repeat its index.
        t.push(10_000, &[0.5; 4096], &mut out);
        t.advance_to(S, &mut out);
        let indexes: Vec<_> = out.iter().map(|b| b.index).collect();
        assert_eq!(indexes, [0, 1, 2]);
    }

    #[test]
    fn silence_threshold() {
        let mut t = SourceTimeline::new();
        let mut out = vec![];
        t.push(0, &[0.000_09; 2048], &mut out);
        t.push(at(1024), &[0.000_2; 2048], &mut out);
        assert!(out[0].silent);
        assert!(!out[1].silent);
    }
}
