//! Windows' own AAC decoder.

use super::video_encoder::read_buffer;
use crate::{AudioDecoder, PlatformError};
use kept_core::{AudioFormat, BLOCK_FRAMES, CHANNELS, SAMPLE_RATE};
use std::mem::ManuallyDrop;
use windows::core::Result;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};

struct Decoder {
    transform: IMFTransform,
    sent: i64,
}

// A free-threaded object, only used through `&mut`.
unsafe impl Send for Decoder {}

pub fn new_aac_decoder(f: &AudioFormat) -> std::result::Result<Box<dyn AudioDecoder>, PlatformError> {
    Ok(Box::new(Decoder::new(f)?))
}

impl Decoder {
    fn new(f: &AudioFormat) -> Result<Self> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
            let transform: IMFTransform = CoCreateInstance(&CMSAACDecMFT, None, CLSCTX_INPROC_SERVER)?;
            let input = MFCreateMediaType()?;
            input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            input.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
            input.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, SAMPLE_RATE)?;
            input.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, CHANNELS as u32)?;
            input.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)?;
            // 12 bytes of Windows' own fields, then the description from the file.
            let data = [&[0, 0, 0xfe, 0, 0, 0, 0, 0, 0, 0, 0, 0], &f.asc[..]].concat();
            input.SetBlob(&MF_MT_USER_DATA, &data)?;
            transform.SetInputType(0, &input, 0)?;
            // The decoder only takes output types exactly as it offers them.
            let output = (0..)
                .map_while(|n| transform.GetOutputAvailableType(0, n).ok())
                .find(|t| t.GetGUID(&MF_MT_SUBTYPE).is_ok_and(|g| g == MFAudioFormat_Float))
                .ok_or(MF_E_INVALIDMEDIATYPE)?;
            transform.SetOutputType(0, &output, 0)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            Ok(Self { transform, sent: 0 })
        }
    }

    unsafe fn run(&mut self, packet: &[u8]) -> Result<Vec<f32>> {
        let buffer = MFCreateMemoryBuffer(packet.len() as u32)?;
        let mut to = std::ptr::null_mut();
        buffer.Lock(&mut to, None, None)?;
        std::ptr::copy_nonoverlapping(packet.as_ptr(), to, packet.len());
        buffer.Unlock()?;
        buffer.SetCurrentLength(packet.len() as u32)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime(self.sent * BLOCK_FRAMES as i64 * 10_000_000 / i64::from(SAMPLE_RATE))?;
        self.sent += 1;
        self.transform.ProcessInput(0, &sample, 0)?;
        let mut out = vec![];
        loop {
            let sample = MFCreateSample()?;
            sample.AddBuffer(&MFCreateMemoryBuffer(65_536)?)?;
            let mut data =
                MFT_OUTPUT_DATA_BUFFER { pSample: ManuallyDrop::new(Some(sample)), ..Default::default() };
            let mut status = 0;
            let result = self.transform.ProcessOutput(0, std::slice::from_mut(&mut data), &mut status);
            let sample = ManuallyDrop::take(&mut data.pSample);
            ManuallyDrop::drop(&mut data.pEvents);
            match (result, sample) {
                (Ok(()), Some(s)) => {
                    let bytes = read_buffer(&s.ConvertToContiguousBuffer()?)?;
                    out.extend(bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)));
                }
                (Err(e), _) if e.code() != MF_E_TRANSFORM_NEED_MORE_INPUT => return Err(e),
                _ => return Ok(out),
            }
        }
    }
}

impl AudioDecoder for Decoder {
    fn decode(&mut self, packet: &[u8]) -> std::result::Result<Vec<f32>, PlatformError> {
        Ok(unsafe { self.run(packet)? })
    }
}
