//! Gets files from the web with what Windows brings, so Kept carries no code for it.

use crate::PlatformError;
use kept_core::links::Form;
use std::ffi::c_void;
use std::io::{Read, Write};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::*;

struct Handle(*mut c_void);

impl Handle {
    fn new(h: *mut c_void) -> Result<Self, PlatformError> {
        if h.is_null() {
            return Err(windows::core::Error::from_thread().into());
        }
        Ok(Self(h))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn wrong(what: impl ToString) -> PlatformError {
    PlatformError::Os(what.to_string())
}

/// Whether the address is a safe one, its server, port and path.
fn parts(url: &str) -> Option<(bool, &str, u16, String)> {
    let (secure, rest) = match url.strip_prefix("https://") {
        Some(r) => (true, r),
        None => (false, url.strip_prefix("http://")?),
    };
    let (server, path) = rest.split_once('/').unwrap_or((rest, ""));
    let (name, port) = match server.split_once(':') {
        Some((n, p)) => (n, p.parse().ok()?),
        None => (server, if secure { 443 } else { 80 }),
    };
    // Without a lock, only this PC itself.
    (secure || name == "127.0.0.1").then(|| (secure, name, port, format!("/{path}")))
}

/// Writes what is at an address. Fails after `most` bytes, or as soon as `go_on` says no.
/// Windows checks the server's certificate, and never goes from https to http.
pub fn get(url: &str, most: u64, to: &mut dyn Write, go_on: &dyn Fn() -> bool) -> Result<(), PlatformError> {
    let (secure, name, port, path) = parts(url).ok_or_else(|| wrong("not an address to trust"))?;
    unsafe {
        let none = PCWSTR::null();
        let access = WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY;
        let session = Handle::new(WinHttpOpen(w!("Kept"), access, none, none, 0))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 15_000)?;
        let server = Handle::new(WinHttpConnect(session.0, &HSTRING::from(name), port, 0))?;
        let flags = if secure { WINHTTP_FLAG_SECURE } else { Default::default() };
        let path = HSTRING::from(path);
        let ask =
            Handle::new(WinHttpOpenRequest(server.0, w!("GET"), &path, none, none, std::ptr::null(), flags))?;
        WinHttpSendRequest(ask.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(ask.0, std::ptr::null_mut())?;
        let (mut status, mut size) = (0u32, 4);
        let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        let at = Some((&raw mut status).cast());
        WinHttpQueryHeaders(ask.0, what, none, at, &mut size, std::ptr::null_mut())?;
        if status != 200 {
            return Err(wrong(format!("the server answered {status}")));
        }
        let (mut part, mut all) = (vec![0u8; 64 << 10], 0);
        loop {
            if !go_on() {
                return Err(wrong("stopped"));
            }
            let mut n = 0;
            WinHttpReadData(ask.0, part.as_mut_ptr().cast(), part.len() as u32, &mut n)?;
            if n == 0 {
                return Ok(());
            }
            all += u64::from(n);
            if all > most {
                return Err(wrong("more than was announced"));
            }
            to.write_all(&part[..n as usize]).map_err(wrong)?;
        }
    }
}

/// Sends a file as a part of a form, and gives the number and text of the answer. `go_on` gets how
/// much has gone, and may stop it. Keys never follow to another address: Windows goes to none.
pub fn send(
    method: &str,
    url: &str,
    headers: &[(String, String)],
    form: &Form,
    file: &mut dyn Read,
    size: u64,
    go_on: &dyn Fn(u64) -> bool,
) -> Result<(u32, String), PlatformError> {
    let (secure, name, port, path) = parts(url).ok_or_else(|| wrong("not an address to trust"))?;
    let whole = (form.before.len() + form.after.len()) as u64 + size;
    let total = u32::try_from(whole).map_err(wrong)?;
    unsafe {
        let none = PCWSTR::null();
        let access = WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY;
        let session = Handle::new(WinHttpOpen(w!("Kept"), access, none, none, 0))?;
        // Some look at the whole file before they answer.
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 30_000, 120_000)?;
        let server = Handle::new(WinHttpConnect(session.0, &HSTRING::from(name), port, 0))?;
        let flags = if secure { WINHTTP_FLAG_SECURE } else { Default::default() };
        let (method, path) = (HSTRING::from(method), HSTRING::from(path));
        let ask =
            Handle::new(WinHttpOpenRequest(server.0, &method, &path, none, none, std::ptr::null(), flags))?;
        let stay = WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes();
        WinHttpSetOption(Some(ask.0), WINHTTP_OPTION_REDIRECT_POLICY, Some(&stay))?;
        let mut lines = format!("Content-Type: {}\r\n", form.kind);
        for (k, v) in headers {
            lines.push_str(&format!("{k}: {v}\r\n"));
        }
        let lines: Vec<u16> = lines.encode_utf16().collect();
        WinHttpSendRequest(ask.0, Some(&lines), None, 0, total, 0)?;
        let write = |bytes: &[u8]| -> Result<(), PlatformError> {
            let mut sent = 0;
            while sent < bytes.len() {
                let (left, mut n) = (&bytes[sent..], 0);
                WinHttpWriteData(ask.0, Some(left.as_ptr().cast()), left.len() as u32, &mut n)?;
                sent += n as usize;
            }
            Ok(())
        };
        write(&form.before)?;
        let (mut part, mut gone) = (vec![0u8; 64 << 10], 0);
        while gone < size {
            if !go_on(gone) {
                return Err(wrong("stopped"));
            }
            let most = part.len().min((size - gone) as usize);
            let n = file.read(&mut part[..most]).map_err(wrong)?;
            if n == 0 {
                return Err(wrong("the file became shorter"));
            }
            write(&part[..n])?;
            gone += n as u64;
        }
        write(&form.after)?;
        go_on(gone);
        WinHttpReceiveResponse(ask.0, std::ptr::null_mut())?;
        let (mut status, mut len) = (0u32, 4);
        let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        let at = Some((&raw mut status).cast());
        WinHttpQueryHeaders(ask.0, what, none, at, &mut len, std::ptr::null_mut())?;
        let mut answer = vec![];
        loop {
            let mut n = 0;
            WinHttpReadData(ask.0, part.as_mut_ptr().cast(), part.len() as u32, &mut n)?;
            // An address needs no more than this.
            if n == 0 || answer.len() > 1 << 20 {
                return Ok((status, String::from_utf8_lossy(&answer).into_owned()));
            }
            answer.extend_from_slice(&part[..n as usize]);
        }
    }
}

/// A file's SHA-256, made while it is written.
pub struct Fingerprint<W> {
    to: W,
    hash: BCRYPT_HASH_HANDLE,
}

impl<W: Write> Fingerprint<W> {
    pub fn new(to: W) -> Result<Self, PlatformError> {
        let mut hash = BCRYPT_HASH_HANDLE::default();
        unsafe { BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut hash, None, None, 0) }.ok()?;
        Ok(Self { to, hash })
    }

    pub fn finish(mut self) -> Result<[u8; 32], PlatformError> {
        self.to.flush().map_err(wrong)?;
        let mut all = [0; 32];
        unsafe { BCryptFinishHash(self.hash, &mut all, 0) }.ok()?;
        Ok(all)
    }
}

impl<W: Write> Write for Fingerprint<W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let n = self.to.write(bytes)?;
        unsafe { BCryptHashData(self.hash, &bytes[..n], 0) }.ok().map_err(std::io::Error::other)?;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.to.flush()
    }
}

impl<W> Drop for Fingerprint<W> {
    fn drop(&mut self) {
        let _ = unsafe { BCryptDestroyHash(self.hash) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_safe_addresses() {
        assert_eq!(parts("https://a.com/b/c?d"), Some((true, "a.com", 443, "/b/c?d".into())));
        assert_eq!(parts("http://127.0.0.1:81"), Some((false, "127.0.0.1", 81, "/".into())));
        for bad in ["http://a.com/b", "ftp://a.com", "a.com", "https://a.com:x/"] {
            assert_eq!(parts(bad), None, "{bad}");
        }
    }

    #[test]
    fn sends_a_form_with_a_file() {
        use std::net::TcpListener;
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/up?a=b", server.local_addr().unwrap());
        let got = std::thread::spawn(move || {
            let (mut s, _) = server.accept().unwrap();
            let (mut all, mut part) = (vec![], [0; 65_536]);
            while !all.ends_with(b"--END--\r\n") {
                let n = s.read(&mut part).unwrap();
                all.extend_from_slice(&part[..n]);
            }
            // The key must not go to where this points.
            s.write_all(
                b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:9/\r\nContent-Length: 2\r\n\r\nhi",
            )
            .unwrap();
            all
        });
        let u = kept_core::links::Service::Catbox.uploader("");
        let clip = vec![7u8; 300_000];
        let seen = std::cell::Cell::new(0);
        let go_on = |n| {
            seen.set(n);
            true
        };
        let headers = [("key".to_string(), "k".to_string())];
        let form = u.form("c.mp4", "END");
        let answer = send("POST", &url, &headers, &form, &mut &clip[..], 300_000, &go_on).unwrap();
        assert_eq!((answer, seen.get()), ((302, "hi".into()), 300_000));
        let all = got.join().unwrap();
        let head = String::from_utf8_lossy(&all[..400]).into_owned();
        assert!(head.starts_with("POST /up?a=b HTTP/1.1\r\n") && head.contains("key: k\r\n"), "{head}");
        let at = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        assert_eq!(all[at..], [&form.before[..], &clip, &form.after].concat());
        let stopped =
            send("POST", "http://127.0.0.1:9/", &headers, &form, &mut &clip[..], 300_000, &|_| false);
        assert!(stopped.is_err());
    }

    #[test]
    fn fingerprint() {
        let mut f = Fingerprint::new(vec![]).unwrap();
        f.write_all(b"a").unwrap();
        f.write_all(b"bc").unwrap();
        let sum = f.finish().unwrap();
        // From the standard itself.
        assert_eq!(sum[..8], [0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea]);
    }
}
