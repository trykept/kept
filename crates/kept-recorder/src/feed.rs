//! Listens to a game that tells what happens in it, and says which moments to keep.

use kept_core::highlights::rocket_league::RocketLeague;
use kept_core::highlights::{Moment, Planner};
use kept_core::Micros;
use std::io::{ErrorKind, Read};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

/// The game only listens during a match.
const TRY_EVERY: Duration = Duration::from_secs(3);
const WAIT: Duration = Duration::from_millis(500);

pub struct Feed {
    moments: Receiver<Moment>,
    stop: Arc<AtomicBool>,
}

impl Feed {
    /// Connects to this PC only. `now` is the recording's clock.
    pub fn start(
        port: u16,
        game: RocketLeague,
        now: impl Fn() -> Micros + Send + 'static,
    ) -> std::io::Result<Self> {
        let (tx, moments) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let ended = stop.clone();
        let thread = std::thread::Builder::new().name("feed".into());
        thread.spawn(move || Listener { port, game, now, tx, ended, planner: Planner::default() }.run())?;
        Ok(Self { moments, stop })
    }

    /// Moments that are complete since the last call.
    pub fn take(&self) -> Vec<Moment> {
        self.moments.try_iter().collect()
    }

    /// What is still open comes out soon after, for the end of the recording.
    pub fn finish(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.finish();
    }
}

struct Listener<F> {
    port: u16,
    game: RocketLeague,
    now: F,
    tx: Sender<Moment>,
    ended: Arc<AtomicBool>,
    planner: Planner,
}

impl<F: Fn() -> Micros> Listener<F> {
    fn run(mut self) {
        while !self.over() {
            let address = SocketAddr::from((Ipv4Addr::LOCALHOST, self.port));
            if let Ok(s) = TcpStream::connect_timeout(&address, WAIT) {
                tracing::info!("listening to the game");
                self.game.restart();
                self.listen(s);
            }
            for _ in 0..TRY_EVERY.as_millis() / WAIT.as_millis() {
                if self.over() {
                    break;
                }
                std::thread::sleep(WAIT);
            }
        }
        let last = self.planner.finish();
        self.send(last);
    }

    /// Also hands over what is ready, so it is called often.
    fn over(&mut self) -> bool {
        let ready = self.planner.due((self.now)());
        self.send(ready);
        self.ended.load(Ordering::Relaxed)
    }

    fn send(&self, m: Option<Moment>) {
        m.into_iter().for_each(|m| {
            let _ = self.tx.send(m);
        });
    }

    fn listen(&mut self, mut s: TcpStream) {
        let mut bytes = [0; 16 << 10];
        if s.set_read_timeout(Some(WAIT)).is_err() {
            return;
        }
        while !self.over() {
            match s.read(&mut bytes) {
                Ok(0) => return,
                Ok(n) => {
                    let at = (self.now)();
                    let Ok(plays) = self.game.read(&bytes[..n]) else {
                        tracing::warn!("what the game sends cannot be understood");
                        return;
                    };
                    for p in plays {
                        tracing::info!("{p:?}");
                        let before = self.planner.add(p, at);
                        self.send(before);
                    }
                }
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(_) => return,
            }
        }
    }
}
