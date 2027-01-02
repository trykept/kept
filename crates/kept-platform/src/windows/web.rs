//! Gets files from the web with what Windows brings, so Kept carries no code for it.

use crate::PlatformError;
use std::ffi::c_void;
use std::io::Write;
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
    fn fingerprint() {
        let mut f = Fingerprint::new(vec![]).unwrap();
        f.write_all(b"a").unwrap();
        f.write_all(b"bc").unwrap();
        let sum = f.finish().unwrap();
        // From the standard itself.
        assert_eq!(sum[..8], [0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea]);
    }
}
