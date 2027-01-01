//! Mixes sources into the clip's first track while recording.

use crate::timeline::Block;
use crate::types::*;
use std::collections::{BTreeMap, HashMap};

/// Gaps longer than this (about 10 seconds) are skipped rather than filled.
const MAX_FILL: i64 = 470;

#[derive(Default)]
pub struct Mixer {
    sources: HashMap<SourceId, f32>,
    pending: BTreeMap<i64, Box<[f32]>>,
    next: i64,
}

/// Whether a new clip's mix includes this kind of source.
pub fn default_in_mix(kind: SourceKind) -> bool {
    matches!(kind, SourceKind::Game | SourceKind::VoiceChat | SourceKind::Microphone)
}

impl Mixer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_source(&mut self, id: SourceId, in_mix: bool, gain: f32) {
        if in_mix {
            self.sources.insert(id, gain);
        } else {
            self.sources.remove(&id);
        }
    }

    pub fn push(&mut self, id: SourceId, b: &Block) {
        let Some(&gain) = self.sources.get(&id) else { return };
        if b.silent || b.index < self.next {
            return;
        }
        let sum = self.pending.entry(b.index).or_insert_with(|| vec![0.0; BLOCK_FRAMES * CHANNELS].into());
        for (s, v) in sum.iter_mut().zip(b.samples.iter()) {
            *s += v * gain;
        }
    }

    /// Returns every mixed block up to and including `up_to`.
    pub fn take_ready(&mut self, up_to: i64) -> Vec<Block> {
        if up_to - self.next > MAX_FILL {
            self.next = up_to - MAX_FILL;
            self.pending = self.pending.split_off(&self.next);
        }
        let blocks = (self.next..=up_to)
            .map(|index| match self.pending.remove(&index) {
                Some(mut samples) => {
                    samples.iter_mut().for_each(|s| *s = limit(*s));
                    Block { index, samples, silent: false }
                }
                None => Block { index, samples: vec![0.0; BLOCK_FRAMES * CHANNELS].into(), silent: true },
            })
            .collect();
        self.next = self.next.max(up_to + 1);
        blocks
    }
}

/// Leaves normal levels alone and bends loud peaks so they never clip.
pub fn limit(x: f32) -> f32 {
    const KNEE: f32 = 0.8;
    if x.abs() <= KNEE {
        return x;
    }
    let room = 1.0 - KNEE;
    (KNEE + room * ((x.abs() - KNEE) / room).tanh()).copysign(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(index: i64, v: f32) -> Block {
        Block { index, samples: vec![v; 2048].into(), silent: false }
    }

    fn mix(values: &[(f32, bool, f32)]) -> f32 {
        let mut m = Mixer::new();
        for (i, (v, on, gain)) in values.iter().enumerate() {
            m.set_source(SourceId(i as u32), *on, *gain);
            m.push(SourceId(i as u32), &block(0, *v));
        }
        m.take_ready(0)[0].samples[0]
    }

    #[test]
    fn sums_sources_with_gain() {
        assert!((mix(&[(0.2, true, 1.0), (0.4, true, 0.5)]) - 0.4).abs() < 1e-6);
    }

    #[test]
    fn muted_source_is_absent() {
        assert_eq!(mix(&[(0.2, true, 1.0), (0.4, false, 1.0)]), 0.2);
    }

    #[test]
    fn never_exceeds_full_scale() {
        let loud = mix(&[(0.9, true, 1.0), (0.9, true, 1.0)]);
        assert!(loud > 0.9 && loud <= 1.0, "{loud}");
        assert_eq!(mix(&[(-0.9, true, 1.0), (-0.9, true, 1.0)]), -loud);
        assert_eq!(mix(&[(0.8, true, 1.0)]), 0.8);
    }

    #[test]
    fn missing_source_counts_as_silence() {
        let mut m = Mixer::new();
        m.set_source(SourceId(1), true, 1.0);
        m.push(SourceId(1), &block(2, 0.5));
        let first = m.take_ready(3);
        assert_eq!(first.iter().map(|b| b.index).collect::<Vec<_>>(), [0, 1, 2, 3]);
        assert_eq!(first.iter().map(|b| b.silent).collect::<Vec<_>>(), [true, true, false, true]);
        assert!(m.take_ready(3).is_empty());
        m.push(SourceId(1), &block(2, 0.5)); // too late
        assert_eq!(m.take_ready(4).len(), 1);
    }

    #[test]
    fn long_gap_is_skipped() {
        let mut m = Mixer::new();
        m.take_ready(10);
        assert!(m.take_ready(1_350_000).len() < 1_000);
        assert_eq!(m.take_ready(1_350_001)[0].index, 1_350_001);
    }

    #[test]
    fn defaults() {
        use SourceKind::*;
        for k in [Game, VoiceChat, Microphone] {
            assert!(default_in_mix(k));
        }
        for k in [App, OtherApps, AllSystem] {
            assert!(!default_in_mix(k));
        }
    }
}
