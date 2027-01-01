//! Plays a clip with its apps mixed live, so changes are heard at once.

use super::aac_decoder::new_aac_decoder;
use super::pictures::{Picture, Pictures};
use crate::{AudioDecoder, PlatformError};
use kept_core::buffer::ClipData;
use kept_core::mixer::limit;
use kept_core::{Micros, BLOCK_FRAMES, CHANNELS, SAMPLE_RATE};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;
use windows::core::Result;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;

/// How far ahead sound is prepared. Changes to the apps are heard after this long.
const AHEAD: u32 = SAMPLE_RATE / 15;

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    playing: AtomicBool,
    /// What is heard now, from the clip's start.
    position: AtomicI64,
    /// Where to go, and a number that grows with every request.
    target: AtomicI64,
    seeks: AtomicU64,
    /// Volumes as f32 bits, for every track but the mix.
    gains: Vec<AtomicU32>,
}

pub struct Player {
    shared: Arc<Shared>,
    length: Micros,
    threads: Vec<JoinHandle<()>>,
}

impl Player {
    /// Starts paused. `show` gets pictures no larger than `size`, on another thread.
    pub fn open(
        path: &Path,
        clip: ClipData,
        size: (u32, u32),
        mut show: impl FnMut(Picture) + Send + 'static,
    ) -> std::result::Result<Self, PlatformError> {
        let length = clip.end - clip.start;
        let gains = clip.tracks.iter().skip(1).map(|_| AtomicU32::new(0)).collect();
        let shared = Arc::new(Shared { gains, seeks: AtomicU64::new(1), ..Default::default() });
        let path: PathBuf = path.into();
        let (s, a) = (shared.clone(), shared.clone());
        let start = |name: &str, f: Box<dyn FnOnce() + Send>| {
            let t = std::thread::Builder::new().name(name.into()).spawn(f);
            t.map_err(|e| PlatformError::Os(e.to_string()))
        };
        let mut player = Self { shared, length, threads: vec![] };
        player.threads.push(start(
            "pictures",
            Box::new(move || {
                let opened =
                    Pictures::open(&path, size, true).or_else(|_| Pictures::open(&path, size, false));
                if let Err(e) = opened.and_then(|p| pictures(p, &s, &mut show)) {
                    tracing::warn!("the picture stopped: {e}");
                }
            }),
        )?);
        player.threads.push(start(
            "sound",
            Box::new(move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                }
                while !a.stop.load(Relaxed) {
                    // A headset may be unplugged: the next default device takes over.
                    if let Err(e) = Sound::open().and_then(|o| sound(&clip, &a, &o, length)) {
                        tracing::info!("sound restarts: {e}");
                        without_sound(&a, length);
                    }
                }
            }),
        )?);
        Ok(player)
    }

    pub fn set_gain(&self, app: usize, gain: f32) {
        if let Some(g) = self.shared.gains.get(app) {
            g.store(gain.to_bits(), Relaxed);
        }
    }

    pub fn play(&self) {
        if self.position() >= self.length - 50_000 {
            self.seek(0);
        }
        self.shared.playing.store(true, Relaxed);
    }

    pub fn pause(&self) {
        self.shared.playing.store(false, Relaxed);
    }

    pub fn is_playing(&self) -> bool {
        self.shared.playing.load(Relaxed)
    }

    pub fn seek(&self, to: Micros) {
        let to = to.clamp(0, self.length);
        self.shared.target.store(to, Relaxed);
        self.shared.position.store(to, Relaxed);
        self.shared.seeks.fetch_add(1, Relaxed);
    }

    pub fn position(&self) -> Micros {
        self.shared.position.load(Relaxed).clamp(0, self.length)
    }

    pub fn length(&self) -> Micros {
        self.length
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.shared.stop.store(true, Relaxed);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

fn pictures(
    mut p: Pictures,
    s: &Shared,
    show: &mut impl FnMut(Picture),
) -> std::result::Result<(), PlatformError> {
    let mut seen = 0;
    let mut ready: Option<Picture> = None;
    let mut ended = false;
    while !s.stop.load(Relaxed) {
        let seeks = s.seeks.load(Relaxed);
        if seeks != seen {
            seen = seeks;
            let to = s.target.load(Relaxed);
            p.seek(to)?;
            ended = false;
            // Frames are up to 1/30 s long, and the one on screen at this moment is wanted.
            ready = None;
            if let Some(picture) = p.next(to - 8_000)? {
                show(picture);
            }
            continue;
        }
        let now = s.position.load(Relaxed);
        if ready.is_none() && !ended {
            // Pictures that are already late are skipped, except when that would show nothing.
            ready = p.next(now - 50_000)?;
            ended = ready.is_none();
        }
        match &ready {
            Some(r) if r.time <= now => show(ready.take().unwrap_or_else(|| unreachable!())),
            _ => std::thread::sleep(Duration::from_millis(if s.playing.load(Relaxed) { 3 } else { 15 })),
        }
    }
    Ok(())
}

/// The output device.
struct Sound {
    client: IAudioClient,
    render: IAudioRenderClient,
    size: u32,
}

impl Sound {
    fn open() -> Result<Self> {
        unsafe {
            let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = all.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            let format = super::stream::format();
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, &format, None)?;
            let (render, size) = (client.GetService()?, client.GetBufferSize()?);
            Ok(Self { client, render, size })
        }
    }

    fn waiting(&self) -> Result<u32> {
        unsafe { self.client.GetCurrentPadding() }
    }

    fn write(&self, samples: &[f32]) -> Result<()> {
        let frames = (samples.len() / CHANNELS) as u32;
        unsafe {
            let to = self.render.GetBuffer(frames)?;
            std::ptr::copy_nonoverlapping(samples.as_ptr(), to as *mut f32, samples.len());
            self.render.ReleaseBuffer(frames, 0)
        }
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        let _ = unsafe { self.client.Stop() };
    }
}

/// One app's decoder. Apps that are off have none, which saves time and memory.
struct App {
    decoder: Box<dyn AudioDecoder>,
    next: usize,
    block: i64,
    samples: Vec<f32>,
}

/// Plays until the player closes. Returns an error when the device fails.
fn sound(clip: &ClipData, s: &Shared, out: &Sound, length: Micros) -> Result<()> {
    let lead = clip.start * i64::from(SAMPLE_RATE) / 1_000_000;
    let priming = i64::from(clip.audio_format.priming_frames);
    let mut apps: Vec<Option<App>> = s.gains.iter().map(|_| None).collect();
    let mut volumes = vec![0.0f32; apps.len()];
    let (mut seen, mut written, mut running) = (0, 0i64, false);
    while !s.stop.load(Relaxed) {
        let seeks = s.seeks.load(Relaxed);
        if seeks != seen || s.playing.load(Relaxed) != running {
            unsafe {
                let _ = out.client.Stop();
                out.client.Reset()?;
            }
            // What was prepared but not heard is made again.
            let at = if seeks != seen { s.target.load(Relaxed) } else { s.position.load(Relaxed) };
            written = at * i64::from(SAMPLE_RATE) / 1_000_000;
            s.position.store(at, Relaxed);
            seen = seeks;
            apps.iter_mut().for_each(|a| *a = None);
            running = s.playing.load(Relaxed);
            if running {
                unsafe { out.client.Start()? };
            }
        }
        if !running {
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        let waiting = out.waiting()?;
        let heard = (written - i64::from(waiting)) * 1_000_000 / i64::from(SAMPLE_RATE);
        if s.seeks.load(Relaxed) == seen {
            s.position.store(heard.min(length), Relaxed);
        }
        if heard >= length {
            s.playing.store(false, Relaxed);
            continue;
        }
        let want = AHEAD.min(out.size).saturating_sub(waiting) as usize;
        if want < 256 {
            std::thread::sleep(Duration::from_millis(5));
            continue;
        }
        let mut mix = vec![0.0f32; want * CHANNELS];
        for (n, app) in apps.iter_mut().enumerate() {
            let (from, to) = (volumes[n], f32::from_bits(s.gains[n].load(Relaxed)));
            volumes[n] = to;
            if from == 0.0 && to == 0.0 {
                *app = None;
                continue;
            }
            let frame = written + lead + priming;
            // Volumes move over the whole piece, which avoids clicks.
            let step = (to - from) / want as f32;
            if let Err(e) = add(clip, n, app, frame, &mut mix, |i| from + step * i as f32) {
                tracing::debug!("an app's sound could not be read: {e}");
            }
        }
        mix.iter_mut().for_each(|v| *v = limit(*v));
        out.write(&mix)?;
        written += want as i64;
    }
    Ok(())
}

/// Adds an app's sound from `frame` on.
fn add(
    clip: &ClipData,
    n: usize,
    app: &mut Option<App>,
    frame: i64,
    mix: &mut [f32],
    gain: impl Fn(usize) -> f32,
) -> std::result::Result<(), PlatformError> {
    let packets = &clip.tracks[n + 1].packets;
    let size = BLOCK_FRAMES as i64;
    let mut done = 0;
    while done < mix.len() / CHANNELS {
        let at = frame + done as i64;
        let block = at.div_euclid(size);
        if app.as_ref().is_none_or(|a| a.block > block) {
            // Starting a block early gives the decoder what it needs for a clean start.
            let first = (block - 1).max(0);
            let decoder = new_aac_decoder(&clip.audio_format)?;
            *app = Some(App { decoder, next: first as usize, block: first - 1, samples: vec![] });
        }
        let Some(a) = app else { break };
        while a.block < block {
            let packet = match packets.get(a.next) {
                Some(p) => p.data.load().map_err(|e| PlatformError::Os(e.to_string()))?,
                None => clip.audio_format.silence.clone(),
            };
            a.next += 1;
            for b in a.decoder.decode(&packet)?.as_chunks::<{ BLOCK_FRAMES * CHANNELS }>().0 {
                a.samples = b.to_vec();
                a.block += 1;
            }
        }
        let offset = at.rem_euclid(size) as usize;
        let count = (BLOCK_FRAMES - offset).min(mix.len() / CHANNELS - done);
        for i in 0..count {
            let g = gain(done + i);
            for c in 0..CHANNELS {
                mix[(done + i) * CHANNELS + c] += a.samples[(offset + i) * CHANNELS + c] * g;
            }
        }
        done += count;
    }
    Ok(())
}

/// Keeps the picture moving while no sound device works, and tries again after a second.
fn without_sound(s: &Shared, length: Micros) {
    for _ in 0..100 {
        if s.stop.load(Relaxed) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
        if s.playing.load(Relaxed) && s.position.fetch_add(10_000, Relaxed) + 10_000 >= length {
            s.playing.store(false, Relaxed);
        }
    }
}
