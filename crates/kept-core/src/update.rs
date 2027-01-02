//! Whether there is a newer Kept, from what GitHub says about the last one.

use serde::Deserialize;

pub const LATEST: &str = "https://api.github.com/repos/trykept/kept/releases/latest";
/// Nothing from anywhere else is ever run.
pub const DOWNLOADS: &str = "https://github.com/trykept/kept/releases/download/";
pub const INSTALLER: &str = "Kept-Setup.exe";
/// Far more than an installer needs.
const LARGEST: u64 = 500 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    pub version: String,
    pub url: String,
    pub size: u64,
    pub sha256: [u8; 32],
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    digest: Option<String>,
}

/// "v1.2.3" and "1.2.3" are the same. None for anything else.
fn numbers(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.strip_prefix('v').unwrap_or(version).split('.').map(|n| n.parse().ok());
    let all = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(all)
}

fn bytes(hex: &str) -> Option<[u8; 32]> {
    let mut all = [0; 32];
    if hex.len() != 64 || !hex.is_ascii() {
        return None;
    }
    for (b, two) in all.iter_mut().zip(hex.as_bytes().chunks(2)) {
        *b = u8::from_str_radix(std::str::from_utf8(two).ok()?, 16).ok()?;
    }
    Some(all)
}

/// The installer to get, if it is newer than `current`. Without GitHub's fingerprint of the
/// file there is no way to tell whether it arrived whole, so then there is none.
pub fn update(latest: &[u8], current: &str, downloads: &str) -> Option<Update> {
    let r: Release = serde_json::from_slice(latest).ok()?;
    if r.draft || r.prerelease || numbers(&r.tag_name)? <= numbers(current)? {
        return None;
    }
    let a = r.assets.into_iter().find(|a| a.name == INSTALLER)?;
    let sha256 = bytes(a.digest?.strip_prefix("sha256:")?)?;
    let fits = a.browser_download_url.starts_with(downloads) && (1..=LARGEST).contains(&a.size);
    let version = r.tag_name.trim_start_matches('v').to_string();
    fits.then_some(Update { version, url: a.browser_download_url, size: a.size, sha256 })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn says(change: impl FnOnce(&mut serde_json::Value)) -> Option<Update> {
        let mut all = serde_json::json!({
            "tag_name": "v0.10.0", "draft": false, "prerelease": false, "more": 1,
            "assets": [
                { "name": "notes.txt", "browser_download_url": "x", "size": 1, "digest": null },
                { "name": INSTALLER, "browser_download_url": format!("{DOWNLOADS}v0.10.0/{INSTALLER}"),
                  "size": 50, "digest": format!("sha256:{}", "0a".repeat(32)) },
            ],
        });
        change(&mut all);
        update(all.to_string().as_bytes(), "0.9.3", DOWNLOADS)
    }

    #[test]
    fn a_newer_one_is_found() {
        let u = says(|_| ()).unwrap();
        assert_eq!((u.version.as_str(), u.size, u.sha256), ("0.10.0", 50, [10; 32]));
        assert!(u.url.ends_with("v0.10.0/Kept-Setup.exe"));
    }

    #[test]
    fn nothing_older_unfinished_or_odd() {
        for tag in ["v0.9.3", "v0.9.2", "v0.1.99", "nightly", "v1.0", "v1.0.0-beta", "v1.0.0.0"] {
            assert_eq!(says(|r| r["tag_name"] = tag.into()), None, "{tag}");
        }
        assert_eq!(says(|r| r["draft"] = true.into()), None);
        assert_eq!(says(|r| r["prerelease"] = true.into()), None);
        assert_eq!(update(b"{\"message\":\"Not Found\"}", "0.9.3", DOWNLOADS), None);
    }

    #[test]
    fn nothing_that_cannot_be_trusted() {
        let bad = |key: &str, value: serde_json::Value| says(|r| r["assets"][1][key] = value);
        assert_eq!(bad("digest", serde_json::Value::Null), None);
        assert_eq!(bad("digest", "sha256:0a".into()), None);
        assert_eq!(bad("digest", format!("sha256:{}", "é".repeat(32)).into()), None);
        assert_eq!(bad("digest", format!("md5:{}", "0a".repeat(32)).into()), None);
        assert_eq!(bad("browser_download_url", "https://example.com/Kept-Setup.exe".into()), None);
        assert_eq!(
            bad("browser_download_url", "https://github.com/other/kept/releases/download/a".into()),
            None
        );
        assert_eq!(bad("size", 0.into()), None);
        assert_eq!(bad("size", (LARGEST + 1).into()), None);
    }
}
