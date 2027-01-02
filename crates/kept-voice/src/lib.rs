//! Takes noise out of the microphone's sound, on this PC, with DPDFNet.

use kept_core::voice::CleanVoice;
use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;
use tract_onnx::prelude::*;

/// 10 ms, which is one step of the model.
const STEP: usize = 480;
const WINDOW: usize = 2 * STEP;
const BINS: usize = STEP + 1;
/// One step to join the windows, and four that the model looks ahead.
const DELAY: usize = 5 * STEP;
const SILENCE: f32 = 0.000_1;
/// Steps of silence (one second) before the model is no longer run.
const REST_AFTER: u32 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    /// Light enough to run during a game.
    Live,
    /// The cleanest, for clips that are already saved.
    Best,
}

type Plan = Arc<TypedRunnableModel>;

pub struct Cleaner {
    plan: Plan,
    /// What the model remembers from one step to the next.
    state: Tensor,
    forward: Arc<dyn RealToComplex<f32>>,
    inverse: Arc<dyn ComplexToReal<f32>>,
    window: Vec<f32>,
    input: Vec<f32>,
    last: Vec<f32>,
    tail: Vec<f32>,
    time: Vec<f32>,
    spectrum: Vec<Complex<f32>>,
    quiet: u32,
}

impl Cleaner {
    pub fn new(model: Model) -> Result<Self, String> {
        Self::load(model).map_err(|e| format!("{e:#}"))
    }

    fn load(model: Model) -> TractResult<Self> {
        let file: &[u8] = match model {
            Model::Live => include_bytes!("../models/dpdfnet2.onnx"),
            Model::Best => include_bytes!("../models/dpdfnet8.onnx"),
        };
        let onnx = tract_onnx::onnx();
        let proto = onnx.proto_model_for_read(&mut &*file)?;
        let text = |key: &str| {
            let found = proto.metadata_props.iter().find(|p| p.key == key);
            found.map(|p| p.value.as_str()).ok_or_else(|| TractError::msg(format!("the model has no {key}")))
        };
        let size: usize = text("state_size")?.trim().parse()?;
        let mut state = vec![];
        for key in ["erb_norm_init", "spec_norm_init"] {
            for v in text(key)?.split(',') {
                state.push(v.trim().parse::<f32>()?);
            }
        }
        state.resize(size, 0.0);
        let plan = onnx
            .model_for_read(&mut &*file)?
            .with_input_fact(0, f32::fact([1, 1, BINS, 2]).into())?
            .with_input_fact(1, f32::fact([size]).into())?
            .into_optimized()?
            .into_runnable()?;
        let mut planner = RealFftPlanner::new();
        let (forward, inverse) = (planner.plan_fft_forward(WINDOW), planner.plan_fft_inverse(WINDOW));
        let window = |i: usize| {
            let s = (FRAC_PI_2 * (i as f32 + 0.5) / STEP as f32).sin();
            (FRAC_PI_2 * s * s).sin()
        };
        Ok(Self {
            plan,
            state: Tensor::from_shape(&[size], &state)?,
            spectrum: forward.make_output_vec(),
            forward,
            inverse,
            window: (0..WINDOW).map(window).collect(),
            input: vec![],
            last: vec![0.0; STEP],
            tail: vec![0.0; STEP],
            time: vec![0.0; WINDOW],
            quiet: 0,
        })
    }

    fn step(&mut self, new: &[f32], out: &mut Vec<f32>) -> TractResult<()> {
        let sound = self.last.iter().chain(new);
        self.time.iter_mut().zip(sound).zip(&self.window).for_each(|((t, s), w)| *t = s * w);
        self.last.copy_from_slice(new);
        self.forward.process(&mut self.time, &mut self.spectrum)?;

        let flat: Vec<f32> = self.spectrum.iter().flat_map(|c| [c.re, c.im]).collect();
        let heard = Tensor::from_shape(&[1, 1, BINS, 2], &flat)?;
        let state = std::mem::take(&mut self.state);
        let result = self.plan.run(tvec!(heard.into(), state.into()))?;
        self.state = result[1].clone().into_tensor();
        let clean = result[0].to_plain_array_view::<f32>()?;
        for (c, v) in self.spectrum.iter_mut().zip(clean.as_slice().unwrap_or(&flat).as_chunks::<2>().0) {
            *c = Complex::new(v[0], v[1]);
        }
        // These two have no second part in a real sound.
        self.spectrum[0].im = 0.0;
        self.spectrum[STEP].im = 0.0;
        self.inverse.process(&mut self.spectrum, &mut self.time)?;

        let scaled = |i: usize| self.time[i] * self.window[i] / WINDOW as f32;
        out.extend(self.tail.iter().enumerate().map(|(i, t)| t + scaled(i)));
        self.tail = (STEP..WINDOW).map(scaled).collect();
        Ok(())
    }
}

impl CleanVoice for Cleaner {
    fn push(&mut self, mono: &[f32], out: &mut Vec<f32>) {
        self.input.extend_from_slice(mono);
        let input = std::mem::take(&mut self.input);
        let (steps, rest) = input.as_chunks::<STEP>();
        for s in steps {
            self.quiet = if s.iter().all(|v| v.abs() < SILENCE) { self.quiet.saturating_add(1) } else { 0 };
            if self.quiet > REST_AFTER {
                out.extend([0.0; STEP]);
            } else if self.step(s, out).is_err() {
                // The model checked every size when it loaded, so this cannot be reached.
                out.extend(s);
            }
        }
        self.input = rest.to_vec();
    }

    fn delay(&self) -> usize {
        DELAY
    }

    fn waiting(&self) -> usize {
        self.input.len()
    }
}

/// How many seconds of work the best model needs for one second of sound, on this PC.
pub fn speed() -> Result<f64, String> {
    let mut cleaner = Cleaner::new(Model::Best)?;
    // Something to work on, since silence is skipped. The same each time.
    let mut seed = 1u32;
    let mut noise = |len: usize| -> Vec<f32> {
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) as f32 / 65_536.0 * 0.2 - 0.1
        };
        (0..len).map(|_| next()).collect()
    };
    let (warm, sound) = (noise(STEP * 30), noise(STEP * 100));
    let mut out = vec![];
    cleaner.push(&warm, &mut out);
    let start = std::time::Instant::now();
    cleaner.push(&sound, &mut out);
    Ok(start.elapsed().as_secs_f64())
}
