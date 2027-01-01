//! Which clips are being read right now. Windows cannot replace a file that is being read.

use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

static READ: (Mutex<Vec<PathBuf>>, Condvar) = (Mutex::new(vec![]), Condvar::new());

/// Held by whoever reads a clip, for as long as its file is open.
pub struct Reading(PathBuf);

impl Reading {
    pub fn of(path: &Path) -> Self {
        READ.0.lock().unwrap_or_else(|e| e.into_inner()).push(path.into());
        Self(path.into())
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        let mut all = READ.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = all.iter().position(|p| *p == self.0) {
            all.swap_remove(n);
        }
        READ.1.notify_all();
    }
}

/// Waits until nobody reads the clip. False when `go_on` said to stop waiting.
pub fn wait_for(path: &Path, mut go_on: impl FnMut() -> bool) -> bool {
    let mut all = READ.0.lock().unwrap_or_else(|e| e.into_inner());
    while all.iter().any(|p| p == path) {
        if !go_on() {
            return false;
        }
        all = READ.1.wait_timeout(all, Duration::from_millis(20)).unwrap_or_else(|e| e.into_inner()).0;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread::{sleep, spawn};
    use std::time::Instant;

    #[test]
    fn a_clip_is_free_once_every_reader_is_done() {
        let (a, b) = (Path::new("a.mp4"), Path::new("b.mp4"));
        let (one, two, other) = (Reading::of(a), Reading::of(a), Reading::of(b));
        let start = Instant::now();
        assert!(!wait_for(a, || start.elapsed() < Duration::from_millis(50)));
        drop(one);
        spawn(move || {
            sleep(Duration::from_millis(100));
            drop(two);
        });
        assert!(wait_for(a, || true));
        assert!(start.elapsed() >= Duration::from_millis(100));
        drop(other);
    }
}
