//! Finds every app that makes sound and records each one separately, on one thread.

use super::clock::Clock;
use super::processes::{process_is_running, process_path, program_name, stem, Processes};
use super::stream::Stream;
use crate::{AudioEvent, AudioOptions, AudioRecorder, PlatformError, MAX_APP_TRACKS};
use kept_core::{SourceId, SourceInfo, SourceKind, CHANNELS};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SendError, SyncSender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::core::{Interface, Result};
use windows::Win32::Foundation::E_ACCESSDENIED;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::*;

const READ_EVERY: Duration = Duration::from_millis(20);
const LOOK_EVERY: Duration = Duration::from_millis(250);
const LIST_PROCESSES_EVERY: Duration = Duration::from_secs(1);
const RETRY_MICROPHONE: Duration = Duration::from_secs(1);

struct Recorder {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl AudioRecorder for Recorder {
    fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn start_audio(
    o: AudioOptions,
    clock: Clock,
    out: SyncSender<AudioEvent>,
) -> std::result::Result<Box<dyn AudioRecorder>, PlatformError> {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let thread = std::thread::Builder::new()
        .name("audio".into())
        .spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            match Worker::new(o, clock, out.clone()) {
                // An error here only means nobody is listening any more.
                Ok(mut w) => drop(w.run(&flag)),
                Err(e) => drop(out.send(problem("Sound", e.to_string()))),
            }
            unsafe { CoUninitialize() };
        })
        .map_err(|e| PlatformError::Os(e.to_string()))?;
    Ok(Box::new(Recorder { stop, thread: Some(thread) }))
}

/// Whether a program is in a list of names, with or without `.exe`.
fn is_listed(list: &[String], name: &str) -> bool {
    list.iter().any(|l| stem(Path::new(l)) == name)
}

fn problem(source: &str, message: String) -> AudioEvent {
    AudioEvent::Problem { source: source.into(), message }
}

struct App {
    id: SourceId,
    kind: SourceKind,
    root: u32,
    stream: Stream,
}

struct Worker {
    o: AudioOptions,
    clock: Clock,
    out: SyncSender<AudioEvent>,
    devices: IMMDeviceEnumerator,
    apps: Vec<App>,
    /// Programs seen before, so one that restarts keeps its track.
    known: HashMap<PathBuf, (SourceId, SourceKind)>,
    processes: Processes,
    /// Apps not recorded for now, because their sound would include another app's.
    blocked: HashSet<u32>,
    told_private: HashSet<u32>,
    failed: HashSet<u32>,
    app_tracks: usize,
    next_id: u32,
    microphone: Option<(String, Stream)>,
    microphone_id: Option<SourceId>,
    microphone_problem: bool,
    everything: Option<(SourceId, Stream)>,
}

type Sent = std::result::Result<(), SendError<AudioEvent>>;

impl Worker {
    fn new(o: AudioOptions, clock: Clock, out: SyncSender<AudioEvent>) -> Result<Self> {
        Ok(Self {
            o,
            clock,
            out,
            devices: unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? },
            apps: vec![],
            known: HashMap::new(),
            processes: Processes::default(),
            blocked: HashSet::new(),
            told_private: HashSet::new(),
            failed: HashSet::new(),
            app_tracks: 0,
            // 0 is the mix.
            next_id: 1,
            microphone: None,
            microphone_id: None,
            microphone_problem: false,
            everything: None,
        })
    }

    fn run(&mut self, stop: &AtomicBool) -> Sent {
        let mut look = Instant::now();
        let mut check_microphone = look;
        let mut check_processes = look;
        while !stop.load(Ordering::Relaxed) {
            let now = Instant::now();
            if now >= look {
                look = now + LOOK_EVERY;
                let refresh = now >= check_processes;
                if refresh {
                    check_processes = now + LIST_PROCESSES_EVERY;
                }
                self.look_for_apps(refresh)?;
            }
            if self.o.record_microphone && now >= check_microphone {
                check_microphone = now + RETRY_MICROPHONE;
                self.check_microphone()?;
            }
            self.read()?;
            std::thread::sleep(READ_EVERY);
        }
        Ok(())
    }

    fn new_id(&mut self) -> SourceId {
        self.next_id += 1;
        SourceId(self.next_id - 1)
    }

    fn add(
        &mut self,
        kind: SourceKind,
        name: String,
        exe: Option<&Path>,
    ) -> std::result::Result<SourceId, SendError<AudioEvent>> {
        let id = self.new_id();
        let exe = exe.and_then(|e| e.file_name()).map(|e| e.to_string_lossy().into_owned());
        self.out.send(AudioEvent::SourceAdded(SourceInfo { id, kind, name, exe }))?;
        Ok(id)
    }

    /// Processes playing sound right now, on any output.
    fn playing(&self) -> Result<Vec<u32>> {
        let mut pids = vec![];
        unsafe {
            let outputs = self.devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            for n in 0..outputs.GetCount()? {
                let sessions = || -> Result<IAudioSessionEnumerator> {
                    outputs
                        .Item(n)?
                        .Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)?
                        .GetSessionEnumerator()
                };
                // A device can disappear while we look.
                let Ok(list) = sessions() else { continue };
                for s in 0..list.GetCount().unwrap_or(0) {
                    let pid = || -> Result<u32> {
                        let s = list.GetSession(s)?;
                        let active = s.GetState()? == AudioSessionStateActive;
                        if active {
                            s.cast::<IAudioSessionControl2>()?.GetProcessId()
                        } else {
                            Ok(0)
                        }
                    };
                    pids.extend(pid().ok().filter(|p| *p != 0));
                }
            }
        }
        Ok(pids)
    }

    fn look_for_apps(&mut self, refresh: bool) -> Sent {
        let ended: Vec<_> = self.apps.iter().filter(|a| !process_is_running(a.root)).map(|a| a.id).collect();
        for id in ended {
            self.apps.retain(|a| a.id != id);
            self.failed.clear();
            self.out.send(AudioEvent::SourceEnded(id))?;
        }
        let playing = self.playing().unwrap_or_default();
        if refresh || playing.iter().any(|p| self.processes.name(*p).is_none()) {
            self.processes = Processes::now();
            self.blocked.clear();
        }
        let mut roots: Vec<_> = playing.iter().map(|p| self.processes.root(*p)).collect();
        roots.sort_unstable();
        roots.dedup();
        if refresh {
            self.close_mixed(&roots)?;
        }
        for &root in &roots {
            let skip =
                root == std::process::id() || self.failed.contains(&root) || self.blocked.contains(&root);
            if !skip && !self.apps.iter().any(|a| a.root == root) {
                if let Some(path) = process_path(root) {
                    self.add_app(root, &path, &roots)?;
                }
            }
        }
        Ok(())
    }

    /// Windows records an app together with everything it started. Returns true when that
    /// would put another app's sound in this one's track.
    fn is_mixed(
        &mut self,
        root: u32,
        kind: SourceKind,
        playing: &[u32],
    ) -> std::result::Result<bool, SendError<AudioEvent>> {
        // The desktop starts nearly everything.
        if self.processes.name(root) == Some("explorer") {
            return Ok(true);
        }
        let started = self.processes.descendants(root);
        let never = |p: &&u32| self.processes.name(**p).is_some_and(|n| is_listed(&self.o.never_record, n));
        if let Some(private) = started.iter().find(never).and_then(|p| self.processes.name(*p)) {
            let app = self.processes.name(root).unwrap_or("an app").to_string();
            let message = format!(
                "its sound is left out, because it would include {private}, which is never recorded."
            );
            if self.told_private.insert(root) {
                self.out.send(problem(&app, message))?;
            }
            return Ok(true);
        }
        // Losing the game or a call would be worse than hearing something twice.
        let important = matches!(kind, SourceKind::Game | SourceKind::VoiceChat);
        Ok(!important && started.iter().any(|p| playing.contains(p)))
    }

    /// Stops recording apps that have started another app with sound.
    fn close_mixed(&mut self, playing: &[u32]) -> Sent {
        let open: Vec<_> = self.apps.iter().map(|a| (a.id, a.root, a.kind)).collect();
        for (id, root, kind) in open {
            if self.is_mixed(root, kind, playing)? {
                tracing::info!("paused the track of process {root}: it started another app with sound");
                self.apps.retain(|a| a.id != id);
                self.blocked.insert(root);
            }
        }
        Ok(())
    }

    fn add_app(&mut self, root: u32, path: &Path, playing: &[u32]) -> Sent {
        let name = stem(path);
        if is_listed(&self.o.never_record, &name) {
            return Ok(());
        }
        let is_game = self.o.game_pid.is_some_and(|g| self.processes.root(g) == root);
        let kind = if is_game {
            SourceKind::Game
        } else if is_listed(&self.o.voice_apps, &name) {
            SourceKind::VoiceChat
        } else if self.app_tracks < MAX_APP_TRACKS {
            SourceKind::App
        } else {
            SourceKind::OtherApps
        };
        if self.is_mixed(root, kind, playing)? {
            self.blocked.insert(root);
            return Ok(());
        }
        let title = program_name(path);
        if let Some(dir) = self.o.icons.clone() {
            let path = path.to_path_buf();
            // Reading it may take a moment, and sound cannot wait.
            std::thread::spawn(move || super::icons::keep(&dir, &path));
        }
        let stream = match Stream::app(root) {
            Ok(s) => s,
            Err(e) => {
                self.failed.insert(root);
                self.out.send(problem(&title, format!("its sound cannot be recorded separately: {e}")))?;
                return self.record_everything();
            }
        };
        let in_use = |id: &SourceId| self.apps.iter().any(|a| a.id == *id);
        let (id, kind) = match self.known.get(path).filter(|(id, _)| !in_use(id)) {
            Some(known) => *known,
            None => {
                self.app_tracks += usize::from(kind == SourceKind::App);
                let id = self.add(kind, title, Some(path))?;
                self.known.insert(path.into(), (id, kind));
                (id, kind)
            }
        };
        self.apps.push(App { id, kind, root, stream });
        Ok(())
    }

    /// The fallback when an app cannot be separated, so its sound is not lost.
    fn record_everything(&mut self) -> Sent {
        if self.everything.is_some() || !self.o.never_record.is_empty() {
            // This would include apps the user asked never to record.
            return Ok(());
        }
        let stream = unsafe { self.devices.GetDefaultAudioEndpoint(eRender, eConsole) };
        if let Ok(s) = stream.and_then(|d| Stream::output(&d)) {
            let id = self.add(SourceKind::AllSystem, "All system sound".into(), None)?;
            self.everything = Some((id, s));
        }
        Ok(())
    }

    fn find_microphone(&self) -> Result<(String, IMMDevice)> {
        unsafe {
            let id = |d: &IMMDevice| -> Result<String> {
                let raw = d.GetId()?;
                let text = raw.to_string().unwrap_or_default();
                CoTaskMemFree(Some(raw.0 as *const _));
                Ok(text)
            };
            if let Some(wanted) = self.o.microphone.as_ref().map(|m| m.to_lowercase()) {
                let all = self.devices.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
                for n in 0..all.GetCount()? {
                    let d = all.Item(n)?;
                    if device_name(&d).is_ok_and(|name| name.to_lowercase().contains(&wanted)) {
                        return Ok((id(&d)?, d));
                    }
                }
            }
            let d = self.devices.GetDefaultAudioEndpoint(eCapture, eConsole)?;
            Ok((id(&d)?, d))
        }
    }

    /// Opens the microphone, and follows the user when they switch to another one.
    fn check_microphone(&mut self) -> Sent {
        let error = match self.find_microphone() {
            Ok((id, _)) if self.microphone.as_ref().is_some_and(|(open, _)| *open == id) => return Ok(()),
            Ok((id, device)) => match Stream::microphone(&device) {
                Ok(s) => {
                    if self.microphone_id.is_none() {
                        self.microphone_id =
                            Some(self.add(SourceKind::Microphone, "Microphone".into(), None)?);
                    }
                    self.microphone = Some((id, s));
                    self.microphone_problem = false;
                    return Ok(());
                }
                Err(e) if e.code() == E_ACCESSDENIED => {
                    "Windows is blocking it. Allow desktop apps in Settings, Privacy & security, Microphone."
                        .to_string()
                }
                Err(e) => e.to_string(),
            },
            Err(e) => format!("none was found: {e}"),
        };
        if !std::mem::replace(&mut self.microphone_problem, true) {
            self.out.send(problem("Microphone", error))?;
        }
        Ok(())
    }

    fn read(&mut self) -> Sent {
        let (out, clock) = (&self.out, &self.clock);
        let mut gone = Ok(());
        let mut pass = |id: SourceId, pts, data| {
            if gone.is_ok() {
                gone = out.send(AudioEvent::Samples { id, pts, data });
            }
        };
        // A stream that fails is dropped, then found again by the next look.
        self.apps.retain(|a| a.stream.read(clock, |t, d| pass(a.id, t, d)).is_ok());
        if let Some((id, s)) = &self.everything {
            if s.read(clock, |t, d| pass(*id, t, d)).is_err() {
                self.everything = None;
            }
        }
        if let (Some((_, s)), Some(id)) = (&self.microphone, self.microphone_id) {
            let mono = self.o.mic_mono;
            let read = s.read(clock, |t, mut d| {
                if mono {
                    for f in d.as_chunks_mut::<CHANNELS>().0 {
                        let middle = (f[0] + f[1]) / 2.0;
                        f.fill(middle);
                    }
                }
                pass(id, t, d);
            });
            if read.is_err() {
                self.microphone = None;
            }
        }
        gone
    }
}

unsafe fn device_name(d: &IMMDevice) -> Result<String> {
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    let value = d.OpenPropertyStore(STGM_READ)?.GetValue(&PKEY_Device_FriendlyName)?;
    let raw = PropVariantToStringAlloc(&value)?;
    let text = raw.to_string().unwrap_or_default();
    CoTaskMemFree(Some(raw.0 as *const _));
    Ok(text)
}

/// The names of the microphones that are connected now.
pub fn microphones() -> Vec<String> {
    let list = || unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let all = devices.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
        let names = (0..all.GetCount()?).filter_map(|n| device_name(&all.Item(n).ok()?).ok());
        Ok::<_, windows::core::Error>(names.collect())
    };
    list().unwrap_or_default()
}
