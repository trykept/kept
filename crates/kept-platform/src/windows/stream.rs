//! One stream of sound: an app, a microphone, or everything the PC plays.

use super::clock::Clock;
use kept_core::{Micros, CHANNELS, SAMPLE_RATE};
use std::mem::ManuallyDrop;
use std::sync::mpsc::{sync_channel, SyncSender};
use std::time::Duration;
use windows::core::{implement, Interface, Ref, Result, HRESULT};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PROPVARIANT_0_0, PROPVARIANT_0_0_0};
use windows::Win32::System::Com::{BLOB, CLSCTX_ALL};
use windows::Win32::System::Variant::VT_BLOB;

/// How much sound Windows keeps for us between reads, in 100 ns units.
const BUFFER: i64 = 2_000_000;

pub struct Stream {
    client: IAudioClient,
    capture: IAudioCaptureClient,
}

pub fn format() -> WAVEFORMATEX {
    let frame = (CHANNELS * 4) as u16;
    WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
        nChannels: CHANNELS as u16,
        nSamplesPerSec: SAMPLE_RATE,
        nAvgBytesPerSec: SAMPLE_RATE * u32::from(frame),
        nBlockAlign: frame,
        wBitsPerSample: 32,
        cbSize: 0,
    }
}

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Done(SyncSender<()>);

impl IActivateAudioInterfaceCompletionHandler_Impl for Done_Impl {
    fn ActivateCompleted(&self, _: Ref<IActivateAudioInterfaceAsyncOperation>) -> Result<()> {
        let _ = self.0.try_send(());
        Ok(())
    }
}

impl Stream {
    /// Sound from a process and everything it started.
    pub fn app(pid: u32) -> Result<Self> {
        let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                    TargetProcessId: pid,
                    ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
                },
            },
        };
        let mut value = PROPVARIANT::default();
        value.Anonymous.Anonymous = ManuallyDrop::new(PROPVARIANT_0_0 {
            vt: VT_BLOB,
            Anonymous: PROPVARIANT_0_0_0 {
                blob: BLOB { cbSize: size_of_val(&params) as u32, pBlobData: (&raw mut params).cast() },
            },
            ..Default::default()
        });
        // The value borrows `params`, so Windows must not free it.
        let value = ManuallyDrop::new(value);
        let (tx, rx) = sync_channel(1);
        let client: IAudioClient = unsafe {
            let done: IActivateAudioInterfaceCompletionHandler = Done(tx).into();
            let op = ActivateAudioInterfaceAsync(
                VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
                &IAudioClient::IID,
                Some(&*value),
                &done,
            )?;
            rx.recv_timeout(Duration::from_secs(3)).map_err(|_| windows::core::Error::from(E_FAIL))?;
            let (mut status, mut found) = (HRESULT(0), None::<windows::core::IUnknown>);
            op.GetActivateResult(&mut status, &mut found)?;
            status.ok()?;
            found.ok_or_else(windows::core::Error::empty)?.cast()?
        };
        Self::start(client, AUDCLNT_STREAMFLAGS_LOOPBACK)
    }

    /// Everything played on an output device.
    pub fn output(device: &IMMDevice) -> Result<Self> {
        let client = unsafe { device.Activate(CLSCTX_ALL, None)? };
        Self::start(client, AUDCLNT_STREAMFLAGS_LOOPBACK)
    }

    pub fn microphone(device: &IMMDevice) -> Result<Self> {
        Self::start(unsafe { device.Activate(CLSCTX_ALL, None)? }, 0)
    }

    fn start(client: IAudioClient, flags: u32) -> Result<Self> {
        unsafe {
            let flags = flags | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, BUFFER, 0, &format(), None)?;
            let capture = client.GetService()?;
            client.Start()?;
            Ok(Self { client, capture })
        }
    }

    /// Hands over everything recorded since the last call, in pieces.
    pub fn read(&self, clock: &Clock, mut each: impl FnMut(Micros, Vec<f32>)) -> Result<()> {
        unsafe {
            while self.capture.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags, mut time) = (std::ptr::null_mut(), 0, 0, 0);
                self.capture.GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut time))?;
                let count = frames as usize * CHANNELS;
                let samples = if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    vec![0.0; count]
                } else {
                    std::slice::from_raw_parts(data as *const f32, count).to_vec()
                };
                self.capture.ReleaseBuffer(frames)?;
                if frames == 0 {
                    break;
                }
                let bad_time = flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 != 0 || time == 0;
                let pts = if bad_time {
                    clock.now() - i64::from(frames) * 1_000_000 / i64::from(SAMPLE_RATE)
                } else {
                    clock.from_100ns(time as i64)
                };
                each(pts, samples);
            }
        }
        Ok(())
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = unsafe { self.client.Stop() };
    }
}
