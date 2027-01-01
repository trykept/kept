//! Decodes a clip's pictures for the screen, already at the size they are shown.

use super::d3d::{adapters, create_device, monitor_of};
use crate::{CaptureTarget, PlatformError};
use kept_core::Micros;
use std::path::Path;
use windows::core::{Interface, Result, GUID, HSTRING};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

/// One picture: four bytes per pixel (blue, green, red, unused), top row first.
pub struct Picture {
    pub time: Micros,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

pub struct Pictures {
    reader: IMFSourceReader,
    size: (u32, u32),
    _manager: Option<IMFDXGIDeviceManager>,
}

// Used by one thread at a time.
unsafe impl Send for Pictures {}

impl Pictures {
    /// `size` is the largest size wanted. The picture keeps its shape. `on_gpu` is for playing:
    /// it is faster, but needs more memory and time to start.
    pub fn open(path: &Path, size: (u32, u32), on_gpu: bool) -> std::result::Result<Self, PlatformError> {
        Ok(unsafe { Self::start(path, size, on_gpu)? })
    }

    unsafe fn start(path: &Path, max: (u32, u32), on_gpu: bool) -> Result<Self> {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 4)?;
        let attributes = attributes.ok_or_else(windows::core::Error::empty)?;
        let mut manager = None;
        if on_gpu {
            // Saves memory. Without the graphics chip it gives pictures the wrong times.
            attributes.SetUINT32(&MF_LOW_LATENCY, 1)?;
            attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
            let screen = adapters(monitor_of(CaptureTarget::PrimaryMonitor))?;
            if let Some(Ok((device, _))) = screen.first().map(|a| create_device(&a.handle)) {
                let mut token = 0;
                MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
                if let Some(m) = &manager {
                    m.ResetDevice(&device, token)?;
                    attributes.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, m)?;
                }
            }
        } else {
            attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        }
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path), &attributes)?;
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        reader.SetStreamSelection(VIDEO, true)?;
        let full = reader.GetNativeMediaType(VIDEO, 0)?.GetUINT64(&MF_MT_FRAME_SIZE)?;
        let size = fit(((full >> 32) as u32, full as u32), max);
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, (u64::from(size.0) << 32) | u64::from(size.1))?;
        reader.SetCurrentMediaType(VIDEO, None, &t)?;
        Ok(Self { reader, size, _manager: manager })
    }

    /// Goes to the keyframe at or before this moment.
    pub fn seek(&mut self, to: Micros) -> std::result::Result<(), PlatformError> {
        let at = PROPVARIANT::from(to.max(0) * 10);
        unsafe { self.reader.SetCurrentPosition(&GUID::zeroed(), &at)? };
        Ok(())
    }

    /// The next picture at or after `from`. Earlier ones are decoded but not copied, which is
    /// much cheaper. None at the end of the clip.
    pub fn next(&mut self, from: Micros) -> std::result::Result<Option<Picture>, PlatformError> {
        Ok(unsafe { self.read(from)? })
    }

    unsafe fn read(&mut self, from: Micros) -> Result<Option<Picture>> {
        let mut last: Option<(IMFSample, i64)> = None;
        loop {
            let (mut flags, mut time, mut sample) = (0, 0, None);
            self.reader.ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut time), Some(&mut sample))?;
            let ended = flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0;
            if let Some(s) = sample {
                let done = time / 10 >= from;
                last = Some((s, time / 10));
                if done {
                    break;
                }
            }
            if ended {
                // Looking past the end shows the last picture instead of nothing.
                break;
            }
        }
        let Some((sample, time)) = last else { return Ok(None) };
        let (width, height) = self.size;
        let row = width as usize * 4;
        let mut pixels = vec![0; row * height as usize];
        let buffer = sample.ConvertToContiguousBuffer()?;
        if let Ok(b) = buffer.cast::<IMF2DBuffer>() {
            let (mut data, mut pitch) = (std::ptr::null_mut(), 0);
            b.Lock2D(&mut data, &mut pitch)?;
            for y in 0..height as usize {
                let from = data.offset(pitch as isize * y as isize);
                std::ptr::copy_nonoverlapping(from, pixels.as_mut_ptr().add(y * row), row);
            }
            b.Unlock2D()?;
        } else {
            let (mut data, mut len) = (std::ptr::null_mut(), 0);
            buffer.Lock(&mut data, None, Some(&mut len))?;
            std::ptr::copy_nonoverlapping(data, pixels.as_mut_ptr(), pixels.len().min(len as usize));
            buffer.Unlock()?;
        }
        Ok(Some(Picture { time, width, height, pixels }))
    }
}

/// The largest even size that keeps the shape and is not larger than the original.
fn fit(full: (u32, u32), max: (u32, u32)) -> (u32, u32) {
    let (w, h) = (full.0.max(2) as f64, full.1.max(2) as f64);
    let scale = (f64::from(max.0) / w).min(f64::from(max.1) / h).min(1.0);
    let even = |v: f64| ((v * scale).round() as u32).max(2) & !1;
    (even(w), even(h))
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn sizes() {
        assert_eq!(fit((1920, 1080), (960, 960)), (960, 540));
        assert_eq!(fit((1728, 1080), (320, 180)), (288, 180));
        assert_eq!(fit((640, 360), (1920, 1080)), (640, 360));
        assert_eq!(fit((1920, 1080), (1, 1)), (2, 2));
    }
}
