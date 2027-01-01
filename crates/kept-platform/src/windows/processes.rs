//! Which program a process belongs to.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, FILETIME, WAIT_TIMEOUT};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Threading::*;

pub fn process_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut name = [0u16; 1_024];
        let mut len = name.len() as u32;
        let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(name.as_mut_ptr()), &mut len);
        let _ = CloseHandle(h);
        r.ok()?;
        Some(String::from_utf16_lossy(&name[..len as usize]).into())
    }
}

pub fn process_is_running(pid: u32) -> bool {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else {
            // Protected processes cannot be opened, but their name can still be read.
            return process_path(pid).is_some();
        };
        let running = WaitForSingleObject(h, 0) == WAIT_TIMEOUT;
        let _ = CloseHandle(h);
        running
    }
}

/// A program's file name without the extension, in lower case.
pub fn stem(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// When a process started. Only useful for comparing with another.
pub fn process_started(pid: u32) -> Option<u64> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut t = [FILETIME::default(); 4];
        let [start, exit, kernel, user] = &mut t;
        let r = GetProcessTimes(h, start, exit, kernel, user);
        let _ = CloseHandle(h);
        r.ok()?;
        Some(u64::from(t[0].dwHighDateTime) << 32 | u64::from(t[0].dwLowDateTime))
    }
}

/// Every process, by number: its parent and its program.
#[derive(Default)]
pub struct Processes(HashMap<u32, (u32, String)>);

/// Shows web pages inside other apps, which are the ones the user knows.
const WEB_HELPER: &str = "msedgewebview2";

impl Processes {
    pub fn now() -> Self {
        let mut out = HashMap::new();
        unsafe {
            let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return Self::default() };
            let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut more = Process32FirstW(list, &mut e);
            while more.is_ok() {
                let len = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
                let name = stem(Path::new(&String::from_utf16_lossy(&e.szExeFile[..len])));
                out.insert(e.th32ProcessID, (e.th32ParentProcessID, name));
                more = Process32NextW(list, &mut e);
            }
            let _ = CloseHandle(list);
        }
        Self(out)
    }

    /// Any process of a program, by its name without the extension in lower case.
    pub fn find(&self, name: &str) -> Option<u32> {
        self.0.iter().find(|(_, (_, n))| n == name).map(|(pid, _)| *pid)
    }

    pub fn name(&self, pid: u32) -> Option<&str> {
        self.0.get(&pid).map(|(_, name)| name.as_str())
    }

    /// Follows parents upwards while they are the same program. Browsers and chat apps play
    /// sound from helper processes, and all of them should share one track.
    pub fn root(&self, pid: u32) -> u32 {
        let mut root = pid;
        // The limit guards against loops, since Windows reuses process numbers.
        for _ in 0..16 {
            let Some((parent, name)) = self.0.get(&root) else { break };
            match self.name(*parent) {
                Some(p) if *parent != 0 && *parent != root && (p == name || name == WEB_HELPER) => {
                    root = *parent;
                }
                _ => break,
            }
        }
        root
    }

    /// Everything a process started, and everything those started.
    pub fn descendants(&self, pid: u32) -> Vec<u32> {
        let mut out = vec![pid];
        let mut at = 0;
        while let Some(&p) = out.get(at) {
            let children = self.0.iter().filter(|(c, (parent, _))| *parent == p && **c != 0);
            let new: Vec<_> = children.map(|(c, _)| *c).filter(|c| !out.contains(c)).collect();
            out.extend(new);
            at += 1;
        }
        out.remove(0);
        out
    }
}

/// The name a program gives itself, such as "Google Chrome".
pub fn program_name(path: &Path) -> String {
    described_name(path).unwrap_or_else(|| {
        path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Unknown app".into())
    })
}

fn described_name(path: &Path) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        let size = GetFileVersionInfoSizeW(PCWSTR(wide.as_ptr()), None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(PCWSTR(wide.as_ptr()), None, size, data.as_mut_ptr().cast()).ok()?;
        let (mut at, mut len) = (std::ptr::null_mut(), 0);
        let found = VerQueryValueW(data.as_ptr().cast(), w!("\\VarFileInfo\\Translation"), &mut at, &mut len);
        if !found.as_bool() || len < 4 {
            return None;
        }
        let (language, page) =
            ((at as *const u16).read_unaligned(), (at as *const u16).add(1).read_unaligned());
        let key = format!("\\StringFileInfo\\{language:04x}{page:04x}\\FileDescription\0");
        let key: Vec<u16> = key.encode_utf16().collect();
        if !VerQueryValueW(data.as_ptr().cast(), PCWSTR(key.as_ptr()), &mut at, &mut len).as_bool() {
            return None;
        }
        let text = std::slice::from_raw_parts(at as *const u16, len as usize);
        let text = String::from_utf16_lossy(text);
        let text = text.trim_matches(['\0', ' ']);
        (!text.is_empty()).then(|| text.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn processes() -> Processes {
        let all = [
            (1, 0, "explorer"),
            (2, 1, "teams"),
            (3, 2, WEB_HELPER),
            (4, 3, WEB_HELPER),
            (5, 1, "steam"),
            (6, 5, "dota2"),
            (7, 6, "dota2"),
            // Process numbers can be reused, so parents can form a loop.
            (8, 9, "loop"),
            (9, 8, "loop"),
        ];
        Processes(all.into_iter().map(|(pid, parent, name)| (pid, (parent, name.to_string()))).collect())
    }

    #[test]
    fn helpers_belong_to_the_app_that_started_them() {
        let p = processes();
        assert_eq!([p.root(4), p.root(2), p.root(7), p.root(6), p.root(99)], [2, 2, 6, 6, 99]);
        p.root(8);
    }

    #[test]
    fn descendants_include_every_level() {
        let p = processes();
        let mut d = p.descendants(5);
        d.sort();
        assert_eq!(d, [6, 7]);
        assert_eq!(p.descendants(8), [9]);
        assert!(p.descendants(7).is_empty());
    }
}
