//! How to make a clip small enough for a place with a limit, such as Discord.

/// Each picture size, by its short side, and pictures per second, with the least bits per second
/// that still look good.
const STEPS: [(u32, u32, u32); 8] = [
    (1080, 60, 4_500_000),
    (1080, 30, 3_500_000),
    (720, 60, 2_500_000),
    (720, 30, 1_200_000),
    (480, 30, 500_000),
    (360, 30, WORST),
    (240, 30, 120_000),
    (144, 15, 0),
];
/// Clips that would get less than this are too long to be worth watching.
const WORST: u32 = 250_000;
/// More than this is wasted on a picture of these sizes.
const MOST: u64 = 40_000_000;

/// What the free Discord takes: 20 MB. Counted in the smaller kind of MB, so it fits either way.
pub const DISCORD: u64 = 20_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    pub size: (u32, u32),
    pub fps: u32,
    /// Bits per second for the picture, and for the sound.
    pub rate: u32,
    pub sound: u32,
}

/// The best picture for this many bytes. None when the clip is too long for them.
pub fn plan(bytes: u64, micros: i64, source: (u32, u32), fps: u32) -> Option<Plan> {
    Some(any(bytes, micros, source, fps)).filter(|p| p.rate >= WORST)
}

/// The same, however bad it looks. For pictures so busy that they came out over the limit.
pub fn any(bytes: u64, micros: i64, source: (u32, u32), fps: u32) -> Plan {
    // Room for the file's own lists, and for an encoder that goes a little over.
    let bits = bytes as f64 * 8.0 * 0.95 / (micros.max(1) as f64 / 1e6);
    let all = (bits as u64).min(MOST) as u32;
    let sound = if all > 1_000_000 { 128_000 } else { 96_000 };
    let rate = all.saturating_sub(sound);
    let short = source.0.min(source.1).max(1);
    let even = |v: u32, to: u32| ((u64::from(v) * u64::from(to) / u64::from(short)) as u32 & !1).max(2);
    // A step above the clip's own pictures per second would ask for more than there is.
    let fits = |s: &(u32, u32, u32)| rate >= s.2 && (s.1 <= fps || s.1 <= 30);
    let (side, most, _) = STEPS.into_iter().find(fits).unwrap_or(STEPS[7]);
    let side = side.min(short);
    let rate = rate.max(30_000);
    Plan { size: (even(source.0, side), even(source.1, side)), fps: fps.min(most), rate, sound }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HD: (u32, u32) = (1920, 1080);

    fn p(seconds: i64, source: (u32, u32)) -> Option<Plan> {
        plan(DISCORD, seconds * 1_000_000, source, 60)
    }

    #[test]
    fn longer_clips_get_smaller_pictures() {
        let all: Vec<_> =
            [15, 30, 45, 90, 180, 400].iter().map(|s| p(*s, HD).map(|p| (p.size.1, p.fps))).collect();
        let want = [(1080, 60), (1080, 60), (720, 60), (720, 30), (480, 30), (360, 30)];
        assert_eq!(all, want.map(Some));
        assert_eq!(p(3600, HD), None);
    }

    #[test]
    fn the_plan_always_fits() {
        for s in 1..600 {
            let Some(p) = p(s, HD) else { continue };
            let bytes = (u64::from(p.rate) + u64::from(p.sound)) * s as u64 / 8;
            assert!(bytes < DISCORD / 100 * 96, "{s} s: {bytes}");
        }
    }

    #[test]
    fn pictures_keep_their_shape_and_never_grow() {
        assert_eq!(p(20, (1280, 720)).unwrap().size, (1280, 720));
        assert_eq!(p(20, (640, 360)).unwrap().size, (640, 360));
        assert_eq!(p(20, (3440, 1440)).unwrap().size, (2580, 1080));
        assert_eq!(p(60, (1080, 1920)).unwrap().size, (720, 1280));
        // Encoders need even numbers.
        for w in 600..700 {
            let s = p(100, (w, 481)).unwrap().size;
            assert!(s.0.is_multiple_of(2) && s.1.is_multiple_of(2), "{s:?}");
        }
        assert_eq!(plan(DISCORD, 20_000_000, HD, 30).unwrap().fps, 30);
        // No limit to speak of: still a sensible rate.
        assert!(plan(DISCORD, 0, HD, 60).unwrap().rate <= 40_000_000);
    }
}
