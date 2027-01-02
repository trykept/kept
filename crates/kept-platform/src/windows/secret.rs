//! Hides the user's keys, so that only their own Windows account can read them.

use windows::core::PCWSTR;
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::*;

/// None when Windows cannot do it, and then the key must not be kept.
pub fn hide(text: &str) -> Option<Vec<u8>> {
    with(text.as_bytes(), |from, to| unsafe {
        CryptProtectData(from, PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, to)
    })
}

/// None for something from another account or PC.
pub fn show(hidden: &[u8]) -> Option<String> {
    let bytes = with(hidden, |from, to| unsafe {
        CryptUnprotectData(from, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, to)
    })?;
    String::from_utf8(bytes).ok()
}

type Blob = CRYPT_INTEGER_BLOB;

fn with(bytes: &[u8], f: impl Fn(&Blob, &mut Blob) -> windows::core::Result<()>) -> Option<Vec<u8>> {
    let from = Blob { cbData: bytes.len() as u32, pbData: bytes.as_ptr().cast_mut() };
    let mut to = Blob::default();
    f(&from, &mut to).ok()?;
    let out = unsafe { std::slice::from_raw_parts(to.pbData, to.cbData as usize) }.to_vec();
    unsafe { LocalFree(Some(HLOCAL(to.pbData.cast()))) };
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comes_back_and_cannot_be_read_meanwhile() {
        let hidden = hide("my key").unwrap();
        assert!(!hidden.windows(6).any(|w| w == b"my key"));
        assert_eq!(show(&hidden).as_deref(), Some("my key"));
        assert_eq!(show(b"something else"), None);
    }
}
