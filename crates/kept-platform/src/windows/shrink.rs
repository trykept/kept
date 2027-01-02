//! Encodes a saved clip's video again, on the graphics chip from start to finish.

use super::d3d::{adapters, create_device, monitor_of, Converter};
use super::video_encoder::{find, VideoEncoder};
use crate::{CaptureTarget, PlatformError};
use kept_core::settings::VideoSettings;
use kept_core::{Micros, VideoFormat, VideoPacket};
use std::path::Path;
use std::time::{Duration, Instant};
use windows::core::{Interface, Result, GUID, HSTRING};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

const FIRST_VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const PICTURES: usize = 8;
/// Sizes that a picture goes through to become a blur, all as upright as a phone. None is a whole
/// number of times another, so no step leaves the squares of the one before.
const BLUR: [(u32, u32); 9] =
    [(270, 480), (90, 160), (36, 64), (50, 90), (38, 68), (56, 100), (84, 150), (130, 232), (270, 480)];

/// How to make the new video.
#[derive(Debug, Clone)]
pub struct Again {
    /// With fewer pictures per second than the clip has, some are left out.
    pub settings: VideoSettings,
    /// The clip's own size.
    pub source: (u32, u32),
    pub size: (u32, u32),
    /// Bits per second to keep to, instead of the quality in the settings.
    pub rate: Option<u32>,
    /// Counted from the start of the file. The new video starts at zero.
    pub part: Option<(Micros, Micros)>,
    pub shape: Shape,
}

/// What to do with a picture of another shape.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Shape {
    /// All of it, with black around it.
    #[default]
    Plain,
    /// All of it, over the same picture, big and blurred.
    Whole,
    /// The middle, which fills the frame.
    Fill,
}

impl Again {
    pub fn new(settings: VideoSettings, source: (u32, u32), size: (u32, u32)) -> Self {
        Self { settings, source, size, rate: None, part: None, shape: Shape::Plain }
    }
}

/// Returns the new video. `progress` gets the time reached and may stop the work by returning
/// false, which gives None.
pub fn encode_again(
    path: &Path,
    how: &Again,
    adapter: Option<&str>,
    mut progress: impl FnMut(i64) -> bool,
) -> std::result::Result<Option<(VideoFormat, Vec<VideoPacket>)>, PlatformError> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
    }
    let mut problem = PlatformError::NoHardwareEncoder { codec: how.settings.codec };
    for a in adapters(monitor_of(CaptureTarget::PrimaryMonitor))? {
        if adapter.is_some_and(|w| !a.name.to_lowercase().contains(&w.to_lowercase())) {
            continue;
        }
        let Some(transform) = find(&a, how.settings.codec) else { continue };
        let made = create_device(&a.handle).and_then(|(device, context)| {
            let encoder = VideoEncoder::new(transform, &device, &how.settings, how.size, how.rate)?;
            run(path, &device, &context, encoder, how, &mut progress)
        });
        match made {
            Ok(v) => return Ok(v),
            Err(e) => problem = e.into(),
        }
    }
    Err(problem)
}

fn open(path: &Path, device: &ID3D11Device) -> Result<IMFSourceReader> {
    unsafe {
        let (mut token, mut manager) = (0, None);
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager = manager.ok_or_else(windows::core::Error::empty)?;
        manager.ResetDevice(device, token)?;
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 2)?;
        let attributes = attributes.ok_or_else(windows::core::Error::empty)?;
        attributes.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &manager)?;
        attributes.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path), &attributes)?;
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        reader.SetStreamSelection(FIRST_VIDEO, true)?;
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
        reader.SetCurrentMediaType(FIRST_VIDEO, None, &t)?;
        Ok(reader)
    }
}

fn run(
    path: &Path,
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    mut encoder: VideoEncoder,
    how: &Again,
    progress: &mut impl FnMut(i64) -> bool,
) -> Result<Option<(VideoFormat, Vec<VideoPacket>)>> {
    let reader = open(path, device)?;
    let size = how.source;
    let mut smaller = None;
    if how.size != size {
        let c = Converter::new(device, context, how.size, how.settings.fps)?;
        c.takes_video();
        smaller = Some(c);
    }
    // A picture this small is a blur once it is big again.
    // It grows a little at a time, since a big step would show its squares.
    let mut blur = vec![];
    if how.shape == Shape::Whole {
        for size in BLUR {
            let c = Converter::new(device, context, size, how.settings.fps)?;
            c.takes_video();
            blur.push(c);
        }
    }
    let (from, to) = how.part.unwrap_or((0, i64::MAX));
    if from > 0 {
        unsafe { reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(from * 10))? };
    }
    let step = 1_000_000 / i64::from(how.settings.fps.max(1));
    let mut due = 0;
    let desc = D3D11_TEXTURE2D_DESC {
        Width: size.0,
        Height: size.1,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_NV12,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
        ..Default::default()
    };
    let mut pictures = vec![];
    for _ in 0..PICTURES {
        let mut t = None;
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut t))? };
        pictures.push(t.ok_or_else(windows::core::Error::empty)?);
    }
    let (mut packets, mut sent) = (vec![], 0usize);
    let mut last_key = i64::MIN / 2;
    let mut alive = Instant::now();
    let mut wait = |encoder: &mut VideoEncoder, packets: &mut Vec<VideoPacket>, sent: usize| -> Result<()> {
        let new = encoder.receive()?;
        if new.is_empty() {
            if alive.elapsed() > Duration::from_secs(10) {
                return Err(windows::core::Error::new(MF_E_TRANSFORM_STREAM_CHANGE, "the encoder stopped"));
            }
            std::thread::sleep(Duration::from_millis(1));
        } else {
            alive = Instant::now();
        }
        packets.extend(new);
        let _ = sent;
        Ok(())
    };
    loop {
        let (mut flags, mut time, mut sample) = (0, 0, None);
        unsafe {
            reader.ReadSample(FIRST_VIDEO, 0, None, Some(&mut flags), Some(&mut time), Some(&mut sample))?;
        }
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            break;
        }
        let Some(sample) = sample else { continue };
        // Times in the file are rounded, so a picture may seem a little early.
        let pts = time / 10 - from;
        if pts < -1_000 || pts + 2_000 < due {
            continue;
        }
        if pts + from >= to - 1_000 {
            break;
        }
        let pts = pts.max(0);
        due = (due + step).max(pts - step);
        let picture = &pictures[sent % PICTURES];
        unsafe {
            let buffer: IMFDXGIBuffer = sample.GetBufferByIndex(0)?.cast()?;
            let mut texture: Option<ID3D11Texture2D> = None;
            buffer.GetResource(&ID3D11Texture2D::IID, &mut texture as *mut _ as *mut _)?;
            let texture = texture.ok_or_else(windows::core::Error::empty)?;
            // Decoded pictures may have extra rows at the bottom.
            let part = D3D11_BOX { left: 0, top: 0, front: 0, right: size.0, bottom: size.1, back: 1 };
            context.CopySubresourceRegion(
                picture,
                0,
                0,
                0,
                0,
                &texture,
                buffer.GetSubresourceIndex()?,
                Some(&part),
            );
        }
        while !encoder.wants_picture() || sent >= packets.len() + PICTURES - 1 {
            wait(&mut encoder, &mut packets, sent)?;
        }
        let key = pts - last_key >= crate::KEYFRAME_INTERVAL;
        match &mut smaller {
            Some(c) => {
                let made = match how.shape {
                    Shape::Whole => {
                        let (mut from, mut of) = (picture.clone(), size);
                        for b in &mut blur {
                            from = b.fill(&from, of)?;
                            of = b.size();
                        }
                        c.fill(&from, of)?;
                        c.over(picture, size)?
                    }
                    Shape::Fill => c.fill(picture, size)?,
                    Shape::Plain => c.convert(picture, size)?,
                };
                encoder.send(&made, pts, key)?
            }
            None => encoder.send(picture, pts, key)?,
        }
        if key {
            last_key = pts;
        }
        sent += 1;
        if !progress(pts) {
            return Ok(None);
        }
    }
    encoder.finish()?;
    while packets.len() < sent {
        wait(&mut encoder, &mut packets, sent)?;
    }
    Ok(Some((encoder.format().clone(), packets)))
}
