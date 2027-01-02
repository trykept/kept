//! Copies a file on a clipboard of its own, so the user's is never touched.
#![cfg(windows)]

use kept_platform::shell;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::StationsAndDesktops::*;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

#[test]
fn a_copied_file_can_be_pasted() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("My best ñ run.mp4");
    std::fs::write(&file, "x").unwrap();
    let missing = d.path().join("gone.mp4");
    std::thread::spawn(move || unsafe {
        let own = CreateWindowStationW(PCWSTR::null(), 0, 0x37f, None).unwrap();
        SetProcessWindowStation(own).unwrap();
        let desk = CreateDesktopW(w!("test"), None, None, Default::default(), 0x1ff, None).unwrap();
        SetThreadDesktop(desk).unwrap();
        assert!(kept_platform::copy_file(&missing).is_err());
        kept_platform::copy_file(&file).unwrap();
        OpenClipboard(None).unwrap();
        let HANDLE(h) = GetClipboardData(15).unwrap();
        let mut name = [0u16; 600];
        let len = DragQueryFileW(HDROP(h), 0, Some(&mut name)) as usize;
        let _ = CloseClipboard();
        // Windows may write the folder in its long or its short form.
        assert!(String::from_utf16_lossy(&name[..len]).ends_with("My best ñ run.mp4"));
    })
    .join()
    .unwrap();
}

#[test]
fn nothing_is_dropped_once_the_button_is_up() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.mp4");
    std::fs::write(&file, b"clip").unwrap();
    assert!(!kept_platform::drag_file(&file).unwrap());
}

#[test]
fn the_space_on_the_disk_is_known_even_for_a_folder_to_come() {
    let d = tempfile::tempdir().unwrap();
    let (free, all) = shell::disk_space(d.path()).unwrap();
    assert!(0 < free && free < all);
    assert_eq!(shell::disk_space(&d.path().join("not/yet")).unwrap().1, all);
    assert_eq!(shell::disk_space("?:/nowhere".as_ref()), None);
}

#[test]
fn programs_have_an_icon() {
    let windows = std::env::var("SystemRoot").unwrap();
    let (size, pixels) = shell::icon(format!("{windows}/explorer.exe").as_ref(), 32).unwrap();
    assert_eq!((size, pixels.len()), (32, 32 * 32 * 4));
    let (clear, solid) = pixels.as_chunks::<4>().0.iter().fold((0, 0), |(c, s), p| match p[3] {
        0 => (c + 1, s),
        255 => (c, s + 1),
        _ => (c, s),
    });
    assert!(clear > 20 && solid > 200, "{clear} {solid}");
    assert!(shell::icon("C:/nothing.exe".as_ref(), 32).is_none());
}

#[test]
fn icons_are_kept_for_later() {
    use kept_platform::icons;
    let d = tempfile::tempdir().unwrap();
    let windows = std::env::var("SystemRoot").unwrap();
    let all = (icons::SIZE * icons::SIZE * 4) as usize;
    assert!(icons::find(d.path(), "no such app.exe", &[], "").is_none());
    assert_eq!(icons::keep(d.path(), format!("{windows}/regedit.exe").as_ref()).unwrap().len(), all);
    assert_eq!(icons::find(d.path(), "RegEdit.exe", &[], "").unwrap().len(), all);
    // This one runs on every PC.
    assert_eq!(icons::find(d.path(), "explorer.exe", &[], "").unwrap().len(), all);
    assert!(icons::find(d.path(), "../icons/regedit.exe", &[], "").is_none());
}
