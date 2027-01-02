//! What to recommend for a PC, from what it has inside.

use crate::settings::{Quality, VideoSettings};

pub const GB: u64 = 1_000_000_000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Chip {
    pub name: String,
    /// Memory of its own, in bytes. Chips inside a processor have next to none.
    pub memory: u64,
    /// It can encode video without the processor's help.
    pub encodes: bool,
}

impl Chip {
    fn dedicated(&self) -> bool {
        self.memory >= 2 * GB
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pc {
    pub processor: String,
    pub threads: u32,
    pub memory: u64,
    pub chips: Vec<Chip>,
    /// Of the main screen, in pixels.
    pub screen_height: u32,
    /// Free bytes where clips are kept.
    pub free: u64,
}

impl Pc {
    pub fn can_record(&self) -> bool {
        self.chips.iter().any(|c| c.encodes)
    }

    /// The chip to name to the user: the strongest of those that can record.
    pub fn chip(&self) -> Option<&Chip> {
        self.chips.iter().max_by_key(|c| (c.encodes, c.memory))
    }

    /// Little to spare while a game runs.
    pub fn small(&self) -> bool {
        let strong = self.chips.iter().any(|c| c.encodes && c.dedicated());
        self.threads <= 4 || (self.memory <= 9 * GB && !strong)
    }
}

/// Why this is recommended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    LittleSpace,
    SmallPc,
    Plenty,
    Usual,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Advice {
    pub video: VideoSettings,
    pub reason: Reason,
}

pub fn recommend(pc: &Pc) -> Advice {
    let strong = pc.chips.iter().any(|c| c.encodes && c.dedicated());
    let (quality, reason) = if pc.free < 20 * GB {
        (Quality::Featherweight, Reason::LittleSpace)
    } else if pc.small() {
        (Quality::Featherweight, Reason::SmallPc)
    } else if strong && pc.free >= 200 * GB {
        (Quality::Showpiece, Reason::Plenty)
    } else {
        (Quality::SweetSpot, Reason::Usual)
    };
    Advice { video: preset(quality, usual_height(pc)), reason }
}

/// How many lines the ready-made qualities record on this PC.
pub fn usual_height(pc: &Pc) -> u32 {
    // More lines than the screen has would only make the file larger.
    let low = pc.small() || (1..1080).contains(&pc.screen_height);
    if low {
        720
    } else {
        1080
    }
}

/// A ready-made quality. Only a custom one has another size or speed.
pub fn preset(quality: Quality, height: u32) -> VideoSettings {
    VideoSettings { quality, height, ..Default::default() }
}

/// About how large a clip of 30 seconds is, in MB, and how many Mbps that is.
pub fn clip_size(v: &VideoSettings) -> (u64, u64) {
    if v.quality == Quality::Custom {
        let rate = u64::from(v.bitrate_mbps);
        return ((rate * 30).div_ceil(8), rate);
    }
    let size = clip_megabytes(v.quality, v.height);
    (size, (size * 8 + 15) / 30)
}

/// About how large a clip of 30 seconds is, in MB. Measured at 1080p and 60 pictures a second.
pub fn clip_megabytes(quality: Quality, height: u32) -> u64 {
    let full = match quality {
        Quality::Featherweight => 20,
        Quality::SweetSpot | Quality::Custom => 30,
        Quality::Showpiece => 40,
        Quality::NoLimits => 55,
    };
    // Smaller pictures need more bits for each of their dots.
    if height < 1080 {
        full * 55 / 100
    } else {
        full
    }
}

/// The longest that cleaning a clip's microphone may take, in seconds, to recommend it.
const PATIENCE: f64 = 45.0;

/// `speed` is how many seconds of work one second of sound takes. None when it did not run.
pub fn isolate_voice(speed: Option<f64>) -> bool {
    speed.is_some_and(|s| s * 30.0 <= PATIENCE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_each_quality_records() {
        let sizes = |h| {
            [Quality::Featherweight, Quality::SweetSpot, Quality::Showpiece, Quality::NoLimits]
                .map(|q| clip_size(&preset(q, h)))
        };
        assert_eq!(sizes(1080), [(20, 5), (30, 8), (40, 11), (55, 15)]);
        assert_eq!(sizes(720)[1], (16, 4));
        let own = VideoSettings {
            quality: Quality::Custom,
            height: 1440,
            fps: 120,
            bitrate_mbps: 50,
            ..Default::default()
        };
        assert_eq!(clip_size(&own), (188, 50));
        // Leaving a custom quality leaves its size and speed too.
        assert_eq!(
            (preset(Quality::Showpiece, 1080).height, preset(Quality::Showpiece, 1080).fps),
            (1080, 60)
        );
    }

    fn pc(threads: u32, memory: u64, chip: u64, free: u64) -> Pc {
        let chips = vec![Chip { name: "chip".into(), memory: chip * GB, encodes: true }];
        Pc { threads, memory: memory * GB, chips, screen_height: 1440, free: free * GB, ..Default::default() }
    }

    #[test]
    fn a_strong_pc_gets_more_quality() {
        let a = recommend(&pc(16, 32, 8, 400));
        assert_eq!((a.video.quality, a.video.height, a.reason), (Quality::Showpiece, 1080, Reason::Plenty));
    }

    #[test]
    fn a_usual_pc_gets_the_usual() {
        for p in [pc(12, 16, 0, 400), pc(12, 16, 8, 100)] {
            let a = recommend(&p);
            assert_eq!((a.video, a.reason), (VideoSettings::default(), Reason::Usual));
        }
    }

    #[test]
    fn a_small_pc_gets_small_clips() {
        for p in [pc(4, 16, 8, 400), pc(8, 8, 0, 400)] {
            let a = recommend(&p);
            assert_eq!((a.video.quality, a.video.height), (Quality::Featherweight, 720));
            assert_eq!(a.reason, Reason::SmallPc);
        }
        assert_eq!(recommend(&pc(8, 8, 8, 100)).reason, Reason::Usual);
    }

    #[test]
    fn little_space_matters_most() {
        let a = recommend(&pc(16, 32, 8, 10));
        assert_eq!((a.video.quality, a.video.height), (Quality::Featherweight, 1080));
        assert_eq!(a.reason, Reason::LittleSpace);
    }

    #[test]
    fn clips_are_never_larger_than_the_screen() {
        let mut p = pc(16, 32, 8, 400);
        p.screen_height = 768;
        assert_eq!(recommend(&p).video.height, 720);
        // Unknown.
        p.screen_height = 0;
        assert_eq!(recommend(&p).video.height, 1080);
    }

    #[test]
    fn the_chip_that_can_record_is_named() {
        let mut p = pc(16, 32, 8, 400);
        p.chips.insert(0, Chip { name: "old".into(), memory: 12 * GB, encodes: false });
        assert_eq!(p.chip().unwrap().name, "chip");
        p.chips.pop();
        assert!(!p.can_record());
        assert_eq!(p.chip().unwrap().name, "old");
        p.chips.clear();
        assert!(p.chip().is_none());
    }

    #[test]
    fn a_slow_processor_keeps_its_noise() {
        assert!(isolate_voice(Some(0.6)));
        assert!(!isolate_voice(Some(2.0)));
        assert!(!isolate_voice(None));
    }
}
