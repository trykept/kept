//! Pictures of a window or screen, through Windows Graphics Capture.

use super::clock::Clock;
use super::d3d::monitor_of;
use crate::CaptureTarget;
use kept_core::Micros;
use windows::core::{factory, Interface, Result};
use windows::Graphics::Capture::*;
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::IsWindow;

pub struct Picture {
    pub texture: ID3D11Texture2D,
    pub content: (u32, u32),
    pub time: Micros,
    /// Returns the texture to Windows when dropped.
    _frame: Direct3D11CaptureFrame,
}

pub struct Capture {
    target: CaptureTarget,
    device: IDirect3DDevice,
    fps: u32,
    clock: Clock,
    open: Option<Open>,
}

struct Open {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    size: SizeInt32,
}

const FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;
const BUFFERS: i32 = 2;

impl Capture {
    pub fn start(target: CaptureTarget, device: &ID3D11Device, fps: u32, clock: Clock) -> Result<Self> {
        let dxgi: IDXGIDevice = device.cast()?;
        let device: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast()?;
        let open = Some(Open::start(target, &device, fps)?);
        Ok(Self { target, device, fps, clock, open })
    }

    /// Stops or goes on. Does nothing when it is so already.
    pub fn pause(&mut self, pause: bool) -> Result<()> {
        if pause {
            self.open = None;
        } else if self.open.is_none() {
            self.open = Some(Open::start(self.target, &self.device, self.fps)?);
        }
        Ok(())
    }

    /// The newest picture since the last call, if there is one.
    pub fn newest(&mut self) -> Result<Option<Picture>> {
        let Some(open) = &mut self.open else { return Ok(None) };
        let mut newest = None;
        while let Ok(f) = open.pool.TryGetNextFrame() {
            newest = Some(f);
        }
        let Some(frame) = newest else { return Ok(None) };
        let content = frame.ContentSize()?;
        let used = (content.Width.min(open.size.Width), content.Height.min(open.size.Height));
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        let picture = Picture {
            texture: unsafe { access.GetInterface()? },
            content: (used.0.max(1) as u32, used.1.max(1) as u32),
            time: self.clock.from_100ns(frame.SystemRelativeTime()?.duration),
            _frame: frame,
        };
        if content != open.size && content.Width > 0 && content.Height > 0 {
            // The window changed size, so later pictures need larger or smaller buffers.
            open.size = content;
            open.pool.Recreate(&self.device, FORMAT, BUFFERS, content)?;
        }
        Ok(Some(picture))
    }

    pub fn target_closed(&self) -> bool {
        is_closed(self.target)
    }
}

impl Open {
    fn start(target: CaptureTarget, device: &IDirect3DDevice, fps: u32) -> Result<Self> {
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let item: GraphicsCaptureItem = unsafe {
            match target {
                CaptureTarget::Window(w) => interop.CreateForWindow(HWND(w as *mut _))?,
                CaptureTarget::PrimaryMonitor => interop.CreateForMonitor(monitor_of(target))?,
            }
        };
        let size = item.Size()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(device, FORMAT, BUFFERS, size)?;
        let session = pool.CreateCaptureSession(&item)?;
        // Older Windows versions lack these two. Recording works without them.
        let _ = session.SetIsBorderRequired(false);
        let half_frame = windows::Foundation::TimeSpan { duration: 5_000_000 / i64::from(fps) };
        let _ = session.SetMinUpdateInterval(half_frame);
        session.StartCapture()?;
        Ok(Self { pool, session, size })
    }
}

pub fn is_closed(target: CaptureTarget) -> bool {
    match target {
        CaptureTarget::Window(w) => !unsafe { IsWindow(Some(HWND(w as *mut _))) }.as_bool(),
        CaptureTarget::PrimaryMonitor => false,
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}
