//! Runs capture and encoding together on one thread.

use super::away;
use super::capture::{is_closed, Capture};
use super::clock::Clock;
use super::d3d::{adapters, create_device, monitor_of, monitor_size, Adapter, Converter};
use super::exclusive::Exclusive;
use super::video_encoder::{find, VideoEncoder};
use crate::*;
use kept_core::settings::VideoSettings;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::Arc;
use std::thread::JoinHandle;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};
use windows::Win32::Media::MediaFoundation::{MFShutdown, MFStartup, MFSTARTUP_LITE, MF_VERSION};
use windows::Win32::System::Threading::*;
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};

/// A picture that does not change is sent again this often.
const REPEAT_AFTER: Micros = 500_000;

/// Together less than one frame at 60 fps.
const SHORT_WAIT: Micros = 1_500;
const SHORT_WAITS: u32 = 6;

struct Recorder {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    adapter: String,
    copies: bool,
}

impl VideoRecorder for Recorder {
    fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }

    fn adapter_name(&self) -> &str {
        &self.adapter
    }

    fn copies_between_gpus(&self) -> bool {
        self.copies
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn start_video(
    target: CaptureTarget,
    s: &VideoSettings,
    clock: Clock,
    out: SyncSender<VideoEvent>,
) -> Result<Box<dyn VideoRecorder>, PlatformError> {
    start_video_with(target, s, clock, out, VideoOptions { hide_when_away: true, ..Default::default() })
}

pub fn start_video_with(
    target: CaptureTarget,
    s: &VideoSettings,
    clock: Clock,
    out: SyncSender<VideoEvent>,
    options: VideoOptions,
) -> Result<Box<dyn VideoRecorder>, PlatformError> {
    if is_closed(target) {
        return Err(PlatformError::TargetClosed);
    }
    let stop = Arc::new(AtomicBool::new(false));
    let (ready, started) = sync_channel(1);
    let (s, flag) = (s.clone(), stop.clone());
    let thread = std::thread::Builder::new()
        .name("video".into())
        .spawn(move || {
            let _system = System::start();
            let mut parts = match Parts::new(target, &s, clock, &options) {
                Ok(p) => p,
                Err(e) => return drop(ready.send(Err(e))),
            };
            let _ = ready.send(Ok((parts.adapter.name.clone(), !parts.adapter.drives_target)));
            let hidden = match target {
                CaptureTarget::Window(w) if options.hide_when_away => Some(w),
                _ => None,
            };
            let reason = match parts.run(s.fps, clock, &flag, hidden, &out) {
                Ok(r) => r,
                Err(_) if unsafe { parts.device.GetDeviceRemovedReason() }.is_err() => StopReason::DeviceLost,
                Err(e) => StopReason::Failed(e.to_string()),
            };
            drop(parts);
            let _ = out.send(VideoEvent::Stopped(reason));
        })
        .map_err(|e| PlatformError::Os(e.to_string()))?;
    let (adapter, copies) =
        started.recv().map_err(|_| PlatformError::Os("the video thread ended early".into()))??;
    Ok(Box::new(Recorder { stop, thread: Some(thread), adapter, copies }))
}

/// Windows services this thread needs.
struct System;

impl System {
    fn start() -> Self {
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
            let _ = MFStartup(MF_VERSION, MFSTARTUP_LITE);
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
        }
        Self
    }
}

impl Drop for System {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            RoUninitialize();
        }
    }
}

/// Wakes the thread once per frame. The ordinary system timer is too coarse for 60 fps.
struct Ticker(HANDLE);

impl Ticker {
    fn new() -> windows::core::Result<Self> {
        let flags = CREATE_WAITABLE_TIMER_HIGH_RESOLUTION;
        Ok(Self(unsafe { CreateWaitableTimerExW(None, None, flags, TIMER_ALL_ACCESS.0)? }))
    }

    fn wait(&self, time: Micros) {
        if time <= 0 {
            return;
        }
        unsafe {
            let due = -time * 10;
            if SetWaitableTimer(self.0, &due, 0, None, None, false).is_ok() {
                WaitForSingleObject(self.0, INFINITE);
            }
        }
    }
}

impl Drop for Ticker {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

struct Parts {
    // Dropped in this order: capture first, the device last.
    capture: Capture,
    exclusive: Exclusive,
    encoder: VideoEncoder,
    size: (u32, u32),
    converter: Converter,
    device: ID3D11Device,
    adapter: Adapter,
}

/// The clip's size: the screen's shape, at the chosen height or the screen's if that is lower.
fn clip_size(screen: (u32, u32), height: u32) -> (u32, u32) {
    let h = height.min(screen.1).max(2);
    let w = (u64::from(screen.0) * u64::from(h) / u64::from(screen.1.max(1))) as u32;
    ((w + 1) & !1, h & !1)
}

impl Parts {
    fn new(
        t: CaptureTarget,
        s: &VideoSettings,
        clock: Clock,
        o: &VideoOptions,
    ) -> Result<Self, PlatformError> {
        let monitor = monitor_of(t);
        let size = clip_size(monitor_size(monitor), s.height);
        let wanted = o.adapter.as_ref().map(|a| a.to_lowercase());
        let mut problem = None;
        for adapter in adapters(monitor)? {
            if wanted.as_ref().is_some_and(|w| !adapter.name.to_lowercase().contains(w)) {
                continue;
            }
            let Some(transform) = find(&adapter, s.codec) else { continue };
            let made = create_device(&adapter.handle).and_then(|(device, context)| {
                let encoder = VideoEncoder::new(transform, &device, s, size, None)?;
                Ok((Converter::new(&device, &context, size, s.fps)?, encoder, device))
            });
            match made {
                Ok((converter, encoder, device)) => {
                    let capture = Capture::start(t, &device, s.fps, clock)
                        .map_err(|e| PlatformError::CaptureUnavailable(e.to_string()))?;
                    let exclusive = Exclusive::new(t, &device)?;
                    return Ok(Self { capture, exclusive, encoder, size, converter, device, adapter });
                }
                Err(e) => {
                    tracing::warn!("{} could not start encoding: {e}", adapter.name);
                    problem = Some(e);
                }
            }
        }
        Err(problem.map_or(PlatformError::NoHardwareEncoder { codec: s.codec }, |e| e.into()))
    }

    /// Sends what the encoder has finished. Returns false when nobody listens any more.
    fn pass_on(&mut self, announced: &mut bool, out: &SyncSender<VideoEvent>) -> windows::core::Result<bool> {
        for packet in self.encoder.receive()? {
            if !*announced {
                if !packet.keyframe {
                    continue;
                }
                *announced = true;
                if out.send(VideoEvent::Format(self.encoder.format().clone())).is_err() {
                    return Ok(false);
                }
            }
            if out.send(VideoEvent::Packet(packet)).is_err() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn run(
        &mut self,
        fps: u32,
        clock: Clock,
        stop: &AtomicBool,
        hidden_when_away: Option<u64>,
        out: &SyncSender<VideoEvent>,
    ) -> windows::core::Result<StopReason> {
        let ticker = Ticker::new()?;
        let fps = i64::from(fps);
        let time_of = |n: i64| n * 1_000_000 / fps;
        let mut latest: Option<ID3D11Texture2D> = None;
        let mut fresh = false;
        let mut last_number = -1;
        let mut last_key = -KEYFRAME_INTERVAL;
        let mut announced = false;
        let mut ticks = 0u64;
        let mut is_away = false;
        while !stop.load(Ordering::Relaxed) {
            // Ask the encoder first: it only accepts a picture after it has requested one.
            if !self.pass_on(&mut announced, out)? {
                return Ok(StopReason::Requested);
            }
            let mut time = clock.now();
            let was_away = is_away;
            if let (Some(window), true) = (hidden_when_away, ticks.is_multiple_of(8)) {
                is_away = away::is_away(window);
            }
            // Read even while away, so the window's newest picture is there on return.
            let newest = self.capture.newest()?;
            let whole = !is_away && self.exclusive.needed(time, newest.as_ref());
            if is_away {
                self.exclusive.rest();
            }
            // A window that is closing cannot be captured again. The check below ends this then.
            if let Err(e) = self.capture.pause(whole) {
                if !self.capture.target_closed() {
                    return Err(e);
                }
            }
            if is_away {
                if !was_away {
                    // Drawn each time, since this happens rarely and the picture is large.
                    let picture = away::picture(&self.device, self.size)?;
                    latest = Some(self.converter.convert(&picture, self.size)?);
                    fresh = true;
                }
            } else if whole {
                if let Some((texture, content, shown)) = self.exclusive.newest(&clock) {
                    latest = Some(self.converter.convert(&texture, content)?);
                    fresh = true;
                    time = shown;
                }
            } else if let Some(p) = newest {
                latest = Some(self.converter.convert(&p.texture, p.content)?);
                fresh = true;
                time = p.time;
            }
            // Frames sit on an even grid, which editing programs handle best.
            let number = ((time * fps + 500_000) / 1_000_000).max(last_number + 1);
            let due = fresh || clock.now() - time_of(last_number) >= REPEAT_AFTER;
            // A busy chip may ask for the next picture a little late. Waiting for the next turn
            // would lose this one.
            for _ in 0..SHORT_WAITS {
                if !fresh || self.encoder.wants_picture() {
                    break;
                }
                ticker.wait(SHORT_WAIT);
                if !self.pass_on(&mut announced, out)? {
                    return Ok(StopReason::Requested);
                }
            }
            if let (Some(picture), true, true) = (&latest, due, self.encoder.wants_picture()) {
                let pts = time_of(number);
                let key = pts - last_key >= KEYFRAME_INTERVAL;
                self.encoder.send(picture, pts, key)?;
                if key {
                    last_key = pts;
                }
                last_number = number;
                fresh = false;
            }
            ticks += 1;
            if ticks.is_multiple_of(16) && self.capture.target_closed() {
                return Ok(StopReason::TargetClosed);
            }
            let now = clock.now();
            ticker.wait(time_of(now * fps / 1_000_000 + 1) - now);
        }
        Ok(StopReason::Requested)
    }
}

#[cfg(test)]
mod tests {
    use super::clip_size;

    #[test]
    fn clip_sizes() {
        assert_eq!(clip_size((2560, 1440), 1080), (1920, 1080));
        assert_eq!(clip_size((1920, 1080), 2160), (1920, 1080));
        assert_eq!(clip_size((1920, 1200), 1080), (1728, 1080));
        assert_eq!(clip_size((3440, 1440), 1080), (2580, 1080));
        assert_eq!(clip_size((1366, 768), 720), (1280, 720));
    }
}
