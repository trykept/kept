//! Talks to the Discord app on this PC, which shows on the user's profile what it is told.

use kept_core::presence::Presence;
use serde_json::{json, Value};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

/// Kept's number at Discord, which is not a secret.
pub const APPLICATION: &str = "1588709025732890676";

const PIPE: &str = r"\\.\pipe\discord-ipc-";
const HELLO: u32 = 0;
const FRAME: u32 = 1;
const PING: u32 = 3;
const PONG: u32 = 4;
/// No message of Discord is nearly as long.
const LONGEST: u32 = 1 << 20;
/// Discord takes five changes every 20 seconds.
const BETWEEN: Duration = Duration::from_secs(4);
/// Discord may be opened, closed or updated at any time, so what it shows is said again.
const AGAIN: Duration = Duration::from_secs(20);

struct Line {
    pipe: File,
    /// Discord shows the name it is given, and not always the app's own.
    named: bool,
}

impl Line {
    fn open(pipe: &str, id: &str) -> io::Result<Self> {
        let open = |n: u32| OpenOptions::new().read(true).write(true).open(format!("{pipe}{n}")).ok();
        let pipe = (0..10).find_map(open).ok_or(io::ErrorKind::NotFound)?;
        let mut line = Self { pipe, named: true };
        line.send(HELLO, &json!({ "v": 1, "client_id": id }))?;
        line.answer()?;
        Ok(line)
    }

    fn send(&mut self, kind: u32, what: &Value) -> io::Result<()> {
        let text = what.to_string();
        let mut all = kind.to_le_bytes().to_vec();
        all.extend((text.len() as u32).to_le_bytes());
        all.extend(text.as_bytes());
        // In one piece, as Discord expects.
        self.pipe.write_all(&all)
    }

    fn answer(&mut self) -> io::Result<Value> {
        loop {
            let mut head = [0; 8];
            self.pipe.read_exact(&mut head)?;
            let number = |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
            let (kind, len) = (number(0), number(4));
            if len > LONGEST {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let mut text = vec![0; len as usize];
            self.pipe.read_exact(&mut text)?;
            let what: Value = serde_json::from_slice(&text)?;
            match kind {
                FRAME => return Ok(what),
                PING => self.send(PONG, &what)?,
                // Discord says why it hangs up.
                _ => return Err(io::Error::other(what.to_string())),
            }
        }
    }

    fn tell(&mut self, activity: Option<Value>) -> io::Result<Value> {
        let what = json!({
            "cmd": "SET_ACTIVITY",
            "args": { "pid": std::process::id(), "activity": activity },
            "nonce": "1",
        });
        self.send(FRAME, &what)?;
        self.answer()
    }

    fn show(&mut self, p: Option<&Presence>) -> io::Result<()> {
        let answer = self.tell(p.map(|p| p.activity(self.named)))?;
        if let Some(p) = p.filter(|p| self.named && answer["data"]["name"] != p.name[..]) {
            self.named = false;
            self.tell(Some(p.activity(false)))?;
        }
        Ok(())
    }
}

/// Shows things on the profile while it exists. Costs nothing until there is something to show.
pub struct Discord {
    to: Sender<Option<Presence>>,
    last: Option<Presence>,
}

fn work(from: &Receiver<Option<Presence>>, pipe: &str, id: &str, between: Duration) {
    let mut line: Option<Line> = None;
    let mut now: Option<Presence> = None;
    loop {
        // With nothing to show, sleeps until that changes.
        let news = if now.is_some() {
            from.recv_timeout(AGAIN)
        } else {
            from.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        match news {
            Ok(n) => now = from.try_iter().last().unwrap_or(n),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if line.is_none() && now.is_some() {
            line = Line::open(pipe, id).ok();
        }
        if line.as_mut().is_some_and(|l| l.show(now.as_ref()).is_err()) || now.is_none() {
            line = None;
        }
        std::thread::sleep(between);
    }
    if let Some(mut l) = line {
        let _ = l.show(None);
    }
}

impl Default for Discord {
    fn default() -> Self {
        Self::new(PIPE, APPLICATION, BETWEEN)
    }
}

impl Discord {
    /// Another pipe and number serve for tests.
    pub fn new(pipe: &str, id: &str, between: Duration) -> Self {
        let (to, from) = channel();
        let (pipe, id) = (pipe.to_string(), id.to_string());
        if !id.is_empty() {
            std::thread::spawn(move || work(&from, &pipe, &id, between));
        }
        Self { to, last: None }
    }

    pub fn show(&mut self, p: Option<Presence>) {
        if self.last != p {
            self.last.clone_from(&p);
            let _ = self.to.send(p);
        }
    }
}
