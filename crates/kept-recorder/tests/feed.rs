//! Plays a made-up Rocket League match over a real connection.

use kept_core::highlights::rocket_league::RocketLeague;
use kept_core::highlights::{Highlight, Moment, Play};
use kept_core::settings::RocketLeaguePlays;
use kept_core::Micros;
use kept_recorder::feed::Feed;
use std::io::Write;
use std::net::TcpListener;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const S: Micros = 1_000_000;

fn state(goals: u32, saves: u32) -> String {
    let data = format!(
        r#"{{"MatchGuid":"A","Players":[{{"Name":"me","PrimaryId":"Epic|1|0","TeamNum":0,"Goals":{goals},
        "Saves":{saves}}},{{"Name":"foe","PrimaryId":"Steam|2|0","TeamNum":1,"Goals":{goals}}}],
        "Game":{{"bHasTarget":true,"Target":{{"Name":"me","TeamNum":0}}}}}}"#
    );
    format!(r#"{{"Event":"UpdateState","Data":{data:?}}}"#).replace("\\n", "")
}

fn next(feed: &Feed) -> Moment {
    let start = Instant::now();
    loop {
        if let Some(m) = feed.take().pop() {
            return m;
        }
        assert!(start.elapsed() < Duration::from_secs(8), "no moment came");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_match_gives_moments_even_when_the_connection_breaks_and_the_game_closes() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let now = Arc::new(AtomicI64::new(100 * S));
    let clock = now.clone();
    let game = RocketLeague::new(RocketLeaguePlays::default());
    let feed = Feed::start(port, game, move || clock.load(Ordering::SeqCst)).unwrap();

    let (mut s, _) = listener.accept().unwrap();
    s.write_all((state(0, 0) + &state(1, 0)).as_bytes()).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert!(feed.take().is_empty(), "more could still happen");
    now.store(112 * S, Ordering::SeqCst);
    let want =
        |start, end, play| Moment { start: start * S, end: end * S, highlight: Highlight { play, count: 1 } };
    assert_eq!(next(&feed), want(80, 108, Play::Goal));

    // Something else answers, and then the game is back.
    s.write_all(b"nonsense").unwrap();
    let (mut s, _) = listener.accept().unwrap();
    now.store(200 * S, Ordering::SeqCst);
    s.write_all((state(1, 0) + &state(1, 1)).as_bytes()).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    drop(s);
    feed.finish();
    assert_eq!(next(&feed), want(180, 208, Play::Save));
}
