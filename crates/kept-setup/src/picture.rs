//! Keeps the moving picture of a window going.

use crate::scene::{draw, Mood, Scene};
use kept_core::{texts, tr};
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode};
use std::time::{Duration, Instant};

const EVERY: Duration = Duration::from_millis(16);

/// Draws what `what` says until the window closes. Windows gets the picture through `show`.
pub fn keep_drawing<W: ComponentHandle + 'static>(
    window: &W,
    mut what: impl FnMut(&W) -> Option<(Scene, Mood)> + 'static,
    show: impl Fn(&W, Image) + 'static,
) -> Timer {
    let (weak, start) = (window.as_weak(), Instant::now());
    let mut round = false;
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, EVERY, move || {
        let Some(w) = weak.upgrade() else { return };
        // The window exists only once it runs.
        round = round || kept_platform::shell::round_corners();
        let Some((scene, mood)) = what(&w).filter(|_| !w.window().is_minimized()) else { return };
        if let Some(p) = draw(scene, mood, start.elapsed().as_secs_f32(), w.window().scale_factor()) {
            let pixels = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(p.data(), p.width(), p.height());
            show(&w, Image::from_rgba8_premultiplied(pixels));
        }
    });
    timer
}

pub fn language(at: usize) {
    texts::choose(at);
    // English is what the windows are written in.
    let _ = slint::select_bundled_translation(texts::chosen().code);
}

/// Large numbers are shown as people say them, such as 9 800 for 9 847.
pub fn about(n: u64) -> String {
    let step = 10u64.pow(n.checked_ilog10().unwrap_or(0).saturating_sub(1));
    texts::whole(n / step * step)
}

pub fn bytes(n: u64) -> String {
    let (value, big) = if n >= 1_000_000_000 { (n as f64 / 1e9, true) } else { (n as f64 / 1e6, false) };
    let value = if value < 10.0 { texts::tenths(value) } else { format!("{value:.0}") };
    if big {
        tr!("{} GB", value)
    } else {
        tr!("{} MB", value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_as_people_say_them() {
        assert_eq!(["0", "7", "94"], [0, 7, 94].map(about));
        assert_eq!(about(9_847), "9,800");
        assert_eq!(about(1_234_567), "1,200,000");
        assert_eq!(bytes(436_000_000_000), "436 GB");
        texts::choose(texts::find("es").unwrap());
        assert_eq!(about(10_921), "10.000");
        assert_eq!(bytes(4_230_000_000), "4,2 GB");
        assert_eq!(bytes(900_000), "0,9 MB");
        texts::choose(0);
    }

    #[test]
    fn every_scene_can_be_drawn_at_any_moment() {
        for scene in [Scene::Welcome, Scene::Scan, Scene::Quality, Scene::Voice, Scene::Rain] {
            for (t, quality, clean) in [(0.0, 0.0, 0.0), (1.3, 1.5, 0.5), (4_000.0, 3.0, 1.0)] {
                let p = draw(scene, Mood { quality, clean }, t, 1.5).unwrap();
                assert_eq!((p.width(), p.height()), (600, 990));
                assert!(p.pixels().iter().all(|p| p.alpha() == 255), "{scene:?}");
            }
        }
    }
}
