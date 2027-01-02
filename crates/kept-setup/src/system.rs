//! The places where Windows looks for a program: its list of programs and the start menu.

use std::path::{Path, PathBuf};
use windows::core::{w, Interface, BOOL, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::*;

const PROGRAMS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\";
const AT_START: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

pub type Result<T> = std::result::Result<T, String>;

fn words(e: windows::core::Error) -> String {
    e.message()
}

pub fn set_text(name: &str, value: &str, text: &str) -> Result<()> {
    let data: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let (key, size) = (HSTRING::from(format!("{PROGRAMS}{name}")), size_of_val(&data[..]) as u32);
    let (value, from) = (HSTRING::from(value), Some(data.as_ptr().cast()));
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &key, &value, REG_SZ.0, from, size) }.ok().map_err(words)
}

pub fn set_number(name: &str, value: &str, number: u32) -> Result<()> {
    let (key, value) = (HSTRING::from(format!("{PROGRAMS}{name}")), HSTRING::from(value));
    let from = Some((&raw const number).cast());
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &key, &value, REG_DWORD.0, from, 4) }.ok().map_err(words)
}

pub fn text(name: &str, value: &str) -> Option<String> {
    let (key, value) = (HSTRING::from(format!("{PROGRAMS}{name}")), HSTRING::from(value));
    let mut text = [0u16; 1_024];
    let mut size = size_of_val(&text) as u32;
    let to = Some(text.as_mut_ptr().cast());
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, &key, &value, RRF_RT_REG_SZ, None, to, Some(&mut size)).ok().ok()?;
    }
    let len = text.iter().position(|c| *c == 0)?;
    Some(String::from_utf16_lossy(&text[..len]))
}

/// Takes Kept out of the list of programs, and out of those that start with Windows.
pub fn forget(name: &str) {
    let key = HSTRING::from(format!("{PROGRAMS}{name}"));
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &key);
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, AT_START, &HSTRING::from(name));
    }
}

/// A shortcut, such as those of the start menu.
pub fn shortcut(at: &Path, program: &Path) -> Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let make = || {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(program))?;
            if let Some(dir) = program.parent() {
                link.SetWorkingDirectory(&HSTRING::from(dir))?;
            }
            link.cast::<IPersistFile>()?.Save(&HSTRING::from(at), true)
        };
        make().map_err(words)
    }
}

/// The windows of Kept's recorder and of Kept's own window, each with its process.
struct Search<'a> {
    folder: &'a Path,
    class: &'a str,
    found: Vec<(HWND, u32)>,
}

unsafe extern "system" fn look(w: HWND, search: LPARAM) -> BOOL {
    let search = &mut *(search.0 as *mut Search);
    let mut name = [0u16; 64];
    let len = GetClassNameW(w, &mut name).max(0) as usize;
    let class = String::from_utf16_lossy(&name[..len]);
    let recorder = class == search.class;
    // Kept's window shares the name of its class with other programs.
    if recorder || class == "Window Class" {
        let mut pid = 0;
        GetWindowThreadProcessId(w, Some(&mut pid));
        let path = kept_platform::process_path(pid).unwrap_or_default();
        let file = path.file_name().unwrap_or_default();
        let ours = if recorder { file == "kept.exe" } else { file == "kept-library.exe" };
        if ours && (recorder || path.parent() == Some(search.folder)) {
            search.found.push((w, pid));
        }
    }
    true.into()
}

/// Asks Kept to close, as when the user closes it. Returns the processes that will end.
pub fn ask_to_close(folder: &Path, class: &str) -> Vec<u32> {
    let mut s = Search { folder, class, found: vec![] };
    unsafe {
        let _ = EnumWindows(Some(look), LPARAM(&raw mut s as isize));
        for (w, _) in &s.found {
            let _ = PostMessageW(Some(*w), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
    s.found.into_iter().map(|(_, pid)| pid).collect()
}

/// Moves a file away that Windows does not let go of yet. Even a program that runs can be moved.
pub fn put_away(file: &Path) -> std::io::Result<()> {
    if !file.exists() {
        return Ok(());
    }
    std::fs::remove_file(file).or_else(|_| {
        let n = std::time::UNIX_EPOCH.elapsed().map_or(0, |t| t.as_nanos());
        let name = format!("kept-old-{n}.tmp");
        std::fs::rename(file, std::env::temp_dir().join(&name))
            .or_else(|_| std::fs::rename(file, file.with_file_name(&name)))
    })
}

/// Deletes what `put_away` moved there before, now that nothing runs it.
pub fn empty_temp() {
    for e in std::fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("kept-old-") && name.ends_with(".tmp") {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

pub fn temp(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("{name}-{}", std::process::id()))
}
