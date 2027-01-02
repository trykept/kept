//! The apps on this PC, with their names and pictures, for choosing among them.

use super::processes::{process_path, program_name, stem};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use windows::core::{Interface, BOOL, GUID, PWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, PROPERTYKEY, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// The program behind an app.
const TARGET: PROPERTYKEY = key(0xB9B4B3FC_2B51_4A42_B5D8_324146AFCF25, 2);
const ARGUMENTS: PROPERTYKEY = key(0x436F2667_14E2_4FEB_B30A_146C53B5B674, 100);
/// Where an app from Microsoft's store is.
const PACKAGE: PROPERTYKEY = key(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3, 15);

const fn key(id: u128, pid: u32) -> PROPERTYKEY {
    PROPERTYKEY { fmtid: GUID::from_u128(id), pid }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledApp {
    pub name: String,
    /// Its program without ".exe", in lower case.
    pub program: String,
    /// `icons::SIZE` squared pixels: red, green, blue and how solid they are. None without one.
    pub icon: Option<Vec<u8>>,
}

/// Every app in the start menu, and those with a window now. Takes a moment, so not for the
/// window's own thread.
pub fn installed_apps() -> Vec<InstalledApp> {
    let mut all: Vec<InstalledApp> = vec![];
    let mut add = |name: String, program: String, icon: &dyn Fn() -> Option<Vec<u8>>| {
        if !program.is_empty() && !is_tool(&name, &program) && !all.iter().any(|a| a.program == program) {
            all.push(InstalledApp { name, program, icon: icon() });
        }
    };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        for item in start_menu().unwrap_or_default() {
            let Some(name) = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok().and_then(|t| text(t)) else {
                continue;
            };
            let read = |key: &PROPERTYKEY| item.GetString(key).ok().and_then(|t| text(t));
            let Some(program) = program(read(&TARGET), read(&ARGUMENTS), read(&PACKAGE)) else { continue };
            add(name, program, &|| picture(&item));
        }
    }
    for path in with_windows() {
        add(program_name(&path), stem(&path), &|| {
            super::shell::icon(&path, super::icons::SIZE).map(|(_, pixels)| pixels)
        });
    }
    all.sort_by_key(|a| a.name.to_lowercase());
    all
}

/// Things that come with apps or with Windows, and are none.
fn is_tool(name: &str, program: &str) -> bool {
    let name = name.to_lowercase();
    ["uninstall", "desinstal", "deinstall"].iter().any(|u| name.contains(u))
        || ["unins000", "cmd", "powershell", "mmc", "control", "rundll32", "msiexec", "explorer", "kept"]
            .contains(&program)
        || program.starts_with("kept-")
}

fn program(target: Option<String>, arguments: Option<String>, package: Option<String>) -> Option<String> {
    if let Some(t) = target.filter(|t| t.to_lowercase().ends_with(".exe")) {
        let started = arguments.as_deref().and_then(started);
        return Some(started.unwrap_or_else(|| stem(Path::new(&t))));
    }
    let manifest = std::fs::read_to_string(Path::new(&package?).join("AppxManifest.xml")).ok()?;
    let exe = manifest.split("Executable=\"").nth(1)?.split('"').next()?;
    Some(stem(Path::new(exe)))
}

/// Discord and others are started by their updater, which is told the real program.
fn started(arguments: &str) -> Option<String> {
    let name = arguments.split("--processStart").nth(1)?.trim_start_matches(['=', ' ', '"']);
    let end = name.to_lowercase().find(".exe")?;
    name.get(..end).map(str::to_lowercase)
}

unsafe fn start_menu() -> windows::core::Result<Vec<IShellItem2>> {
    let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
    let list: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
    let mut all = vec![];
    loop {
        let mut one = [None];
        if list.Next(&mut one, None).is_err() {
            break;
        }
        let Some(item) = one[0].take() else { break };
        all.extend(item.cast());
    }
    Ok(all)
}

unsafe fn text(t: PWSTR) -> Option<String> {
    let s = t.to_string().ok();
    CoTaskMemFree(Some(t.0 as *const c_void));
    s.filter(|s| !s.is_empty())
}

/// An app's picture, as the start menu shows it.
unsafe fn picture(item: &IShellItem2) -> Option<Vec<u8>> {
    let side = super::icons::SIZE as i32;
    let maker: IShellItemImageFactory = item.cast().ok()?;
    let bitmap = maker.GetImage(SIZE { cx: side, cy: side }, SIIGBF_ICONONLY).ok()?;
    let mut shape = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: side,
            biHeight: -side,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut out = vec![0u8; (side * side * 4) as usize];
    let screen = GetDC(None);
    let to = Some(out.as_mut_ptr().cast());
    let rows = GetDIBits(screen, bitmap, 0, side as u32, to, &mut shape, DIB_RGB_COLORS);
    ReleaseDC(None, screen);
    let _ = DeleteObject(bitmap.into());
    if rows != side {
        return None;
    }
    for p in out.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
        // The colours come already mixed with how solid they are.
        let solid = u32::from(p[3]);
        for c in &mut p[..3] {
            *c = (u32::from(*c) * 255).checked_div(solid).unwrap_or(0).min(255) as u8;
        }
    }
    Some(out)
}

/// The programs that have a window with a title.
fn with_windows() -> Vec<PathBuf> {
    unsafe extern "system" fn one(window: HWND, to: LPARAM) -> BOOL {
        let mut pid = 0;
        if IsWindowVisible(window).as_bool() && GetWindowTextLengthW(window) > 0 {
            GetWindowThreadProcessId(window, Some(&mut pid));
            (*(to.0 as *mut Vec<u32>)).push(pid);
        }
        true.into()
    }
    let mut pids: Vec<u32> = vec![];
    let _ = unsafe { EnumWindows(Some(one), LPARAM(&raw mut pids as isize)) };
    pids.sort_unstable();
    pids.dedup();
    let windows = std::env::var("SystemRoot").unwrap_or_default().to_lowercase();
    let own = |p: &PathBuf| !p.to_string_lossy().to_lowercase().starts_with(&windows);
    pids.into_iter().filter_map(process_path).filter(own).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_program_behind_an_app() {
        let some = |t: &str| Some(t.to_string());
        let updater = some(r"C:\x\Discord\Update.exe");
        assert_eq!(program(updater, some("--processStart Discord.exe"), None), some("discord"));
        assert_eq!(program(some(r"C:\x\Spotify.exe"), None, None), some("spotify"));
        assert_eq!(program(some("https://example.com"), None, None), None);
        let d = tempfile::tempdir().unwrap();
        let about = r#"<Application Id="App" Executable="bin\WhatsApp.exe">"#;
        std::fs::write(d.path().join("AppxManifest.xml"), about).unwrap();
        assert_eq!(program(None, None, some(&d.path().to_string_lossy())), some("whatsapp"));
    }

    #[test]
    fn finds_the_apps_on_this_pc() {
        let all = installed_apps();
        assert!(!all.is_empty());
        let side = super::super::icons::SIZE as usize;
        assert!(all.iter().filter_map(|a| a.icon.as_ref()).all(|i| i.len() == side * side * 4));
        assert!(all.iter().any(|a| a.icon.is_some()));
    }
}
