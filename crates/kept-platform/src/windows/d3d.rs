//! Graphics chips, and converting captured pictures to what encoders accept.

use crate::CaptureTarget;
use std::mem::ManuallyDrop;
use windows::core::{Interface, Result};
use windows::Win32::Foundation::{HMODULE, HWND, LUID, POINT, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;

pub struct Adapter {
    pub handle: IDXGIAdapter1,
    pub name: String,
    pub luid: LUID,
    pub drives_target: bool,
}

pub fn monitor_of(target: CaptureTarget) -> HMONITOR {
    unsafe {
        match target {
            CaptureTarget::Window(w) => MonitorFromWindow(HWND(w as *mut _), MONITOR_DEFAULTTOPRIMARY),
            CaptureTarget::PrimaryMonitor => MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY),
        }
    }
}

pub fn monitor_size(m: HMONITOR) -> (u32, u32) {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    if !unsafe { GetMonitorInfoW(m, &mut info) }.as_bool() {
        return (1920, 1080);
    }
    let r = info.rcMonitor;
    ((r.right - r.left) as u32, (r.bottom - r.top) as u32)
}

/// Every real graphics chip, with the one that drives this monitor first.
pub fn adapters(monitor: HMONITOR) -> Result<Vec<Adapter>> {
    let mut out = vec![];
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        for n in 0.. {
            let Ok(handle) = factory.EnumAdapters1(n) else { break };
            let desc = handle.GetDesc1()?;
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let drives_target = (0..)
                .map_while(|o| handle.EnumOutputs(o).ok())
                .any(|o| o.GetDesc().is_ok_and(|d| d.Monitor == monitor));
            let len = desc.Description.iter().position(|c| *c == 0).unwrap_or(desc.Description.len());
            let name = String::from_utf16_lossy(&desc.Description[..len]);
            out.push(Adapter { handle, name, luid: desc.AdapterLuid, drives_target });
        }
    }
    out.sort_by_key(|a| !a.drives_target);
    Ok(out)
}

pub fn create_device(adapter: &IDXGIAdapter1) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let (mut device, mut context) = (None, None);
    unsafe {
        D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
    }
    let device: ID3D11Device = device.ok_or_else(windows::core::Error::empty)?;
    // The encoder uses the device from its own threads.
    let threads: ID3D11Multithread = device.cast()?;
    let _ = unsafe { threads.SetMultithreadProtected(true) };
    Ok((device, context.ok_or_else(windows::core::Error::empty)?))
}

/// Scales pictures to the clip's size, adds black bars where needed, and converts the colours.
pub struct Converter {
    device: ID3D11VideoDevice,
    context: ID3D11VideoContext1,
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    outputs: Vec<(ID3D11Texture2D, ID3D11VideoProcessorOutputView)>,
    next: usize,
    size: (u32, u32),
}

/// The encoder may still be reading earlier pictures, so they are used in turn.
const PICTURES: usize = 8;

impl Converter {
    pub fn new(d: &ID3D11Device, c: &ID3D11DeviceContext, size: (u32, u32), fps: u32) -> Result<Self> {
        let device: ID3D11VideoDevice = d.cast()?;
        let context: ID3D11VideoContext1 = c.cast()?;
        let rate = DXGI_RATIONAL { Numerator: fps, Denominator: 1 };
        let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: size.0,
            InputHeight: size.1,
            OutputFrameRate: rate,
            OutputWidth: size.0,
            OutputHeight: size.1,
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
        };
        unsafe {
            let enumerator = device.CreateVideoProcessorEnumerator(&desc)?;
            let processor = device.CreateVideoProcessor(&enumerator, 0)?;
            context
                .VideoProcessorSetOutputColorSpace1(&processor, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709);
            context.VideoProcessorSetStreamColorSpace1(
                &processor,
                0,
                DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
            );
            context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            let mut black = D3D11_VIDEO_COLOR::default();
            black.Anonymous.RGBA = D3D11_VIDEO_COLOR_RGBA { R: 0.0, G: 0.0, B: 0.0, A: 1.0 };
            context.VideoProcessorSetOutputBackgroundColor(&processor, false, &black);
            let mut outputs = vec![];
            for _ in 0..PICTURES {
                outputs.push(Self::output(d, &device, &enumerator, size)?);
            }
            Ok(Self { device, context, enumerator, processor, outputs, next: 0, size })
        }
    }

    unsafe fn output(
        d: &ID3D11Device,
        video: &ID3D11VideoDevice,
        enumerator: &ID3D11VideoProcessorEnumerator,
        size: (u32, u32),
    ) -> Result<(ID3D11Texture2D, ID3D11VideoProcessorOutputView)> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: size.0,
            Height: size.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_NV12,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_VIDEO_ENCODER.0) as u32,
            ..Default::default()
        };
        let mut texture = None;
        if d.CreateTexture2D(&desc, None, Some(&mut texture)).is_err() {
            // Not every driver accepts the encoder flag.
            let desc = D3D11_TEXTURE2D_DESC { BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32, ..desc };
            d.CreateTexture2D(&desc, None, Some(&mut texture))?;
        }
        let texture = texture.ok_or_else(windows::core::Error::empty)?;
        let view_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        let mut view = None;
        video.CreateVideoProcessorOutputView(&texture, enumerator, &view_desc, Some(&mut view))?;
        Ok((texture, view.ok_or_else(windows::core::Error::empty)?))
    }

    /// For pictures that come from a clip instead of the screen.
    pub fn takes_video(&self) {
        let colors = DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709;
        unsafe { self.context.VideoProcessorSetStreamColorSpace1(&self.processor, 0, colors) };
    }

    /// `content` is the part of the texture that holds the picture.
    pub fn convert(&mut self, source: &ID3D11Texture2D, content: (u32, u32)) -> Result<ID3D11Texture2D> {
        let from = RECT { left: 0, top: 0, right: content.0 as i32, bottom: content.1 as i32 };
        let to = fit(content, self.size);
        self.turn();
        self.draw(source, from, to, None)
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// The middle of the picture, as much as fills the whole frame.
    pub fn fill(&mut self, source: &ID3D11Texture2D, content: (u32, u32)) -> Result<ID3D11Texture2D> {
        let whole = RECT { left: 0, top: 0, right: self.size.0 as i32, bottom: self.size.1 as i32 };
        self.turn();
        self.draw(source, fit(self.size, content), whole, None)
    }

    /// The whole picture over what the last call drew.
    pub fn over(&mut self, source: &ID3D11Texture2D, content: (u32, u32)) -> Result<ID3D11Texture2D> {
        let from = RECT { left: 0, top: 0, right: content.0 as i32, bottom: content.1 as i32 };
        let to = fit(content, self.size);
        self.draw(source, from, to, Some(to))
    }

    fn turn(&mut self) {
        self.next = (self.next + 1) % self.outputs.len();
    }

    /// Nothing outside of `only` is touched.
    fn draw(
        &self,
        source: &ID3D11Texture2D,
        from: RECT,
        to: RECT,
        only: Option<RECT>,
    ) -> Result<ID3D11Texture2D> {
        let desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        let (texture, view) = &self.outputs[self.next];
        unsafe {
            let mut input = None;
            self.device.CreateVideoProcessorInputView(source, &self.enumerator, &desc, Some(&mut input))?;
            let limit = only.as_ref().map(std::ptr::from_ref);
            self.context.VideoProcessorSetOutputTargetRect(&self.processor, only.is_some(), limit);
            self.context.VideoProcessorSetStreamSourceRect(&self.processor, 0, true, Some(&from));
            self.context.VideoProcessorSetStreamDestRect(&self.processor, 0, true, Some(&to));
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: ManuallyDrop::new(input),
                ..Default::default()
            };
            let result =
                self.context.VideoProcessorBlt(&self.processor, view, 0, std::slice::from_ref(&stream));
            ManuallyDrop::drop(&mut stream.pInputSurface);
            result?;
        }
        Ok(texture.clone())
    }
}

/// The largest centred rectangle with the picture's shape.
fn fit(content: (u32, u32), frame: (u32, u32)) -> RECT {
    let (cw, ch) = (u64::from(content.0.max(1)), u64::from(content.1.max(1)));
    let (fw, fh) = (u64::from(frame.0), u64::from(frame.1));
    let (w, h) = if cw * fh > ch * fw { (fw, (ch * fw / cw).max(2)) } else { ((cw * fh / ch).max(2), fh) };
    let (x, y) = (((fw - w) / 2) as i32 & !1, ((fh - h) / 2) as i32 & !1);
    RECT { left: x, top: y, right: x + w as i32, bottom: y + h as i32 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_keep_their_shape() {
        let r = |a, b| {
            let r = fit(a, b);
            (r.left, r.top, r.right, r.bottom)
        };
        assert_eq!(r((2560, 1440), (1920, 1080)), (0, 0, 1920, 1080));
        assert_eq!(r((900, 900), (1920, 1080)), (420, 0, 1500, 1080));
        assert_eq!(r((3440, 1440), (1920, 1080)), (0, 138, 1920, 941));
    }
}
