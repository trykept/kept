//! Gets a newer Kept from a made-up GitHub on this PC.
#![cfg(windows)]

use kept_platform::update::{fetch, Source};
use std::io::{Read, Write};
use std::net::TcpListener;

/// Serves "/latest", and the file at every other address, after one redirection.
fn serve(latest: impl Fn(&str) -> String, file: Vec<u8>) -> Source {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}", server.local_addr().unwrap());
    let latest = latest(&at);
    std::thread::spawn(move || {
        for s in server.incoming() {
            let mut s = s.unwrap();
            let mut ask = [0; 4_096];
            let n = s.read(&mut ask).unwrap();
            let ask = String::from_utf8_lossy(&ask[..n]).into_owned();
            assert!(ask.contains("User-Agent: Kept\r\n"), "{ask}");
            let body = if ask.starts_with("GET /latest") { latest.as_bytes() } else { &file };
            let head = if ask.starts_with("GET /get/") {
                "HTTP/1.1 302 Found\r\nLocation: /really\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .into()
            } else {
                format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len())
            };
            s.write_all(head.as_bytes()).unwrap();
            if !ask.starts_with("GET /get/") {
                let _ = s.write_all(body);
            }
        }
    });
    Source { latest: format!("{at}/latest"), downloads: format!("{at}/get/") }
}

// Of "abc", from the standard itself.
const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

fn release(at: &str, size: u32) -> String {
    format!(
        r#"{{"tag_name":"v2.0.0","assets":[{{"name":"Kept-Setup.exe","size":{size},
        "digest":"sha256:{ABC}","browser_download_url":"{at}/get/Kept-Setup.exe"}}]}}"#
    )
}

#[test]
fn a_newer_one_arrives_whole() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("update");
    let s = serve(|at| release(at, 3), b"abc".to_vec());
    let file = fetch(&s, "1.0.0", &dir, &|| true).unwrap().unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), b"abc");
    // With the newest already here, nothing stays behind.
    assert_eq!(fetch(&s, "2.0.0", &dir, &|| true), Ok(None));
    assert!(!dir.exists());
}

#[test]
fn a_wrong_or_interrupted_file_is_never_kept() {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("update");
    for (size, file) in [(3, "abd"), (3, "abcd"), (3, "ab")] {
        let s = serve(|at| release(at, size), file.into());
        assert!(fetch(&s, "1.0.0", &dir, &|| true).is_err(), "{file}");
        assert!(!dir.exists());
    }
    let s = serve(|at| release(at, 3), b"abc".to_vec());
    assert!(fetch(&s, "1.0.0", &dir, &|| false).is_err());
    let gone = Source { latest: "http://127.0.0.1:1/latest".into(), downloads: String::new() };
    assert!(fetch(&gone, "1.0.0", &dir, &|| true).is_err());
    assert!(!dir.exists());
}
