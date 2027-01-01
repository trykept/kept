//! A hidden window that receives everything: hotkeys, the tray, timers, and commands
//! from a second copy of the program.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::time::Instant;
use windows::core::{w, Result, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Debug, Clone)]
pub enum Event {
    /// Counted from zero, in the order of the settings file.
    Hotkey {
        index: usize,
        at: Instant,
    },
    /// Another copy asked for a clip.
    Save {
        seconds: Option<u32>,
        at: Instant,
    },
    /// Another copy was started without a command.
    StartedAgain,
    TrayClicked,
    /// Windows' taskbar restarted and forgot the tray icon.
    TaskbarRestarted,
    Timer(usize),
}

pub(crate) const WM_TRAY: u32 = WM_APP + 1;
const WM_SAVE: u32 = WM_APP + 2;
const WM_STARTED: u32 = WM_APP + 3;

thread_local! {
    static EVENTS: RefCell<VecDeque<Event>> = const { RefCell::new(VecDeque::new()) };
    static TASKBAR: u32 = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
}

unsafe extern "system" fn on_message(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let at = Instant::now();
    let event = match message {
        WM_HOTKEY => Event::Hotkey { index: w.0, at },
        WM_SAVE => Event::Save { seconds: u32::try_from(w.0).ok().filter(|s| *s > 0), at },
        WM_STARTED => Event::StartedAgain,
        WM_TRAY if matches!(l.0 as u32, WM_LBUTTONUP | WM_RBUTTONUP) => Event::TrayClicked,
        WM_TIMER => Event::Timer(w.0),
        m if m == TASKBAR.with(|t| *t) => Event::TaskbarRestarted,
        _ => return DefWindowProcW(window, message, w, l),
    };
    EVENTS.with_borrow_mut(|e| e.push_back(event));
    // Messages from other programs do not end the wait in `next_event` by themselves.
    let _ = PostMessageW(Some(window), WM_NULL, WPARAM(0), LPARAM(0));
    LRESULT(1)
}

pub struct Window(HWND);

impl Window {
    /// `class` also serves as the name other copies look for.
    pub fn new(class: &str) -> Result<Self> {
        let name = HSTRING::from(class);
        unsafe {
            let module: HINSTANCE = GetModuleHandleW(None)?.into();
            let c = WNDCLASSW {
                lpfnWndProc: Some(on_message),
                hInstance: module,
                lpszClassName: windows::core::PCWSTR(name.as_ptr()),
                ..Default::default()
            };
            RegisterClassW(&c);
            let style = WS_OVERLAPPED;
            let w = CreateWindowExW(
                Default::default(),
                &name,
                w!("Kept"),
                style,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(module),
                None,
            )?;
            Ok(Self(w))
        }
    }

    /// Other programs can read the title without waiting for this one.
    pub fn set_title(&self, title: &str) {
        let _ = unsafe { SetWindowTextW(self.0, &HSTRING::from(title)) };
    }

    pub fn handle(&self) -> HWND {
        self.0
    }

    /// Waits for something to happen. Returns None when the program should end.
    pub fn next_event(&self) -> Option<Event> {
        loop {
            if let Some(e) = EVENTS.with_borrow_mut(VecDeque::pop_front) {
                return Some(e);
            }
            let mut m = MSG::default();
            unsafe {
                if GetMessageW(&mut m, None, 0, 0).0 <= 0 {
                    return None;
                }
                DispatchMessageW(&m);
            }
        }
    }

    pub fn start_timer(&self, id: usize, milliseconds: u32) {
        unsafe { SetTimer(Some(self.0), id, milliseconds, None) };
    }

    pub fn stop_timer(&self, id: usize) {
        let _ = unsafe { KillTimer(Some(self.0), id) };
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

fn send(class: &str, message: u32, value: usize) -> bool {
    let mut answer = 0;
    unsafe {
        let Ok(w) = FindWindowW(&HSTRING::from(class), None) else { return false };
        let ok = SendMessageTimeoutW(
            w,
            message,
            WPARAM(value),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            5_000,
            Some(&mut answer),
        );
        ok.0 != 0 && answer == 1
    }
}

/// Asks the running copy to save. False when there is none.
pub fn ask_to_save(class: &str, seconds: Option<u32>) -> bool {
    send(class, WM_SAVE, seconds.unwrap_or(0) as usize)
}

pub fn tell_started_again(class: &str) -> bool {
    send(class, WM_STARTED, 0)
}
