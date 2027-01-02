//! Short messages over the game.
//!
//! This is an ordinary window of Kept's own. It never takes the keyboard or the mouse, and
//! nothing is put into the game, so anti-cheat programs have nothing to object to. The window
//! exists only while a message shows.

use crate::scene::{self, Library};
use crate::tray::icon;
use kept_core::highlights::Play;
use kept_platform::{can_show_over_game, letters};
use std::cell::Cell;
use std::time::{Duration, Instant};
use windows::core::{w, Result, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Measured in points, which are pixels on a screen that is not enlarged.
const WIDTH: i32 = 340;
const HEIGHT: i32 = 68;
/// With the ghost acting out a play.
const WIDE: i32 = 370;
const TALL: i32 = scene::HEIGHT as i32;
const MARGIN: i32 = 24;
const CORNER: f32 = 10.0;
const BACK: [u8; 3] = [0x18, 0x18, 0x1c];
const LINE: [u8; 3] = [0x3c, 0x3c, 0x46];
const TEXT: [u8; 3] = [0xf3, 0xf3, 0xf6];
const QUIET: [u8; 3] = [0xa5, 0xa5, 0xb0];

const FADE: Duration = Duration::from_millis(160);
const STAY: Duration = Duration::from_millis(3_200);
const FRAME: u32 = 16;
const SCENE: Duration = Duration::from_millis(2_200);
/// Milliseconds between two pictures of a scene.
const SCENE_FRAME: u32 = 33;
const PLAY_STAY: Duration = Duration::from_millis(4_200);

fn color(c: [u8; 3]) -> COLORREF {
    COLORREF(u32::from(c[0]) | u32::from(c[1]) << 8 | u32::from(c[2]) << 16)
}

/// How visible a message is after this long, and milliseconds until that changes. None when over.
fn stage(age: Duration, stay: Duration) -> Option<(u8, u32)> {
    let part = |d: Duration| (d.as_secs_f32() / FADE.as_secs_f32() * 255.0) as u8;
    if age < FADE {
        Some((part(age), FRAME))
    } else if age < FADE + stay {
        Some((255, (FADE + stay - age).as_millis() as u32 + 1))
    } else {
        let left = (FADE * 2 + stay).checked_sub(age).filter(|d| !d.is_zero())?;
        Some((part(left), FRAME))
    }
}

/// How much of a pixel is inside a rounded box, from 0 to 1.
fn inside(x: i32, y: i32, (w, h): (i32, i32), edge: f32, corner: f32) -> f32 {
    let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
    let (half_w, half_h) = (w as f32 / 2.0 - edge, h as f32 / 2.0 - edge);
    let dx = (x - w as f32 / 2.0).abs() - (half_w - corner);
    let dy = (y - h as f32 / 2.0).abs() - (half_h - corner);
    let out = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - corner;
    (0.5 - out).clamp(0.0, 1.0)
}

/// A finished message, as Windows wants it for a window that is partly see-through.
struct Picture {
    dc: HDC,
    bitmap: HBITMAP,
    before: HGDIOBJ,
    size: SIZE,
    dpi: u32,
    pixels: *mut [u8; 4],
    scene: Option<(Play, Library)>,
}

impl Picture {
    fn new(title: &str, text: &str, play: Option<Play>, dpi: u32) -> Result<Self> {
        let px = |n: i32| n * dpi as i32 / 96;
        let scene = play.and_then(|p| Some((p, Library::load()?)));
        let (wide, tall) = if scene.is_some() { (WIDE, TALL) } else { (WIDTH, HEIGHT) };
        let (w, h) = (px(wide), px(tall));
        unsafe {
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    // From the top down.
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let dc = CreateCompatibleDC(None);
            let before = SelectObject(dc, bitmap.into());
            let size = SIZE { cx: w, cy: h };
            let picture = Self { dc, bitmap, before, size, dpi, pixels: bits.cast(), scene };

            let brush = CreateSolidBrush(color(BACK));
            FillRect(dc, &RECT { left: 0, top: 0, right: w, bottom: h }, brush);
            let _ = DeleteObject(brush.into());
            let logo = px(30);
            if let Some(i) = icon(logo).ok().filter(|_| picture.scene.is_none()) {
                let _ = DrawIconEx(dc, px(18), (h - logo) / 2, i, logo, logo, 0, None, DI_NORMAL);
                let _ = DestroyIcon(i);
            }
            SetBkMode(dc, TRANSPARENT);
            let left = px(if picture.scene.is_some() { scene::WIDTH as i32 + 14 } else { 64 });
            let down = (tall - HEIGHT) / 2;
            let line = |t: &str, top: i32, size: i32, bold: bool, c: [u8; 3]| {
                // Windows reads past the end of an empty text.
                if t.is_empty() {
                    return;
                }
                let font = letters(dc, t, px(size), bold);
                let old = SelectObject(dc, font.into());
                SetTextColor(dc, color(c));
                let mut at = RECT { left, top: px(top), right: w - px(16), bottom: px(top + 24) };
                let mut t: Vec<u16> = t.encode_utf16().collect();
                let how = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX;
                DrawTextW(dc, &mut t, &mut at, how);
                SelectObject(dc, old);
                let _ = DeleteObject(font.into());
            };
            if text.is_empty() {
                line(title, down + 22, 14, true, TEXT);
            } else {
                line(title, down + 11, 14, true, TEXT);
                line(text, down + 32, 13, false, QUIET);
            }
            picture.finish(w);
            picture.act(0.0);
            Ok(picture)
        }
    }

    /// Draws the play, if there is one, at a time from 0 to 1.
    fn act(&self, t: f32) {
        if let Some((play, library)) = &self.scene {
            library.draw(self.dc, self.dpi, *play, t);
            self.finish(scene::WIDTH as i32 * self.dpi as i32 / 96);
        }
    }

    /// Rounds the corners and draws the edge, for this many pixels from the left.
    fn finish(&self, until: i32) {
        let (w, h) = (self.size.cx, self.size.cy);
        // The picture owns these for as long as it lives, and nothing else draws now.
        let pixels = unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts_mut(self.pixels, (w * h) as usize)
        };
        let edge = self.dpi as f32 / 96.0;
        let corner = CORNER * edge;
        for (y, row) in (0..).zip(pixels.chunks_exact_mut(w as usize)) {
            for (x, p) in (0..until).zip(row) {
                let whole = inside(x, y, (w, h), 0.0, corner);
                let middle = inside(x, y, (w, h), edge, corner - edge);
                for (c, l) in p.iter_mut().zip([LINE[2], LINE[1], LINE[0]]) {
                    let mixed = f32::from(*c) * middle + f32::from(l) * (1.0 - middle);
                    *c = (mixed * whole).round() as u8;
                }
                p[3] = (whole * 255.0).round() as u8;
            }
        }
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.before);
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bitmap.into());
        }
    }
}

struct Shown {
    window: HWND,
    picture: Picture,
    since: Instant,
    /// The scene has been played to its end.
    over: Cell<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Message {
    pub title: String,
    pub text: String,
    /// The ghost acts it out.
    pub play: Option<Play>,
}

impl Drop for Shown {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.window) };
    }
}

#[derive(Default)]
pub struct Overlay(Option<Shown>);

impl Overlay {
    /// Shows a message on the screen that `over` is on, in place of any earlier one. Returns
    /// milliseconds until `tick` is needed, or None when it cannot be shown.
    ///
    /// `hidden` leaves it out of recordings of the whole screen. Games are recorded by their own
    /// window, where it never appears. Programs for cheating hide too, so this is for when it is
    /// needed only.
    pub fn show(&mut self, over: HWND, m: &Message, hidden: bool) -> Option<u32> {
        self.0 = None;
        if !can_show_over_game() {
            return None;
        }
        match open(over, m, hidden) {
            Ok(s) => self.0 = Some(s),
            Err(e) => tracing::warn!("a message could not be shown: {e}"),
        }
        self.tick()
    }

    /// Moves the message on. Returns milliseconds until the next time, or None when it is over.
    pub fn tick(&mut self) -> Option<u32> {
        let s = self.0.as_ref()?;
        let age = s.since.elapsed();
        let acts = s.picture.scene.is_some();
        let Some((alpha, mut next)) = stage(age, if acts { PLAY_STAY } else { STAY }) else {
            self.0 = None;
            return None;
        };
        if acts && !s.over.get() {
            s.picture.act(age.as_secs_f32() / SCENE.as_secs_f32());
            // Its last picture stays, which costs nothing.
            s.over.set(age >= SCENE);
            next = next.min(SCENE_FRAME);
        }
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
            ..Default::default()
        };
        let from = POINT::default();
        let (size, dc) = (Some(&s.picture.size as *const _), Some(s.picture.dc));
        let done = unsafe {
            UpdateLayeredWindow(
                s.window,
                None,
                None,
                size,
                dc,
                Some(&from),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        };
        if let Err(e) = done {
            tracing::warn!("a message could not be drawn: {e}");
            self.0 = None;
            return None;
        }
        Some(next)
    }
}

unsafe extern "system" fn on_message(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    DefWindowProcW(window, message, w, l)
}

fn open(over: HWND, m: &Message, hidden: bool) -> Result<Shown> {
    unsafe {
        let monitor = MonitorFromWindow(over, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        GetMonitorInfoW(monitor, &mut info).ok()?;
        let (mut dpi, mut same) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut same);
        let picture = Picture::new(&m.title, &m.text, m.play, dpi)?;
        let margin = MARGIN * dpi as i32 / 96;
        let (x, y) = (info.rcMonitor.right - picture.size.cx - margin, info.rcMonitor.top + margin);

        let module: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = w!("Kept message");
        let c = WNDCLASSW {
            lpfnWndProc: Some(on_message),
            hInstance: module,
            lpszClassName: class,
            ..Default::default()
        };
        // Fails from the second time on, as the class is there already.
        RegisterClassW(&c);
        let quiet = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
        let window = CreateWindowExW(
            quiet,
            class,
            &HSTRING::from("Kept"),
            WS_POPUP,
            x,
            y,
            picture.size.cx,
            picture.size.cy,
            None,
            None,
            Some(module),
            None,
        )?;
        let shown = Shown { window, picture, since: Instant::now(), over: Cell::new(false) };
        if hidden {
            SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE)?;
        }
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        Ok(shown)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixels(p: &Picture) -> Vec<[u8; 4]> {
        let (w, h) = (p.size.cx, p.size.cy);
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        (info.bmiHeader.biWidth, info.bmiHeader.biHeight) = (w, -h);
        (info.bmiHeader.biPlanes, info.bmiHeader.biBitCount) = (1, 32);
        let mut out = vec![[0; 4]; (w * h) as usize];
        unsafe {
            let at = Some(out.as_mut_ptr().cast());
            SelectObject(p.dc, p.before);
            GetDIBits(p.dc, p.bitmap, 0, h as u32, at, &mut info, DIB_RGB_COLORS);
            SelectObject(p.dc, p.bitmap.into());
        }
        out
    }

    #[test]
    fn a_message_has_round_corners_and_fits_any_text() {
        for (dpi, text) in [(96, "BloonsTD6"), (144, ""), (192, &"A very long name ".repeat(20))] {
            let p = Picture::new("Clip saved", text, None, dpi).unwrap();
            let all = pixels(&p);
            let w = p.size.cx as usize;
            if let Some(dir) = std::env::var_os("KEPT_PICTURES") {
                let mut f = format!("P6 {w} {} 255\n", p.size.cy).into_bytes();
                all.iter().for_each(|[b, g, r, _]| f.extend([r, g, b]));
                std::fs::write(std::path::Path::new(&dir).join(format!("message-{dpi}.ppm")), f).unwrap();
            }
            assert_eq!(p.size.cx, WIDTH * dpi as i32 / 96);
            assert_eq!(all[0][3], 0, "the corner is see-through");
            assert_eq!(all[all.len() / 2 + w / 2][3], 255, "the middle is not");
            assert!(all.iter().all(|[b, g, r, a]| b <= a && g <= a && r <= a));
            assert!(all.iter().any(|[b, g, r, _]| *b > 200 && *g > 200 && *r > 200), "there is text");
            // Nothing is written up to the edge.
            let edge = all.chunks(w).skip(20).take(20).map(|row| row[w - 8]);
            assert!(edge.into_iter().all(|p| p[..3] == [BACK[2], BACK[1], BACK[0]]));
        }
    }

    #[test]
    fn every_play_has_a_scene_that_moves() {
        use Play::*;
        for (n, play) in
            [Demolition, Assist, Save, Goal, EpicSave, OvertimeGoal, HatTrick].into_iter().enumerate()
        {
            let p = Picture::new("Goal · Rocket League", "Clip saved", Some(play), 144).unwrap();
            let w = p.size.cx as usize;
            let mut last = pixels(&p);
            for step in 1..=10 {
                p.act(step as f32 / 10.0);
                let now = pixels(&p);
                assert_ne!(now, last, "{play:?} stands still at {step}");
                assert!(now.iter().all(|[b, g, r, a]| b <= a && g <= a && r <= a));
                // The words stay as they are.
                let words =
                    |all: &[[u8; 4]]| all.chunks(w).flat_map(|r| r[200..].to_vec()).collect::<Vec<_>>();
                assert_eq!(words(&now), words(&last));
                if let Some(dir) = std::env::var_os("KEPT_PICTURES") {
                    let mut f = format!("P6 {w} {} 255\n", p.size.cy).into_bytes();
                    now.iter().for_each(|[b, g, r, _]| f.extend([r, g, b]));
                    let name = format!("play-{n}-{step:02}.ppm");
                    std::fs::write(std::path::Path::new(&dir).join(name), f).unwrap();
                }
                last = now;
            }
        }
    }

    #[test]
    fn the_window_leaves_the_game_alone() {
        // Never drawn, so nobody sees it.
        for hidden in [false, true] {
            let before = unsafe { GetForegroundWindow() };
            let s = open(before, &Message::default(), hidden).unwrap();
            unsafe {
                assert_ne!(GetForegroundWindow(), s.window);
                let style = WINDOW_EX_STYLE(GetWindowLongPtrW(s.window, GWL_EXSTYLE) as u32);
                for needed in [WS_EX_TRANSPARENT, WS_EX_NOACTIVATE, WS_EX_TOPMOST, WS_EX_TOOLWINDOW] {
                    assert!(style.contains(needed));
                }
                let mut affinity = 0;
                GetWindowDisplayAffinity(s.window, &mut affinity).unwrap();
                assert_eq!(affinity == WDA_EXCLUDEFROMCAPTURE.0, hidden);
                let window = s.window;
                drop(s);
                assert!(!IsWindow(Some(window)).as_bool());
            }
        }
    }

    #[test]
    fn a_message_fades_in_stays_and_goes() {
        let at = |ms| stage(Duration::from_millis(ms), STAY);
        assert_eq!(at(0), Some((0, FRAME)));
        assert!(at(80).unwrap().0 > 100 && at(80).unwrap().0 < 150);
        // One wait for the whole time it stays, so it costs nothing.
        assert_eq!(at(160), Some((255, 3_201)));
        assert!(at(3_440).unwrap().0 > 100 && at(3_440).unwrap().0 < 150);
        assert_eq!(at(3_520), None);
        assert_eq!(at(60_000), None);
    }
}
