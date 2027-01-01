//! Gives a file to other programs, by copying it or by dragging it.

use crate::PlatformError;
use std::path::Path;
use windows::core::HSTRING;
use windows::Win32::System::Com::IDataObject;
use windows::Win32::System::Ole::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON};

/// The file as Explorer itself would give it.
fn data(file: &Path) -> windows::core::Result<IDataObject> {
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(file), None)?;
        item.BindToHandler(None, &BHID_DataObject)
    }
}

/// Puts a file on the clipboard, so Ctrl+V sends it. It stays there after Kept closes. Needs the
/// window's thread.
pub fn copy_file(file: &Path) -> Result<(), PlatformError> {
    unsafe {
        OleInitialize(None)?;
        OleSetClipboard(&data(file)?)?;
        Ok(OleFlushClipboard()?)
    }
}

/// Lets the user drag a file to another program, and returns once it is dropped. True when a
/// program took it. Needs the window's thread, with the mouse button down.
pub fn drag_file(file: &Path) -> Result<bool, PlatformError> {
    unsafe {
        // Windows would take a button that is already up for a drop, wherever the mouse is.
        let button = if GetSystemMetrics(SM_SWAPBUTTON) != 0 { VK_RBUTTON } else { VK_LBUTTON };
        if GetAsyncKeyState(button.0.into()) >= 0 {
            return Ok(false);
        }
        OleInitialize(None)?;
        Ok(SHDoDragDrop(None, &data(file)?, None, DROPEFFECT_COPY)? != DROPEFFECT_NONE)
    }
}
