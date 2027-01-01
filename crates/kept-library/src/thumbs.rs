//! Makes the pictures of the cards on one quiet thread, newest request first.

use kept_core::mp4;
use kept_library::names;
use kept_platform::Pictures;
use slint::{Rgb8Pixel, SharedPixelBuffer};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};

/// More than fit on a screen. Older requests have been scrolled past.
const WAITING: usize = 60;

pub type Pixels = SharedPixelBuffer<Rgb8Pixel>;

pub struct Thumbs(Arc<(Mutex<Vec<PathBuf>>, Condvar)>);

pub fn pixels(p: &kept_platform::Picture) -> Pixels {
    let mut out = Pixels::new(p.width, p.height);
    for (to, from) in out.make_mut_slice().iter_mut().zip(p.pixels.as_chunks::<4>().0) {
        *to = Rgb8Pixel { r: from[2], g: from[1], b: from[0] };
    }
    out
}

/// The picture at the first keyframe after a third of the clip, and the clip's length.
fn make(path: &Path) -> Option<(Option<Pixels>, String)> {
    let clip = mp4::open_clip(path).ok()?;
    let length = clip.end - clip.start;
    let at = clip.video.iter().find(|p| p.keyframe && p.pts - clip.start >= length / 3);
    let at = at.map_or(0, |p| p.pts - clip.start);
    let picture = Pictures::open(path, (480, 270), false).and_then(|mut p| {
        p.seek(at)?;
        p.next(0)
    });
    Some((picture.ok().flatten().as_ref().map(pixels), names::length(length)))
}

impl Thumbs {
    pub fn start(done: impl Fn(PathBuf, Option<Pixels>, String) + Send + 'static) -> Self {
        let shared = Arc::new((Mutex::new(Vec::<PathBuf>::new()), Condvar::new()));
        let s = shared.clone();
        std::thread::spawn(move || loop {
            let next = {
                let Ok(mut list) = s.0.lock() else { return };
                loop {
                    if let Some(p) = list.pop() {
                        break p;
                    }
                    let Ok(l) = s.1.wait(list) else { return };
                    list = l;
                }
            };
            if let Some((picture, length)) = make(&next) {
                done(next, picture, length);
            }
        });
        Self(shared)
    }

    pub fn want(&self, path: PathBuf) {
        let Ok(mut list) = self.0 .0.lock() else { return };
        list.retain(|p| *p != path);
        if list.len() >= WAITING {
            list.remove(0);
        }
        list.push(path);
        self.0 .1.notify_one();
    }
}
