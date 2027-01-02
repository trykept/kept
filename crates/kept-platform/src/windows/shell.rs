//! Small things that Windows does for the user.

use crate::PlatformError;
use kept_core::texts;
use std::path::{Path, PathBuf};
use windows::core::{w, HSTRING};
use windows::Win32::Globalization::{GetUserDefaultUILanguage, LCIDToLocaleName};
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Opens a file or folder, or starts a program.
pub fn open(path: &Path) {
    let path = HSTRING::from(path);
    unsafe { ShellExecuteW(None, w!("open"), &path, None, None, SW_SHOWNORMAL) };
}

/// Opens the folder with this file selected.
pub fn show_in_folder(file: &Path) -> Result<(), PlatformError> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let item = ILCreateFromPathW(&HSTRING::from(file));
        if item.is_null() {
            return Err(PlatformError::Os(format!("{} was not found", file.display())));
        }
        let result = SHOpenFolderAndSelectItems(item, None, 0);
        ILFree(Some(item));
        Ok(result?)
    }
}

/// Moves a file to the Recycle Bin. Fails, and leaves the file, where there is no Recycle Bin.
pub fn recycle(file: &Path) -> Result<(), PlatformError> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let work: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        // Without a warning Windows would delete for good what does not fit in the bin.
        let flags = FOF_ALLOWUNDO | FOF_NOERRORUI | FOF_SILENT | FOF_WANTNUKEWARNING;
        work.SetOperationFlags(flags | FOFX_RECYCLEONDELETE)?;
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(file), None)?;
        work.DeleteItem(&item, None)?;
        work.PerformOperations()?;
        if work.GetAnyOperationsAborted()?.as_bool() || file.exists() {
            return Err(PlatformError::Os("the file could not go to the Recycle Bin".into()));
        }
        Ok(())
    }
}

/// The place in `texts::LANGUAGES` of the one wanted, or of Windows' own. English when Kept has neither.
pub fn language(wanted: &str) -> usize {
    let system = || {
        let mut name = [0; 85];
        let len = unsafe { LCIDToLocaleName(GetUserDefaultUILanguage().into(), Some(&mut name), 0) };
        texts::find(&String::from_utf16_lossy(&name[..(len.max(1) - 1) as usize]))
    };
    texts::find(wanted).or_else(system).unwrap_or(0)
}

/// Brings a window of another program to the front. False when there is none.
pub fn bring_forward(class: &str, title: &str) -> bool {
    unsafe {
        let Ok(w) = FindWindowW(&HSTRING::from(class), &HSTRING::from(title)) else { return false };
        if IsIconic(w).as_bool() {
            let _ = ShowWindow(w, SW_RESTORE);
        }
        let _ = SetForegroundWindow(w);
        true
    }
}

/// Whether another program shows a window like this.
pub fn is_open(class: &str, title: &str) -> bool {
    unsafe { FindWindowW(&HSTRING::from(class), &HSTRING::from(title)).is_ok() }
}

/// Whether something fills the screen, such as a game or a film.
pub fn full_screen() -> bool {
    let state = unsafe { SHQueryUserNotificationState() };
    state.is_ok_and(|s| [QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN, QUNS_PRESENTATION_MODE].contains(&s))
}

/// Asks another program to close its windows of this kind, as when the user closes them.
pub fn close_windows(program: &Path, class: &str) {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    struct Search<'a>(&'a Path, &'a str);
    unsafe extern "system" fn look(w: HWND, search: LPARAM) -> BOOL {
        let s = &*(search.0 as *const Search);
        let mut name = [0u16; 64];
        let len = GetClassNameW(w, &mut name).max(0) as usize;
        let mut pid = 0;
        GetWindowThreadProcessId(w, Some(&mut pid));
        if String::from_utf16_lossy(&name[..len]) == s.1 && super::process_path(pid).as_deref() == Some(s.0) {
            let _ = PostMessageW(Some(w), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        true.into()
    }
    let s = Search(program, class);
    let _ = unsafe { EnumWindows(Some(look), LPARAM(&raw const s as isize)) };
}

/// Whether the user is in one of this program's windows.
pub fn in_front() -> bool {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    pid == std::process::id()
}

/// Whether the user wants things to move. Windows has a switch for it.
pub fn animates() -> bool {
    let mut on = windows::core::BOOL(1);
    let to = Some((&raw mut on).cast());
    let known = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, to, Default::default()) };
    known.is_err() || on.as_bool()
}

/// The title of another program's window. None when there is no such window.
pub fn window_title(class: &str) -> Option<String> {
    unsafe {
        let w = FindWindowW(&HSTRING::from(class), None).ok()?;
        let mut text = [0u16; 512];
        let len = GetWindowTextW(w, &mut text);
        Some(String::from_utf16_lossy(&text[..len.max(0) as usize]))
    }
}

/// Hands a text to another program's window. Does not wait for long, nor fail when it is gone.
pub fn tell(class: &str, text: &str) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::System::DataExchange::COPYDATASTRUCT;
    unsafe {
        let Ok(w) = FindWindowW(&HSTRING::from(class), None) else { return };
        let data = COPYDATASTRUCT { dwData: 1, cbData: text.len() as u32, lpData: text.as_ptr() as *mut _ };
        let at = LPARAM(&raw const data as isize);
        SendMessageTimeoutW(w, WM_COPYDATA, WPARAM(0), at, SMTO_ABORTIFHUNG, 200, None);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Folder,
    Program,
    /// What an uploader gives its users for ShareX.
    Sharex,
}

/// Asks the user for a folder or a program. None when they change their mind. Blocks, so it
/// needs a thread of its own.
pub fn pick(what: Pick) -> Option<PathBuf> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let ask: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
        match what {
            Pick::Folder => {
                let options = ask.GetOptions().ok()?;
                ask.SetOptions(options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
            }
            Pick::Sharex => {
                let kind = COMDLG_FILTERSPEC { pszName: w!("*.sxcu"), pszSpec: w!("*.sxcu;*.json") };
                ask.SetFileTypes(&[kind]).ok()?;
            }
            Pick::Program => {
                let kind = COMDLG_FILTERSPEC { pszName: w!("*.exe"), pszSpec: w!("*.exe") };
                ask.SetFileTypes(&[kind]).ok()?;
            }
        }
        ask.Show(Some(GetForegroundWindow())).ok()?;
        let raw = ask.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = raw.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(raw.0 as *const _));
        path
    }
}

/// Keeps the PC and its screen from going to sleep, for as long as this thread runs.
pub fn stay_awake(on: bool) {
    use windows::Win32::System::Power::*;
    let more = if on { ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED } else { Default::default() };
    unsafe { SetThreadExecutionState(ES_CONTINUOUS | more) };
}

/// Gives this thread's windows round corners. Windows 11 makes them square again while maximized, and
/// Windows 10 always leaves them square. False while this thread shows no window yet.
pub fn round_corners() -> bool {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::Graphics::Dwm::*;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    unsafe extern "system" fn round(w: HWND, shown: LPARAM) -> BOOL {
        if !IsWindowVisible(w).as_bool() {
            return true.into();
        }
        *(shown.0 as *mut bool) = true;
        let how = DWMWCP_ROUND;
        let size = size_of_val(&how) as u32;
        let _ = DwmSetWindowAttribute(w, DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const how).cast(), size);
        true.into()
    }
    let mut shown = false;
    let _ = unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(round), LPARAM(&raw mut shown as isize)) };
    shown
}

/// Free and whole bytes of the disk that holds a folder, which may not exist yet.
pub fn disk_space(folder: &Path) -> Option<(u64, u64)> {
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let there = folder.ancestors().find(|p| p.is_dir())?;
    let (mut free, mut all) = (0, 0);
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(there), Some(&mut free), Some(&mut all), None).ok()? };
    Some((free, all))
}

/// A program's own icon: its width, and its pixels as red, green, blue and how solid they are.
pub fn icon(program: &Path, size: u32) -> Option<(u32, Vec<u8>)> {
    use windows::Win32::Graphics::Gdi::*;
    unsafe {
        let (mut icon, mut id) = ([HICON::default()], 0);
        let mut path = [0u16; 260];
        for (to, from) in path[..259].iter_mut().zip(HSTRING::from(program).iter()) {
            *to = *from;
        }
        let found =
            PrivateExtractIconsW(&path, 0, size as i32, size as i32, Some(&mut icon), Some(&mut id), 0);
        if found != 1 || icon[0].is_invalid() {
            return None;
        }
        let mut parts = ICONINFO::default();
        let known = GetIconInfo(icon[0], &mut parts).is_ok();
        let _ = DestroyIcon(icon[0]);
        if !known {
            return None;
        }
        let mut shape = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size as i32,
                biHeight: -(size as i32),
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut read = |bitmap: HBITMAP| {
            let mut out = vec![0u8; (size * size * 4) as usize];
            let screen = GetDC(None);
            let to = Some(out.as_mut_ptr().cast());
            let rows = GetDIBits(screen, bitmap, 0, size, to, &mut shape, DIB_RGB_COLORS);
            ReleaseDC(None, screen);
            (rows == size as i32).then_some(out)
        };
        let (colors, mask) = (read(parts.hbmColor), read(parts.hbmMask));
        let _ = DeleteObject(parts.hbmColor.into());
        let _ = DeleteObject(parts.hbmMask.into());
        let (mut colors, mask) = (colors?, mask?);
        // Old icons say what is clear in a second picture.
        let old = colors.as_chunks::<4>().0.iter().all(|p| p[3] == 0);
        for (p, m) in colors.as_chunks_mut::<4>().0.iter_mut().zip(mask.as_chunks::<4>().0) {
            p.swap(0, 2);
            if old {
                p[3] = if m[0] == 0 { 255 } else { 0 };
            }
        }
        Some((size, colors))
    }
}

/// The date and time here, as in "2027-01-01 21:30:05".
pub fn now() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}
