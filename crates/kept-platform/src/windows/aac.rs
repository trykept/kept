//! Windows' own AAC encoder.

use super::video_encoder::read_buffer;
use crate::{AudioEncoder, PlatformError};
use kept_core::timeline::Block;
use kept_core::{AudioFormat, AudioPacket, BLOCK_FRAMES, CHANNELS, SAMPLE_RATE};
use std::collections::VecDeque;
use std::mem::ManuallyDrop;
use std::sync::{Arc, Mutex, PoisonError};
use windows::core::Result;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};

/// This encoder removes its own start-up delay. Checked by the `aac_round_trip` test.
const PRIMING: u32 = 0;

/// The silent packet for one bitrate, so it is made only once.
static SILENCE: Mutex<Option<(u32, Arc<[u8]>)>> = Mutex::new(None);

struct Encoder {
    transform: IMFTransform,
    format: AudioFormat,
    /// Blocks sent whose packets have not come back yet.
    waiting: VecDeque<i64>,
    sent: i64,
}

// The encoder is a free-threaded object and is only used through `&mut`.
unsafe impl Send for Encoder {}

pub fn new_aac_encoder(bitrate: u32) -> std::result::Result<Box<dyn AudioEncoder>, PlatformError> {
    let mut e = Encoder::new(bitrate)?;
    let mut made = SILENCE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, silence)) = made.as_ref().filter(|(b, _)| *b == bitrate) {
        e.format.silence = silence.clone();
        return Ok(Box::new(e));
    }
    // A second encoder makes the silent packet, so this one starts clean.
    let mut quiet = Encoder::new(bitrate)?;
    let samples = vec![0.0; BLOCK_FRAMES * CHANNELS].into_boxed_slice();
    let mut b = Block { index: 0, samples, silent: true };
    for index in 0..8 {
        b.index = index;
        if let Some(p) = quiet.run(&b)?.pop() {
            e.format.silence = p.data.load().map_err(|e| PlatformError::Os(e.to_string()))?;
        }
    }
    *made = Some((bitrate, e.format.silence.clone()));
    Ok(Box::new(e))
}

impl Encoder {
    fn new(bitrate: u32) -> Result<Self> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
            let transform: IMFTransform = CoCreateInstance(&AACMFTEncoder, None, CLSCTX_INPROC_SERVER)?;
            let common = |kind| -> Result<IMFMediaType> {
                let t = MFCreateMediaType()?;
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                t.SetGUID(&MF_MT_SUBTYPE, kind)?;
                t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, SAMPLE_RATE)?;
                t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, CHANNELS as u32)?;
                t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                Ok(t)
            };
            let input = common(&MFAudioFormat_PCM)?;
            input.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
            input.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, SAMPLE_RATE * 4)?;
            let output = common(&MFAudioFormat_AAC)?;
            output.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bitrate / 8)?;
            output.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)?;
            transform.SetInputType(0, &input, 0)?;
            transform.SetOutputType(0, &output, 0)?;
            let current = transform.GetOutputCurrentType(0)?;
            let mut data = vec![0; current.GetBlobSize(&MF_MT_USER_DATA)? as usize];
            current.GetBlob(&MF_MT_USER_DATA, &mut data, None)?;
            // The description follows 12 bytes of Windows' own fields.
            let asc = data.get(12..14).map_or(vec![0x11, 0x90], <[u8]>::to_vec);
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            let format = AudioFormat { asc, priming_frames: PRIMING, silence: Vec::new().into() };
            Ok(Self { transform, format, waiting: VecDeque::new(), sent: 0 })
        }
    }

    fn run(&mut self, b: &Block) -> Result<Vec<AudioPacket>> {
        let mut out = vec![];
        unsafe {
            let size = BLOCK_FRAMES * CHANNELS * 2;
            let buffer = MFCreateMemoryBuffer(size as u32)?;
            let mut data = std::ptr::null_mut();
            buffer.Lock(&mut data, None, None)?;
            for (n, s) in b.samples.iter().enumerate() {
                let v = (s.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
                (data as *mut i16).add(n).write(v);
            }
            buffer.Unlock()?;
            buffer.SetCurrentLength(size as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            let block = BLOCK_FRAMES as i64 * 10_000_000 / i64::from(SAMPLE_RATE);
            // The encoder counts its own time, so skipped silence does not confuse it.
            sample.SetSampleTime(self.sent * block)?;
            sample.SetSampleDuration(block)?;
            self.sent += 1;
            self.transform.ProcessInput(0, &sample, 0)?;
            self.waiting.push_back(b.index);

            loop {
                let sample = MFCreateSample()?;
                sample.AddBuffer(&MFCreateMemoryBuffer(8_192)?)?;
                let mut data =
                    MFT_OUTPUT_DATA_BUFFER { pSample: ManuallyDrop::new(Some(sample)), ..Default::default() };
                let mut status = 0;
                let result = self.transform.ProcessOutput(0, std::slice::from_mut(&mut data), &mut status);
                let sample = ManuallyDrop::take(&mut data.pSample);
                ManuallyDrop::drop(&mut data.pEvents);
                match (result, sample) {
                    (Ok(()), Some(s)) => {
                        let bytes = read_buffer(&s.ConvertToContiguousBuffer()?)?;
                        if let Some(block) = self.waiting.pop_front() {
                            out.push(AudioPacket { block, data: bytes.into() });
                        }
                    }
                    (Err(e), _) if e.code() != MF_E_TRANSFORM_NEED_MORE_INPUT => return Err(e),
                    _ => return Ok(out),
                }
            }
        }
    }
}

impl AudioEncoder for Encoder {
    fn format(&self) -> &AudioFormat {
        &self.format
    }

    fn encode(&mut self, b: &Block) -> std::result::Result<Vec<AudioPacket>, PlatformError> {
        Ok(self.run(b)?)
    }
}
