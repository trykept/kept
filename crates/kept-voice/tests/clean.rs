//! Made-up sound, so that no recording of anyone has to be part of the project.

use kept_core::voice::CleanVoice;
use kept_voice::{Cleaner, Model};
use std::f32::consts::TAU;

const RATE: usize = 48_000;

fn noise(n: usize) -> Vec<f32> {
    let mut x = 1u32;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x as f32 / u32::MAX as f32 * 2.0 - 1.0
    };
    (0..n).map(|_| next() * 0.05).collect()
}

/// Something like "ah, eh, oh": a buzzing throat and the shape of a mouth, in syllables.
fn voice(n: usize) -> Vec<f32> {
    const MOUTHS: [[f32; 3]; 3] =
        [[750.0, 1_200.0, 2_500.0], [500.0, 1_800.0, 2_500.0], [450.0, 850.0, 2_400.0]];
    let breath = noise(n);
    let mut phase = 0.0;
    (0..n)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            let pitch = 110.0 + 20.0 * (TAU * 0.7 * t).sin() + 4.0 * (TAU * 5.0 * t).sin();
            phase = (phase + pitch / RATE as f32).fract();
            let mouth = MOUTHS[(t / 0.18) as usize % 3];
            let loud = (TAU / 2.0 * (t / 0.18).fract()).sin().powf(0.7);
            let sound: f32 = (1..30)
                .map(|k| {
                    let hz = pitch * k as f32;
                    let shape: f32 = mouth.iter().map(|f| 1.0 / (1.0 + ((hz - f) / 60.0).powi(2))).sum();
                    (TAU * phase * k as f32).sin() * (shape + 0.02) / (k as f32).sqrt()
                })
                .sum();
            (sound + breath[i] * 4.0) * loud * 0.4
        })
        .collect()
}

fn clean(c: &mut Cleaner, x: &[f32]) -> Vec<f32> {
    let mut out = vec![];
    // Sizes as uneven as a real device's.
    for part in x.chunks(441) {
        c.push(part, &mut out);
        assert!(c.waiting() < 480);
    }
    assert_eq!(out.len() + c.waiting(), x.len());
    out
}

fn db(x: &[f32]) -> f32 {
    10.0 * (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32 + 1e-12).log10()
}

#[test]
fn noise_goes_and_a_voice_stays() {
    for model in [Model::Live, Model::Best] {
        let noise = noise(4 * RATE);
        let hiss = clean(&mut Cleaner::new(model).unwrap(), &noise);
        let gone = db(&noise[2 * RATE..]) - db(&hiss[2 * RATE..]);
        assert!(gone > 25.0, "{model:?}: the noise went down {gone} dB");

        let voice = voice(4 * RATE);
        let kept = clean(&mut Cleaner::new(model).unwrap(), &voice);
        let lost = db(&voice[2 * RATE..]) - db(&kept[2 * RATE..]);
        assert!(lost.abs() < 3.0, "{model:?}: the voice went down {lost} dB");
    }
}

#[test]
fn the_delay_is_as_told() {
    for model in [Model::Live, Model::Best] {
        let mut c = Cleaner::new(model).unwrap();
        let x = voice(4 * RATE);
        let y = clean(&mut c, &x);
        let alike = |lag: usize| -> f32 { (2 * RATE..3 * RATE).map(|i| x[i - lag] * y[i]).sum() };
        let best = (0..4_800).max_by(|a, b| alike(*a).total_cmp(&alike(*b))).unwrap();
        assert!(best.abs_diff(c.delay()) <= 5, "{model:?}: {best}, not {}", c.delay());
    }
}

#[test]
fn silence_costs_nothing_and_a_voice_after_it_is_whole() {
    let mut c = Cleaner::new(Model::Live).unwrap();
    clean(&mut c, &vec![0.0; 2 * RATE]);
    let start = std::time::Instant::now();
    let quiet = clean(&mut c, &vec![0.0; 600 * RATE]);
    assert!(start.elapsed().as_secs_f32() < 2.0, "{:?} for ten minutes", start.elapsed());
    assert!(quiet.iter().all(|v| *v == 0.0));
    let voice = voice(2 * RATE);
    let kept = clean(&mut c, &voice);
    assert!((db(&voice[RATE..]) - db(&kept[RATE..])).abs() < 3.0);
}
