//! The graphics chip's video encoder, through Media Foundation.
#![allow(non_upper_case_globals)] // Windows names its constants this way.

use super::d3d::Adapter;
use kept_core::mp4::codec_config;
use kept_core::settings::VideoSettings;
use kept_core::{Micros, VideoCodec, VideoFormat, VideoPacket};
use std::mem::ManuallyDrop;
use windows::core::{Interface, Result, GUID};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Variant::VARIANT;

pub struct VideoEncoder {
    transform: IMFTransform,
    events: IMFMediaEventGenerator,
    controls: ICodecAPI,
    _manager: IMFDXGIDeviceManager,
    streams: (u32, u32),
    /// Pictures the encoder has asked for and not received.
    wanted: u32,
    format: VideoFormat,
    frame_time: Micros,
}

fn subtype(codec: VideoCodec) -> GUID {
    match codec {
        VideoCodec::H264 => MFVideoFormat_H264,
        VideoCodec::Hevc => MFVideoFormat_HEVC,
        VideoCodec::Av1 => MFVideoFormat_AV1,
    }
}

fn pair(a: u32, b: u32) -> u64 {
    (u64::from(a) << 32) | u64::from(b)
}

/// Finds this chip's encoder. `None` means it has none for this codec.
pub fn find(adapter: &Adapter, codec: VideoCodec) -> Option<IMFTransform> {
    unsafe {
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 1).ok()?;
        let attributes = attributes?;
        let luid = (u64::from(adapter.luid.HighPart as u32) << 32) | u64::from(adapter.luid.LowPart);
        attributes.SetBlob(&MFT_ENUM_ADAPTER_LUID, &luid.to_le_bytes()).ok()?;
        let input =
            MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_NV12 };
        let output = MFT_REGISTER_TYPE_INFO { guidSubtype: subtype(codec), ..input };
        let (mut list, mut count) = (std::ptr::null_mut(), 0);
        MFTEnum2(
            MFT_CATEGORY_VIDEO_ENCODER,
            MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
            Some(&input),
            Some(&output),
            &attributes,
            &mut list,
            &mut count,
        )
        .ok()?;
        let found: Vec<Option<IMFActivate>> = (0..count as usize).map(|n| list.add(n).read()).collect();
        CoTaskMemFree(Some(list as *const _));
        found.into_iter().flatten().find_map(|a| a.ActivateObject::<IMFTransform>().ok())
    }
}

impl VideoEncoder {
    pub fn new(
        transform: IMFTransform,
        device: &ID3D11Device,
        s: &VideoSettings,
        (width, height): (u32, u32),
        // Bits per second to keep to, instead of a quality.
        fixed: Option<u32>,
    ) -> Result<Self> {
        unsafe {
            let attributes = transform.GetAttributes()?;
            attributes.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
            let _ = attributes.SetUINT32(&MF_LOW_LATENCY, 1);

            let (mut token, mut manager) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager = manager.ok_or_else(windows::core::Error::empty)?;
            manager.ResetDevice(device, token)?;
            transform.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)?;

            let controls: ICodecAPI = transform.cast()?;
            let rate = fixed.unwrap_or(s.quality.fallback_mbps(s.bitrate_mbps) * 1_000_000);
            let set = |what: &GUID, v: VARIANT| {
                if let Err(e) = controls.SetValue(what, &v) {
                    tracing::debug!("the encoder ignored a setting {what:?}: {e}");
                }
            };
            set(
                &CODECAPI_AVEncCommonRateControlMode,
                VARIANT::from(eAVEncCommonRateControlMode_PeakConstrainedVBR.0 as u32),
            );
            set(&CODECAPI_AVEncCommonMeanBitRate, VARIANT::from(rate));
            set(&CODECAPI_AVEncCommonMaxBitRate, VARIANT::from(rate + rate / 2));
            if let Some(level) = s.quality.level().filter(|_| fixed.is_none()) {
                // Calm scenes then take little space and busy ones get what they need.
                let mode = VARIANT::from(eAVEncCommonRateControlMode_Quality.0 as u32);
                let able = controls.SetValue(&CODECAPI_AVEncCommonRateControlMode, &mode).is_ok()
                    && controls.SetValue(&CODECAPI_AVEncCommonQuality, &VARIANT::from(level)).is_ok();
                if !able {
                    tracing::info!("the encoder cannot aim for a quality, so it aims for a bitrate");
                    set(
                        &CODECAPI_AVEncCommonRateControlMode,
                        VARIANT::from(eAVEncCommonRateControlMode_PeakConstrainedVBR.0 as u32),
                    );
                }
            }
            set(&CODECAPI_AVEncMPVDefaultBPictureCount, VARIANT::from(0u32));
            set(&CODECAPI_AVEncMPVGOPSize, VARIANT::from(s.fps));
            set(&CODECAPI_AVLowLatencyMode, VARIANT::from(true));

            let (mut input, mut output) = ([0], [0]);
            // Encoders with fixed stream numbers do not implement this, and use 0.
            let _ = transform.GetStreamIDs(&mut input, &mut output);
            let streams = (input[0], output[0]);

            let common = |kind: &GUID| -> Result<IMFMediaType> {
                let t = MFCreateMediaType()?;
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                t.SetGUID(&MF_MT_SUBTYPE, kind)?;
                t.SetUINT64(&MF_MT_FRAME_SIZE, pair(width, height))?;
                t.SetUINT64(&MF_MT_FRAME_RATE, pair(s.fps, 1))?;
                t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
                t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
                t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
                t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
                t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
                Ok(t)
            };
            let out = common(&subtype(s.codec))?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, rate)?;
            match s.codec {
                VideoCodec::H264 => out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?,
                VideoCodec::Hevc => {
                    out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH265VProfile_Main_420_8.0 as u32)?
                }
                VideoCodec::Av1 => {}
            }
            transform.SetOutputType(streams.1, &out, 0)?;
            transform.SetInputType(streams.0, &common(&MFVideoFormat_NV12)?, 0)?;
            transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;

            Ok(Self {
                events: transform.cast()?,
                transform,
                controls,
                _manager: manager,
                streams,
                wanted: 0,
                format: VideoFormat { codec: s.codec, width, height, fps: s.fps, parameter_sets: vec![] },
                frame_time: 1_000_000 / i64::from(s.fps),
            })
        }
    }

    /// No more pictures will come. The last packets follow through `receive`.
    pub fn finish(&self) -> Result<()> {
        unsafe {
            self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0)?;
            self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)
        }
    }

    pub fn wants_picture(&self) -> bool {
        self.wanted > 0
    }

    /// Known once the first keyframe has been encoded.
    pub fn format(&self) -> &VideoFormat {
        &self.format
    }

    pub fn send(&mut self, picture: &ID3D11Texture2D, pts: Micros, keyframe: bool) -> Result<()> {
        unsafe {
            if keyframe {
                self.controls.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32))?;
            }
            let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, picture, 0, false)?;
            buffer.SetCurrentLength(buffer.GetMaxLength()?)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(pts * 10)?;
            sample.SetSampleDuration(self.frame_time * 10)?;
            self.transform.ProcessInput(self.streams.0, &sample, 0)?;
        }
        self.wanted -= 1;
        Ok(())
    }

    /// Collects finished packets without waiting.
    pub fn receive(&mut self) -> Result<Vec<VideoPacket>> {
        let mut out = vec![];
        loop {
            let event = match unsafe { self.events.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                Ok(e) => e,
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(out),
                Err(e) => return Err(e),
            };
            unsafe {
                event.GetStatus()?.ok()?;
                match MF_EVENT_TYPE(event.GetType()? as i32) {
                    METransformNeedInput => self.wanted += 1,
                    METransformHaveOutput => out.extend(self.take_packet()?),
                    _ => {}
                }
            }
        }
    }

    unsafe fn take_packet(&mut self) -> Result<Option<VideoPacket>> {
        let mut data = MFT_OUTPUT_DATA_BUFFER { dwStreamID: self.streams.1, ..Default::default() };
        // Hardware encoders provide the sample. A few expect one instead.
        let info = self.transform.GetOutputStreamInfo(self.streams.1)?;
        if info.dwFlags
            & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32
            == 0
        {
            let sample = MFCreateSample()?;
            sample.AddBuffer(&MFCreateMemoryBuffer(info.cbSize)?)?;
            data.pSample = ManuallyDrop::new(Some(sample));
        }
        let mut status = 0;
        let result = self.transform.ProcessOutput(0, std::slice::from_mut(&mut data), &mut status);
        let sample = ManuallyDrop::take(&mut data.pSample);
        ManuallyDrop::drop(&mut data.pEvents);
        match result {
            Ok(()) => {}
            Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                let t = self.transform.GetOutputAvailableType(self.streams.1, 0)?;
                self.transform.SetOutputType(self.streams.1, &t, 0)?;
                return Ok(None);
            }
            Err(e) => return Err(e),
        }
        let Some(sample) = sample else { return Ok(None) };
        let bytes = read_buffer(&sample.ConvertToContiguousBuffer()?)?;
        let keyframe = sample.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0;
        let codec = self.format.codec;
        if keyframe && self.format.parameter_sets.is_empty() {
            self.format.parameter_sets = codec_config::parameter_sets(codec, &bytes);
            if self.format.parameter_sets.is_empty() {
                let t = self.transform.GetOutputCurrentType(self.streams.1)?;
                let mut header = vec![0; t.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER)? as usize];
                t.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut header, None)?;
                self.format.parameter_sets = header;
            }
        }
        Ok(Some(VideoPacket {
            pts: sample.GetSampleTime()? / 10,
            duration: self.frame_time,
            keyframe,
            data: codec_config::to_sample(codec, &bytes).into(),
        }))
    }
}

pub unsafe fn read_buffer(b: &IMFMediaBuffer) -> Result<Vec<u8>> {
    let (mut data, mut len) = (std::ptr::null_mut(), 0);
    b.Lock(&mut data, None, Some(&mut len))?;
    let bytes = std::slice::from_raw_parts(data, len as usize).to_vec();
    b.Unlock()?;
    Ok(bytes)
}

impl Drop for VideoEncoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            if let Ok(s) = self.transform.cast::<IMFShutdown>() {
                let _ = s.Shutdown();
            }
        }
    }
}
