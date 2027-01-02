//! Games that have the screen for themselves.
//!
//! Most games today only seem to: Windows still puts the picture together, so it can be captured
//! as usual and other windows can show over it. Older ones really do. Their captured picture is
//! black, and only a copy of the whole screen shows the game. That is used just for them.
//! Windows cuts that copy off while the window is captured too, so only one of the two is open.

use super::capture::Picture;
use super::clock::Clock;
use super::d3d::monitor_of;
use crate::CaptureTarget;
use kept_core::Micros;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use windows::core::{Error, Interface, Result};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN};

const CHECK_EVERY: Micros = 500_000;
/// Checks in a row without a picture before the whole screen is copied.
const ENOUGH: u32 = 2;
/// How long a copy waits for the next picture, in milliseconds. Less than a frame at 60 fps.
const NEXT: u32 = 8;
/// About two seconds.
const TELL_AFTER: u32 = 120;
/// Points looked at along each side. The mouse pointer may cover one.
const SIDE: u32 = 3;
const POINTS: u32 = SIDE * SIDE;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Screen {
    /// No game has the screen for itself.
    Free,
    /// One does, and it is not known yet which way.
    Unsure,
    /// One says so, but other windows can show over it.
    Shared,
    /// Nothing can show over it.
    Taken,
}

static SCREEN: AtomicU8 = AtomicU8::new(Screen::Free as u8);
/// A program can copy a screen only once at a time, so a recording makes way for a screenshot.
static MAKE_WAY: AtomicBool = AtomicBool::new(false);

pub fn is_exclusive() -> bool {
    unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN)
}

/// Whether another window can show over the game that is being recorded.
pub fn can_show_over_game() -> bool {
    !is_exclusive() || SCREEN.load(Ordering::Relaxed) == Screen::Shared as u8
}

/// What is known about the screen.
struct Watch {
    screen: Screen,
    dark: u32,
    /// The copy showed something where the window's picture was black.
    seen: bool,
    /// The window's picture was black once more after that, so this game needs the copy.
    sure: bool,
}

impl Watch {
    fn new() -> Self {
        Self { screen: Screen::Free, dark: 0, seen: false, sure: false }
    }

    /// `dark` says whether the newest picture was black: the copy's while the screen is taken,
    /// the window's otherwise. None when there was no new one.
    fn check(&mut self, exclusive: bool, dark: Option<bool>) -> Screen {
        if !exclusive {
            *self = Self { sure: self.sure, ..Self::new() };
            return self.screen;
        }
        if self.screen == Screen::Free {
            self.screen = if self.sure { Screen::Taken } else { Screen::Unsure };
            return self.screen;
        }
        if self.screen == Screen::Taken {
            // A game may just be black while it loads, so the window gets a second look.
            if let (Some(dark), false) = (dark, self.sure) {
                *self = Self { screen: Screen::Unsure, dark: 0, seen: !dark, sure: false };
            }
            return self.screen;
        }
        match dark {
            Some(false) => *self = Self { screen: Screen::Shared, ..Self::new() },
            Some(true) => self.dark += 1,
            // A picture that stands still gives nothing new.
            None if self.screen == Screen::Unsure => self.dark += 1,
            None => {}
        }
        if self.dark >= ENOUGH {
            (self.screen, self.sure) = (Screen::Taken, self.seen);
        }
        self.screen
    }
}

/// Blue, green and red of a few points, all black but for one that the pointer may be on.
fn is_dark(points: &[[u8; 4]]) -> bool {
    points.iter().filter(|p| p[..3].iter().any(|c| *c > 2)).count() <= 1
}

/// The same question for a whole picture, with three bytes for each pixel.
pub fn is_dark_picture(pixels: &[u8], width: u32, height: u32) -> bool {
    let points: Vec<_> = places((width, height))
        .filter_map(|(x, y)| pixels.get((y as usize * width as usize + x as usize) * 3..)?.first_chunk::<3>())
        .map(|p| [p[0], p[1], p[2], 0])
        .collect();
    is_dark(&points)
}

fn places((width, height): (u32, u32)) -> impl Iterator<Item = (u32, u32)> {
    let at = |n: u32, size: u32| size * (2 * n + 1) / (2 * SIDE);
    (0..POINTS).map(move |n| (at(n % SIDE, width), at(n / SIDE, height)))
}

/// Whether the game that is being recorded needs a copy of the screen.
pub fn is_taken() -> bool {
    is_exclusive() && SCREEN.load(Ordering::Relaxed) == Screen::Taken as u8
}

pub struct Exclusive {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    monitor: HMONITOR,
    watch: Watch,
    checked: Micros,
    points: ID3D11Texture2D,
    /// Points of the last picture are on their way.
    asked: bool,
    copy: Option<Copy>,
    /// Tries in a row that failed.
    failed: u32,
}

impl Exclusive {
    pub fn new(target: CaptureTarget, device: &ID3D11Device) -> Result<Self> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: POINTS,
            Height: 1,
            MipLevels: 1,
            ArraySize: 1,
            Format: Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        let mut points = None;
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut points))? };
        Ok(Self {
            device: device.clone(),
            context: unsafe { device.GetImmediateContext()? },
            monitor: monitor_of(target),
            watch: Watch::new(),
            checked: 0,
            points: points.ok_or(E_FAIL)?,
            asked: false,
            copy: None,
            failed: 0,
        })
    }

    /// Looks at what is captured now and then. Returns true when the whole screen is needed.
    pub fn needed(&mut self, now: Micros, captured: Option<&Picture>) -> bool {
        if now - self.checked >= CHECK_EVERY {
            // Points are read half a second after they were asked for, so nothing waits for them.
            let exclusive = is_exclusive();
            let dark = self.asked.then(|| self.read()).flatten();
            self.asked = false;
            let screen = self.watch.check(exclusive, dark);
            SCREEN.store(screen as u8, Ordering::Relaxed);
            if screen != Screen::Taken {
                self.copy = None;
            }
            self.checked = now;
        }
        if let Some(p) = captured.filter(|_| matches!(self.watch.screen, Screen::Unsure | Screen::Shared)) {
            self.ask(&p.texture, p.content);
        }
        self.watch.screen == Screen::Taken
    }

    /// Lets go of the screen while the user is in another program.
    pub fn rest(&mut self) {
        self.copy = None;
    }

    fn ask(&mut self, picture: &ID3D11Texture2D, size: (u32, u32)) {
        if std::mem::replace(&mut self.asked, true) {
            return;
        }
        for (n, (x, y)) in (0..).zip(places(size)) {
            let from = D3D11_BOX { left: x, top: y, front: 0, right: x + 1, bottom: y + 1, back: 1 };
            unsafe {
                self.context.CopySubresourceRegion(&self.points, 0, n, 0, 0, picture, 0, Some(&from));
            }
        }
    }

    fn read(&self) -> Option<bool> {
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.context.Map(&self.points, 0, D3D11_MAP_READ, 0, Some(&mut map)).ok()?;
            let points = std::slice::from_raw_parts(map.pData.cast::<[u8; 4]>(), POINTS as usize);
            let dark = is_dark(points);
            self.context.Unmap(&self.points, 0);
            Some(dark)
        }
    }

    /// The newest picture of the whole screen, if there is one.
    pub fn newest(&mut self, clock: &Clock) -> Option<(ID3D11Texture2D, (u32, u32), Micros)> {
        if MAKE_WAY.load(Ordering::Relaxed) {
            self.copy = None;
            return None;
        }
        if self.copy.is_none() {
            match Copy::start(&self.device, self.monitor) {
                Ok(c) => {
                    self.failed = 0;
                    self.copy = Some(c);
                }
                Err(e) => {
                    // It is refused for a moment while the game takes the screen or lets go of it.
                    self.failed += 1;
                    if self.failed == TELL_AFTER {
                        tracing::warn!("the screen cannot be copied: {e}");
                    }
                    return None;
                }
            }
        }
        match self.copy.as_mut()?.newest() {
            Ok(p) => p.map(|(t, size, ticks)| {
                self.ask(&t, size);
                (t, size, clock.from_qpc(ticks))
            }),
            Err(_) => {
                // The game changed the screen's size, or let go of it.
                self.copy = None;
                None
            }
        }
    }
}

impl Drop for Exclusive {
    fn drop(&mut self) {
        SCREEN.store(Screen::Free as u8, Ordering::Relaxed);
    }
}

/// A picture, its size, and the counter value when it was shown.
type Shown = (ID3D11Texture2D, (u32, u32), i64);

/// A copy of everything on one screen.
struct Copy {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    screen: IDXGIOutputDuplication,
    picture: Option<ID3D11Texture2D>,
}

impl Copy {
    /// Works only on the graphics chip that the screen is connected to.
    fn start(device: &ID3D11Device, monitor: HMONITOR) -> Result<Self> {
        unsafe {
            let adapter = device.cast::<IDXGIDevice>()?.GetAdapter()?;
            let output = (0..)
                .map_while(|n| adapter.EnumOutputs(n).ok())
                .find(|o| o.GetDesc().is_ok_and(|d| d.Monitor == monitor))
                .ok_or_else(|| Error::new(E_FAIL, "another graphics chip drives the screen"))?;
            let screen = output.cast::<IDXGIOutput1>()?.DuplicateOutput(device)?;
            let context = device.GetImmediateContext()?;
            Ok(Self { device: device.clone(), context, screen, picture: None })
        }
    }

    /// The next call may draw over the picture.
    fn newest(&mut self) -> Result<Option<Shown>> {
        let (mut info, mut frame) = (DXGI_OUTDUPL_FRAME_INFO::default(), None);
        unsafe {
            match self.screen.AcquireNextFrame(NEXT, &mut info, &mut frame) {
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(None),
                r => r?,
            }
            // Without a time, only the pointer moved.
            let copied = match frame {
                Some(f) if info.LastPresentTime != 0 => self.keep(&f).map(Some),
                _ => Ok(None),
            };
            self.screen.ReleaseFrame()?;
            Ok(copied?.map(|(t, size)| (t, size, info.LastPresentTime)))
        }
    }

    unsafe fn keep(&mut self, frame: &IDXGIResource) -> Result<(ID3D11Texture2D, (u32, u32))> {
        let from: ID3D11Texture2D = frame.cast()?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        from.GetDesc(&mut desc);
        let size = (desc.Width, desc.Height);
        let to = match self.picture.take() {
            Some(p) => p,
            None => {
                // The screen's own pictures cannot be converted on every chip.
                desc.Usage = D3D11_USAGE_DEFAULT;
                desc.BindFlags = (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32;
                (desc.CPUAccessFlags, desc.MiscFlags) = (0, 0);
                let mut made = None;
                self.device.CreateTexture2D(&desc, None, Some(&mut made))?;
                made.ok_or(E_FAIL)?
            }
        };
        self.context.CopyResource(&to, &from);
        self.picture = Some(to.clone());
        Ok((to, size))
    }
}

/// One picture of the whole screen, for a screenshot. Tries until `over` says to stop.
pub fn copy_once(
    device: &ID3D11Device,
    target: CaptureTarget,
    over: impl Fn() -> bool,
) -> Option<(ID3D11Texture2D, (u32, u32))> {
    MAKE_WAY.store(true, Ordering::Relaxed);
    let (mut copy, mut found) = (None, None);
    while found.is_none() && !over() {
        if copy.is_none() {
            copy = Copy::start(device, monitor_of(target)).ok();
        }
        match copy.as_mut().map(Copy::newest) {
            Some(Ok(Some((t, size, _)))) => found = Some((t, size)),
            Some(Err(_)) => copy = None,
            _ => std::thread::sleep(std::time::Duration::from_millis(5)),
        }
    }
    drop(copy);
    MAKE_WAY.store(false, Ordering::Relaxed);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_games_are_captured_as_always() {
        let mut w = Watch::new();
        for dark in [Some(true), Some(false), None, Some(true), Some(true)] {
            assert_eq!(w.check(false, dark), Screen::Free);
        }
        // Full screen, but Windows still puts the picture together.
        assert_eq!(w.check(true, None), Screen::Unsure);
        assert_eq!(w.check(true, Some(false)), Screen::Shared);
        for _ in 0..10 {
            assert_eq!(w.check(true, None), Screen::Shared, "a still picture is no reason to change");
        }
    }

    #[test]
    fn a_black_or_missing_picture_means_the_screen_is_taken() {
        for dark in [Some(true), None] {
            let mut w = Watch::new();
            assert_eq!(w.check(true, None), Screen::Unsure);
            assert_eq!(w.check(true, dark), Screen::Unsure);
            assert_eq!(w.check(true, dark), Screen::Taken);
            assert_eq!(w.check(true, None), Screen::Taken, "the copy has given nothing yet");
            // The copy shows the game. One more look at the window makes it sure.
            assert_eq!(w.check(true, Some(false)), Screen::Unsure);
            w.check(true, dark);
            assert_eq!(w.check(true, dark), Screen::Taken);
            for copied in [Some(false), Some(true), None] {
                assert_eq!(w.check(true, copied), Screen::Taken);
            }
            // The user leaves the game and comes back.
            assert_eq!(w.check(false, None), Screen::Free);
            assert_eq!(w.check(true, None), Screen::Taken);
        }
    }

    #[test]
    fn a_black_loading_screen_is_no_reason_to_copy_for_good() {
        // Loading ends while the window is looked at, or while the screen is copied.
        for ends_in_copy in [false, true] {
            let mut w = Watch::new();
            w.check(true, None);
            for _ in 0..3 {
                w.check(true, Some(true));
                assert_eq!(w.check(true, Some(true)), Screen::Taken);
                assert_eq!(w.check(true, Some(true)), Screen::Unsure, "the copy is black as well");
            }
            if ends_in_copy {
                w.check(true, Some(true));
                w.check(true, Some(true));
                assert_eq!(w.check(true, Some(false)), Screen::Unsure);
            }
            assert_eq!(w.check(true, Some(false)), Screen::Shared);
            assert!(!w.sure);
        }
    }

    #[test]
    fn the_pointer_does_not_hide_a_black_picture() {
        let mut pixels = vec![0u8; 90 * 60 * 3];
        assert!(is_dark_picture(&pixels, 90, 60));
        pixels[(10 * 90 + 15) * 3] = 200;
        assert!(is_dark_picture(&pixels, 90, 60));
        pixels[(30 * 90 + 45) * 3 + 1] = 200;
        assert!(!is_dark_picture(&pixels, 90, 60));
    }
}
