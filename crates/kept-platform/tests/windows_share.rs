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
