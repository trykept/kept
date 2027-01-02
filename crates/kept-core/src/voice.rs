//! What the recorder needs from something that cleans a voice.

/// Takes noise out of a voice, in mono at `SAMPLE_RATE`.
pub trait CleanVoice: Send {
    /// Adds what is ready to `out`. It comes out `delay` frames late, in whole steps.
    fn push(&mut self, mono: &[f32], out: &mut Vec<f32>);
    fn delay(&self) -> usize;
    /// Frames taken in that are not part of a whole step yet.
    fn waiting(&self) -> usize;
}

/// One voice from two ears. A microphone that fills only one of them keeps its loudness.
pub fn to_mono(stereo: &[f32], out: &mut Vec<f32>) {
    const SILENCE: f32 = 0.000_1;
    let pairs = stereo.as_chunks::<2>().0;
    let empty = |n: usize| pairs.iter().all(|p| p[n].abs() < SILENCE);
    let gain = if empty(0) || empty(1) { 1.0 } else { 0.5 };
    out.extend(pairs.iter().map(|[l, r]| (l + r) * gain));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_sided_microphones_keep_their_loudness() {
        let mono = |s: &[f32]| {
            let mut out = vec![];
            to_mono(s, &mut out);
            out
        };
        assert_eq!(mono(&[0.4, 0.4, 0.2, 0.2]), [0.4, 0.2]);
        assert_eq!(mono(&[0.4, 0.0, 0.2, 0.0]), [0.4, 0.2]);
        assert_eq!(mono(&[0.0, 0.4, 0.0, 0.2]), [0.4, 0.2]);
    }
}
