//! Keeps Kept up to date: gets a newer one while nobody plays, and lets its installer do the rest.

use kept_platform::update::{fetch, install, installed, Source};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Leaves the PC alone while it starts.
const FIRST: Duration = Duration::from_secs(60);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// After a game interrupted it.
const SOON: Duration = Duration::from_secs(10 * 60);
enum State {
    Resting(Instant),
    Getting(Receiver<Result<Option<PathBuf>, String>>, Arc<AtomicBool>),
    Ready(PathBuf),
}

pub struct Updater {
    state: State,
    source: Source,
    dir: PathBuf,
}

impl Updater {
    /// None for a Kept that was not installed, such as one that is being developed.
    pub fn new(dir: PathBuf) -> Option<Self> {
        let first = if std::env::var_os("KEPT_DATA").is_some() { Duration::from_secs(5) } else { FIRST };
        let state = State::Resting(Instant::now() + first);
        installed().then(|| Self { state, source: Source::usual(), dir })
    }

    /// `free` says whether nothing would be disturbed now.
    pub fn look(&mut self, on: bool, free: bool) {
        let now = on && free;
        let next = match &self.state {
            State::Resting(until) if now && Instant::now() >= *until => self.begin(),
            State::Getting(result, stop) => {
                if !now {
                    stop.store(true, Ordering::Relaxed);
                }
                match result.try_recv() {
                    Err(TryRecvError::Empty) => return,
                    Ok(Ok(Some(file))) => State::Ready(file),
                    Ok(Ok(None)) => State::Resting(Instant::now() + DAY),
                    Ok(Err(e)) => {
                        tracing::info!("no newer version for now: {e}");
                        let stopped = stop.load(Ordering::Relaxed);
                        State::Resting(Instant::now() + if stopped { SOON } else { DAY })
                    }
                    Err(TryRecvError::Disconnected) => State::Resting(Instant::now() + DAY),
                }
            }
            // The installer closes this Kept and starts the new one. If it cannot, tomorrow again.
            State::Ready(file) if now => {
                if let Err(e) = install(file) {
                    tracing::warn!("the newer version could not start: {e}");
                }
                State::Resting(Instant::now() + DAY)
            }
            _ => return,
        };
        self.state = next;
    }

    fn begin(&self) -> State {
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (source, dir, stopped) = (self.source.clone(), self.dir.clone(), stop.clone());
        std::thread::spawn(move || {
            let go_on = || !stopped.load(Ordering::Relaxed);
            let _ = tx.send(fetch(&source, env!("CARGO_PKG_VERSION"), &dir, &go_on));
        });
        State::Getting(rx, stop)
    }
}
