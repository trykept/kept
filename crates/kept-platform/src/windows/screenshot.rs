//! One picture of a window or the screen, saved as a PNG file.

use super::capture::Capture;
use super::clock::Clock;
use super::d3d::{adapters, create_device, monitor_of};
use super::exclusive::{copy_once, is_dark_picture, is_exclusive, is_taken};
use crate::{CaptureTarget, PlatformError};
use std::path::Path;
use std::time::{Duration, Instant};
use windows::core::{Error, Result, HSTRING};
use windows::Win32::Foundation::{E_FAIL, GENERIC_WRITE};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;

/// A window that shows nothing new gives its picture at once, so this is only for failures.
const WAIT: Duration = Duration::from_secs(2);

/// Takes a moment, so it needs a thread of its own.
pub fn take_picture(target: CaptureTarget, path: &Path) -> std::result::Result<(), PlatformError> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| PlatformError::Os(e.to_string()))?;
    }
    unsafe { take(target, path) }.map_err(Into::into)
}

unsafe fn take(target: CaptureTarget, path: &Path) -> Result<()> {
    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    let adapter = adapters(monitor_of(target))?.into_iter().next().ok_or(E_FAIL)?;
    let (device, context) = create_device(&adapter.handle)?;
    let copied = || {
        let start = Instant::now();
        copy_once(&device, target, || start.elapsed() > WAIT)
    };
    if is_taken() {
        if let Some((t, size)) = copied() {
            let (width, height, pixels) = read(&device, &context, &t, size)?;
            return write_png(path, width, height, &pixels);
        }
    }
    let mut capture = Capture::start(target, &device, 60, Clock::start())?;
    let start = Instant::now();
    let picture = loop {
        if let Some(p) = capture.newest()? {
            break p;
        }
        if start.elapsed() > WAIT {
            return Err(Error::from(E_FAIL));
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let (mut width, mut height, mut pixels) = read(&device, &context, &picture.texture, picture.content)?;
    if is_exclusive() && is_dark_picture(&pixels, width, height) {
        // The game has the screen for itself, and a copy of the screen shows it.
        // Windows cuts that copy off while the window is captured.
        drop((picture, capture));
        if let Some((t, size)) = copied() {
            (width, height, pixels) = read(&device, &context, &t, size)?;
        }
    }
    write_png(path, width, height, &pixels)
}

/// The width, the height, and three bytes for each pixel.
unsafe fn read(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
    content: (u32, u32),
) -> Result<(u32, u32, Vec<u8>)> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    texture.GetDesc(&mut desc);
    let (width, height) = (content.0.min(desc.Width), content.1.min(desc.Height));
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
    desc.MiscFlags = 0;
    let mut copy = None;
    device.CreateTexture2D(&desc, None, Some(&mut copy))?;
    let copy = copy.ok_or(E_FAIL)?;
    context.CopyResource(&copy, texture);
    let mut map = D3D11_MAPPED_SUBRESOURCE::default();
    context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
    let row = width as usize * 3;
    let mut pixels = vec![0u8; row * height as usize];
    for (y, out) in pixels.chunks_exact_mut(row).enumerate() {
        let from = map.pData.cast::<u8>().add(y * map.RowPitch as usize);
        let from = std::slice::from_raw_parts(from, width as usize * 4);
        // The fourth byte is transparency, which games leave at any value.
        for (o, i) in out.as_chunks_mut::<3>().0.iter_mut().zip(from.as_chunks::<4>().0) {
            o.copy_from_slice(&i[..3]);
        }
    }
    context.Unmap(&copy, 0);
    Ok((width, height, pixels))
}

/// Saves one picture of a clip as a PNG file.
pub fn save_picture(path: &Path, p: &super::Picture) -> std::result::Result<(), PlatformError> {
    let pixels: Vec<u8> = p.pixels.as_chunks::<4>().0.iter().flat_map(|c| [c[0], c[1], c[2]]).collect();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        Ok(write_png(path, p.width, p.height, &pixels)?)
    }
}

unsafe fn write_png(path: &Path, width: u32, height: u32, pixels: &[u8]) -> Result<()> {
    let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
    let file = wic.CreateStream()?;
    file.InitializeFromFilename(&HSTRING::from(path), GENERIC_WRITE.0)?;
    let encoder = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
    encoder.Initialize(&file, WICBitmapEncoderNoCache)?;
    let (mut frame, mut options) = (None, None);
    encoder.CreateNewFrame(&mut frame, &mut options)?;
    let frame = frame.ok_or(E_FAIL)?;
    frame.Initialize(None)?;
    frame.SetSize(width, height)?;
    let mut format = GUID_WICPixelFormat24bppBGR;
    frame.SetPixelFormat(&mut format)?;
    frame.WritePixels(height, width * 3, pixels)?;
    frame.Commit()?;
    encoder.Commit()
}
