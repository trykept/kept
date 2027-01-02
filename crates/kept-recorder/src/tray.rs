//! The icon beside the clock, its menu, messages and the "saved" sound.

use crate::window::{Window, WM_TRAY};
use kept_core::highlights::Kind;
use kept_core::tr;
use windows::core::{Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{E_FAIL, POINT};
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const ICON: &[u8] = include_bytes!("../assets/tray.ico");

/// Each has a sound of its own, to be told apart without looking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sound {
    Clip,
    Play(Kind),
    Picture,
    Start,
    Stop,
    Ready,
}

impl Sound {
    fn bytes(self) -> &'static [u8] {
        match self {
            Self::Clip => include_bytes!("../assets/saved.wav"),
            Self::Play(Kind::Support) => include_bytes!("../assets/support.wav"),
            Self::Play(Kind::Score) => include_bytes!("../assets/score.wav"),
            Self::Play(Kind::Special) => include_bytes!("../assets/special.wav"),
            Self::Picture => include_bytes!("../assets/picture.wav"),
            Self::Start => include_bytes!("../assets/start.wav"),
            Self::Stop => include_bytes!("../assets/stop.wav"),
            Self::Ready => include_bytes!("../assets/ready.wav"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Open = 1,
    Save,
    Long,
    Desktop,
    Screenshot,
    OpenClips,
    OpenSettings,
    StartWithWindows,
    Quit,
}

/// What the menu has to know.
pub struct Menu {
    pub status: String,
    pub can_save: bool,
    pub long: bool,
    pub desktop: bool,
    pub starts_with_windows: bool,
}

const CHOICES: [Choice; 9] = [
    Choice::Open,
    Choice::Save,
    Choice::Long,
    Choice::Desktop,
    Choice::Screenshot,
    Choice::OpenClips,
    Choice::OpenSettings,
    Choice::StartWithWindows,
    Choice::Quit,
];

pub struct Tray {
    data: NOTIFYICONDATAW,
}

/// Copies text into a fixed field, cutting it if it is too long.
fn put(field: &mut [u16], text: &str) {
    field.fill(0);
    let room = field.len() - 1;
    let mut at = 0;
    for c in text.chars() {
        let mut units = [0; 2];
        let units = c.encode_utf16(&mut units);
        if at + units.len() > room {
            break;
        }
        field[at..at + units.len()].copy_from_slice(units);
        at += units.len();
    }
}

/// Kept's icon, about this many pixels wide.
pub fn icon(want: i32) -> Result<HICON> {
    let bytes2 = |at: usize| ICON[at..at + 2].try_into().map_or(0, u16::from_le_bytes);
    let bytes4 = |at: usize| ICON[at..at + 4].try_into().map_or(0, u32::from_le_bytes) as usize;
    unsafe {
        let entries = (0..usize::from(bytes2(4))).map(|n| 6 + 16 * n);
        // The first image at least as large as needed. Sizes go up, and 0 means 256.
        let fits = |e: &usize| ICON[*e] == 0 || i32::from(ICON[*e]) >= want;
        let e = entries.into_iter().find(fits).ok_or(E_FAIL)?;
        let (len, at) = (bytes4(e + 8), bytes4(e + 12));
        CreateIconFromResourceEx(&ICON[at..at + len], true, 0x0003_0000, want, want, LR_DEFAULTCOLOR)
    }
}

impl Tray {
    pub fn new(window: &Window, tip: &str) -> Result<Self> {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: window.handle(),
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: icon(unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()) })?,
            ..Default::default()
        };
        put(&mut data.szTip, tip);
        let tray = Self { data };
        tray.add();
        Ok(tray)
    }

    /// Fails quietly while the taskbar is not there yet. Windows says when it is.
    pub fn add(&self) {
        let _ = unsafe { Shell_NotifyIconW(NIM_ADD, &self.data) };
    }

    pub fn set_tip(&mut self, tip: &str) {
        let old = self.data.szTip;
        put(&mut self.data.szTip, tip);
        if old != self.data.szTip {
            let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &self.data) };
        }
    }

    pub fn notify(&self, message: &str) {
        let mut d = self.data;
        d.uFlags = NIF_INFO;
        d.dwInfoFlags = NIIF_USER | NIIF_NOSOUND;
        put(&mut d.szInfoTitle, "Kept");
        put(&mut d.szInfo, message);
        let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &d) };
    }

    /// Shows the menu and waits for a choice.
    pub fn menu(&self, m: &Menu) -> Option<Choice> {
        unsafe {
            let menu = CreatePopupMenu().ok()?;
            let add = |c: Choice, text: String, flags| {
                let _ = AppendMenuW(menu, MF_STRING | flags, c as usize, &HSTRING::from(text));
            };
            let line = || {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            };
            // Windows would show a single & as an underline.
            let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, &HSTRING::from(m.status.replace('&', "&&")));
            line();
            add(Choice::Open, tr!("Open Kept"), MF_ENABLED);
            add(Choice::Save, tr!("Save clip"), if m.can_save { MF_ENABLED } else { MF_GRAYED });
            let long = if m.long { tr!("Stop the long recording") } else { tr!("Start a long recording") };
            add(Choice::Long, long, if m.can_save || m.long { MF_ENABLED } else { MF_GRAYED });
            let desktop =
                if m.desktop { tr!("Stop recording the desktop") } else { tr!("Record the desktop") };
            add(Choice::Desktop, desktop, MF_ENABLED);
            add(Choice::Screenshot, tr!("Take a screenshot"), MF_ENABLED);
            line();
            add(Choice::OpenClips, tr!("Open clips folder"), MF_ENABLED);
            add(Choice::OpenSettings, tr!("Open settings file"), MF_ENABLED);
            let check = if m.starts_with_windows { MF_CHECKED } else { MF_UNCHECKED };
            add(Choice::StartWithWindows, tr!("Start with Windows"), check);
            line();
            add(Choice::Quit, tr!("Quit"), MF_ENABLED);
            let mut at = POINT::default();
            let _ = GetCursorPos(&mut at);
            // Without this the menu would not close when the user clicks elsewhere.
            let _ = SetForegroundWindow(self.data.hWnd);
            let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
            let picked = TrackPopupMenu(menu, flags, at.x, at.y, None, self.data.hWnd, None);
            let _ = DestroyMenu(menu);
            CHOICES.into_iter().find(|c| *c as i32 == picked.0)
        }
    }

    pub fn play(&self, sound: Sound) {
        // Tests run with a folder of their own, and nobody wants to hear them.
        if std::env::var_os("KEPT_DATA").is_some() {
            return;
        }
        let sound = PCWSTR(sound.bytes().as_ptr().cast());
        let _ = unsafe { PlaySoundW(sound, None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT) };
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data);
            let _ = DestroyIcon(self.data.hIcon);
        }
    }
}
