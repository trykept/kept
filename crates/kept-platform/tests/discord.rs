//! Talks to a made-up Discord.
#![cfg(windows)]

use kept_core::presence::Presence;
use kept_platform::discord::Discord;
use serde_json::{json, Value};
use std::fs::File;
use std::io::{Read, Write};
use std::os::windows::io::FromRawHandle;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;
use windows::core::HSTRING;
use windows::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
use windows::Win32::System::Pipes::*;

fn read(p: &mut File) -> Option<(u32, Value)> {
    let mut head = [0; 8];
    p.read_exact(&mut head).ok()?;
    let mut text = vec![0; u32::from_le_bytes(head[4..].try_into().unwrap()) as usize];
    p.read_exact(&mut text).ok()?;
    Some((u32::from_le_bytes(head[..4].try_into().unwrap()), serde_json::from_slice(&text).unwrap()))
}

fn write(p: &mut File, kind: u32, what: &Value) {
    let text = what.to_string();
    let mut all = [kind.to_le_bytes(), (text.len() as u32).to_le_bytes()].concat();
    all.extend(text.as_bytes());
    p.write_all(&all).unwrap();
}

/// Answers as Discord does, and hands on what it was told. Hangs up after `calls` messages.
fn serve(name: &str, keeps_names: bool, calls: usize, told: &Sender<Value>) {
    let name = HSTRING::from(name);
    let mut p = unsafe {
        let h = CreateNamedPipeW(&name, PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE, 1, 65_536, 65_536, 0, None);
        let _ = ConnectNamedPipe(h, None);
        File::from_raw_handle(h.0)
    };
    for _ in 0..calls {
        let Some((kind, what)) = read(&mut p) else { return };
        told.send(what.clone()).unwrap();
        if kind == 0 {
            write(&mut p, 1, &json!({ "cmd": "DISPATCH", "evt": "READY" }));
            continue;
        }
        let mut data = what["args"]["activity"].clone();
        if !keeps_names && !data.is_null() {
            data["name"] = "Kept".into();
        }
        write(&mut p, 3, &json!({ "still": "there" }));
        write(&mut p, 1, &json!({ "cmd": "SET_ACTIVITY", "data": data, "evt": null }));
        assert_eq!(read(&mut p), Some((4, json!({ "still": "there" }))));
    }
}

fn next(r: &Receiver<Value>) -> Value {
    r.recv_timeout(Duration::from_secs(10)).unwrap()
}

fn playing(game: &str) -> Option<Presence> {
    Some(Presence {
        name: format!("{game} with Kept"),
        details: "Keeping the best plays".into(),
        state: "No ads".into(),
        since: 5,
    })
}

#[test]
fn a_profile_shows_what_it_is_told_and_is_left_clean() {
    let pipe = format!(r"\\.\pipe\kept-test-{}-a-", std::process::id());
    let (tx, told) = channel();
    let server = std::thread::spawn({
        let name = format!("{pipe}0");
        move || serve(&name, true, 100, &tx)
    });
    let mut d = Discord::new(&pipe, "42", Duration::from_millis(5));
    d.show(playing("Dota 2"));
    assert_eq!(next(&told), json!({ "v": 1, "client_id": "42" }));
    let first = next(&told);
    assert_eq!(first["cmd"], "SET_ACTIVITY");
    assert_eq!(first["args"]["pid"], std::process::id());
    assert_eq!(first["args"]["activity"]["name"], "Dota 2 with Kept");
    // The same again is not worth a message.
    d.show(playing("Dota 2"));
    d.show(playing("Tetris"));
    assert_eq!(next(&told)["args"]["activity"]["name"], "Tetris with Kept");
    drop(d);
    assert_eq!(next(&told)["args"]["activity"], Value::Null);
    server.join().unwrap();
}

#[test]
fn a_discord_with_names_of_its_own_gets_another_line_and_may_come_back() {
    let pipe = format!(r"\\.\pipe\kept-test-{}-b-", std::process::id());
    let (tx, told) = channel();
    let server = std::thread::spawn({
        let name = format!("{pipe}3");
        move || {
            serve(&name, false, 3, &tx);
            serve(&name, false, 3, &tx);
        }
    });
    std::thread::sleep(Duration::from_millis(100));
    let mut d = Discord::new(&pipe, "42", Duration::from_millis(50));
    d.show(playing("Dota 2"));
    next(&told);
    assert_eq!(next(&told)["args"]["activity"]["details"], "Keeping the best plays");
    assert_eq!(next(&told)["args"]["activity"]["details"], "Dota 2 with Kept");
    // It closed. The next change notices, and the one after finds it again.
    std::thread::sleep(Duration::from_millis(200));
    d.show(playing("Tetris"));
    std::thread::sleep(Duration::from_millis(200));
    d.show(playing("Pong"));
    assert_eq!(next(&told)["client_id"], "42");
    assert_eq!(next(&told)["args"]["activity"]["name"], "Pong with Kept");
    next(&told);
    server.join().unwrap();
}
