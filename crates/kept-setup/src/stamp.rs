//! Gives a finished program its icon, its version and its manifest, without a resource compiler.

use std::path::Path;
use windows::core::{Result, HSTRING, PCWSTR};
use windows::Win32::System::LibraryLoader::*;

const ICON: u16 = 3;
const ICONS: u16 = 14;
const VERSION: u16 = 16;
const MANIFEST: u16 = 24;
const ENGLISH: u16 = 0x0409;

/// The user's own rights are enough, and the program knows today's Windows and its sharp screens.
const ABOUT: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
<trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security></trustInfo>
<compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application><supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/></application></compatibility>
<application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings><dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness><longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware></windowsSettings></application>
</assembly>"#;

/// One block of the version's tree: a name, a value, and more blocks.
fn block(name: &str, value: &[u8], text: bool, inside: &[Vec<u8>]) -> Vec<u8> {
    let even = |b: &mut Vec<u8>| b.resize(b.len().next_multiple_of(4), 0);
    let units = if text { value.len() / 2 } else { value.len() } as u16;
    let mut b = vec![0, 0];
    b.extend(units.to_le_bytes());
    b.extend(u16::from(text).to_le_bytes());
    b.extend(name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    even(&mut b);
    b.extend(value);
    for i in inside {
        even(&mut b);
        b.extend(i);
    }
    let len = b.len() as u16;
    b[..2].copy_from_slice(&len.to_le_bytes());
    b
}

fn version(about: &str) -> Vec<u8> {
    let number = |s: &str| s.parse::<u32>().unwrap_or(0);
    let (major, minor) = (number(env!("CARGO_PKG_VERSION_MAJOR")), number(env!("CARGO_PKG_VERSION_MINOR")));
    let (high, low) = (major << 16 | minor, number(env!("CARGO_PKG_VERSION_PATCH")) << 16);
    let fixed = [0xfeef_04bd, 0x1_0000, high, low, high, low, 0x3f, 0, 0x4_0004, 1, 0, 0, 0];
    let fixed: Vec<u8> = fixed.iter().flat_map(|n: &u32| n.to_le_bytes()).collect();
    let text = |name: &str, value: &str| {
        let value: Vec<u8> = value.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        block(name, &value, true, &[])
    };
    let number = env!("CARGO_PKG_VERSION");
    let texts = [
        text("CompanyName", "Kept"),
        text("FileDescription", about),
        text("FileVersion", number),
        text("LegalCopyright", "GPL-3.0-or-later"),
        text("ProductName", "Kept"),
        text("ProductVersion", number),
    ];
    let texts = block("StringFileInfo", &[], true, &[block("040904B0", &[], true, &texts)]);
    let language = block("Translation", &[0x09, 0x04, 0xb0, 0x04], false, &[]);
    block("VS_VERSION_INFO", &fixed, false, &[texts, block("VarFileInfo", &[], true, &[language])])
}

pub fn stamp(program: &Path, icon: &[u8], about: &str) -> Result<()> {
    unsafe {
        let to = BeginUpdateResourceW(&HSTRING::from(program), false)?;
        let put = |kind: u16, name: u16, data: &[u8]| {
            let id = |n: u16| PCWSTR(n as usize as *const u16);
            let (from, len) = (Some(data.as_ptr().cast()), data.len() as u32);
            UpdateResourceW(to, id(kind), id(name), ENGLISH, from, len)
        };
        // The file's list of pictures becomes one that names them, instead of saying where they start.
        let count = u16::from_le_bytes([icon[4], icon[5]]);
        let mut list = icon[..6].to_vec();
        for n in 0..count {
            let e = &icon[6 + 16 * usize::from(n)..][..16];
            let at = |i: usize| u32::from_le_bytes([e[i], e[i + 1], e[i + 2], e[i + 3]]) as usize;
            put(ICON, n + 1, &icon[at(12)..at(12) + at(8)])?;
            list.extend(&e[..12]);
            list.extend((n + 1).to_le_bytes());
        }
        put(ICONS, 1, &list)?;
        put(VERSION, 1, &version(about))?;
        put(MANIFEST, 1, ABOUT.as_bytes())?;
        EndUpdateResourceW(to, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_gets_its_icon() {
        let d = tempfile::tempdir().unwrap();
        let program = d.path().join("a.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
        assert!(kept_platform::shell::icon(&program, 32).is_none());
        let icon = include_bytes!("../../kept-recorder/assets/tray.ico");
        stamp(&program, icon, "Kept").unwrap();
        let (size, dots) = kept_platform::shell::icon(&program, 32).unwrap();
        assert!(size == 32 && dots.iter().any(|d| *d != 0));
        // It still runs.
        assert!(std::process::Command::new(&program).arg("--list").output().unwrap().status.success());
    }
}
