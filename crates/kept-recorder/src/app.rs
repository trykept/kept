//! The tray program: watches for games, records them, and saves clips when asked.

use crate::decide::{recovery_message, should_switch, should_use_window, Running, Shown};
use crate::hotkeys::Hotkeys;
use crate::libraries;
use crate::session::{Backends, SaveRequest, SaveResult, Session, SessionStatus};
use crate::tray::{Choice, Menu, Tray};
use crate::window::{Event, Window};
use kept_core::games::{identify_game, recognize_game, GameId};
use kept_core::settings::{CaptureMode, Settings, MAX_SECONDS, MIN_SECONDS};
use kept_core::status::{Report, Status};
use kept_core::{mp4, naming, spill, texts, tr};
use kept_platform::paths::Paths;
use kept_platform::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};
use windows::core::w;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
};

const LOOK: usize = 1;
const LOOK_EVERY: u32 = 2_000;
const SAVING: usize = 2;
const SAVING_EVERY: u32 = 100;
/// Looks without a picture before the user is told, about six seconds.
const LOOKS_WITHOUT_PICTURE: u32 = 3;
const TRY_AGAIN: Duration = Duration::from_secs(10);

struct Active {
    session: Session,
    clock: Clock,
    game: GameId,
    /// None when recording the desktop.
    running: Option<Running>,
    /// The window being recorded. The session reads it whenever it starts the picture.
    window: Arc<AtomicU64>,
    looks_without_picture: u32,
    told_no_picture: bool,
    told_problem: bool,
}

impl Active {
    fn pid(&self) -> Option<u32> {
        self.running.as_ref().map(|r| r.pid)
    }
}

pub struct App {
    window: Window,
    tray: Tray,
    paths: Paths,
    settings: Settings,
    /// The file has a mistake, so it must not be overwritten.
    settings_broken: bool,
    settings_time: Option<SystemTime>,
    hotkeys: Option<Hotkeys>,
    libraries: Vec<PathBuf>,
    windows_games: Vec<String>,
    active: Option<Active>,
    /// The last recording, whose footage can be saved for a while after it ended.
    recent: Option<Active>,
    /// A recording of the desktop, beside whatever else is going on.
    desktop: Option<Active>,
    /// Settings changed during a long recording, so the recording starts again after it.
    outdated: bool,
    /// Files that long recordings have finished.
    finished: (Sender<SaveResult>, Receiver<SaveResult>),
    /// Long recordings that are about to finish.
    ending: u32,
    /// Another game in front of the recorded one, and for how many looks.
    other: (u32, u32),
    /// Sessions finishing their last clips.
    stopping: Vec<JoinHandle<()>>,
    saving: Vec<Receiver<SaveResult>>,
    /// A program that is not a game, so it need not be checked again.
    not_a_game: u32,
    failed: Option<(Option<u32>, Instant)>,
}

fn local_time() -> String {
    let t = unsafe { GetLocalTime() };
    format!("{:04}-{:02}-{:02} {:02}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

/// None when the window was closed.
fn shown(window: u64) -> Option<Shown> {
    let (w, mut r) = (HWND(window as *mut _), RECT::default());
    unsafe {
        GetWindowRect(w, &mut r).ok()?;
        let visible = IsWindowVisible(w).as_bool() && !IsIconic(w).as_bool();
        Some(Shown { visible, area: i64::from(r.right - r.left) * i64::from(r.bottom - r.top) })
    }
}

fn modified(p: &Path) -> Option<SystemTime> {
    p.metadata().and_then(|m| m.modified()).ok()
}

/// Adds or removes the entry that starts Kept when the user signs in.
fn start_with_windows(on: bool) -> Result<(), String> {
    let (key, name) = (w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"), w!("Kept"));
    unsafe {
        let mut old = [0u16; 1_024];
        let mut size = size_of_val(&old) as u32;
        let data = Some(old.as_mut_ptr().cast());
        let found = RegGetValueW(HKEY_CURRENT_USER, key, name, RRF_RT_REG_SZ, None, data, Some(&mut size));
        let result = if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let value: Vec<u16> = format!("\"{}\"\0", exe.display()).encode_utf16().collect();
            if found.is_ok() && old.starts_with(&value) {
                return Ok(());
            }
            let size = size_of_val(&value[..]) as u32;
            RegSetKeyValueW(HKEY_CURRENT_USER, key, name, REG_SZ.0, Some(value.as_ptr().cast()), size)
        } else if found.is_ok() {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, key, name)
        } else {
            return Ok(());
        };
        result.ok().map_err(|e| e.message())
    }
}

impl App {
    pub fn new(paths: Paths) -> windows::core::Result<Self> {
        texts::set_spanish(shell::spanish(Default::default()));
        let window = Window::new(&paths.window_class)?;
        let tray = Tray::new(&window, "Kept")?;
        let mut app = Self {
            window,
            tray,
            settings: Settings::default(),
            settings_broken: false,
            settings_time: None,
            hotkeys: None,
            libraries: vec![],
            windows_games: vec![],
            active: None,
            recent: None,
            desktop: None,
            outdated: false,
            finished: channel(),
            ending: 0,
            other: (0, 0),
            stopping: vec![],
            saving: vec![],
            not_a_game: 0,
            failed: None,
            paths,
        };
        if !app.paths.settings.exists() {
            app.settings.clip_dir = app.paths.clips.clone();
            app.write_settings();
        }
        app.load_settings();
        app.clean_up();
        Ok(app)
    }

    /// Deals with what a crash or power cut left behind.
    fn clean_up(&self) {
        if self.paths.buffer.exists() {
            let _ = spill::remove_leftovers(&self.paths.buffer, process_is_running);
        }
        if self.settings.clip_dir.exists() {
            match mp4::recover_partials(&self.settings.clip_dir) {
                Ok(found) => {
                    if let Some(message) = recovery_message(&found) {
                        self.tray.notify(&message);
                    }
                }
                Err(e) => tracing::warn!("could not look for interrupted clips: {e}"),
            }
        }
    }

    pub fn run(mut self) {
        tracing::info!("started");
        self.window.start_timer(LOOK, LOOK_EVERY);
        self.look();
        self.show_status();
        while let Some(e) = self.window.next_event() {
            match e {
                Event::Hotkey { index, at } => {
                    let s = self.settings_now();
                    match s.hotkeys.get(index) {
                        Some(h) => self.save(h.seconds, at, false),
                        None => match index - s.hotkeys.len() {
                            0 => self.toggle_long(),
                            1 => self.toggle_desktop(),
                            _ => self.screenshot(),
                        },
                    }
                }
                Event::Save { seconds, at } => self.save_first(seconds, at),
                Event::StartedAgain => self.open_library(),
                Event::TaskbarRestarted => self.tray.add(),
                Event::Timer(LOOK) => {
                    self.look();
                    self.show_status();
                }
                Event::Timer(_) => self.check_saves(),
                Event::TrayClicked => {
                    let can_save = self.footage().is_some();
                    let menu = Menu {
                        status: self.status(),
                        can_save,
                        long: self.is_long(),
                        desktop: self.desktop.is_some(),
                        starts_with_windows: self.settings.start_with_system,
                    };
                    match self.tray.menu(&menu) {
                        Some(Choice::Long) => self.toggle_long(),
                        Some(Choice::Desktop) => self.toggle_desktop(),
                        Some(Choice::Screenshot) => self.screenshot(),
                        Some(Choice::Open) => self.open_library(),
                        Some(Choice::Save) => self.save_first(None, Instant::now()),
                        Some(Choice::OpenClips) => {
                            let _ = std::fs::create_dir_all(&self.settings.clip_dir);
                            shell::open(&self.settings.clip_dir);
                        }
                        Some(Choice::OpenSettings) => shell::open(&self.paths.settings),
                        Some(Choice::StartWithWindows) => self.toggle_start(),
                        Some(Choice::Quit) => break,
                        None => {}
                    }
                }
            }
        }
        for a in [self.active.take(), self.recent.take(), self.desktop.take()].into_iter().flatten() {
            self.stop(a);
        }
        for t in self.stopping.drain(..) {
            let _ = t.join();
        }
    }

    fn status(&self) -> String {
        match &self.active {
            Some(a) => match a.session.status() {
                SessionStatus::Problem(p) => tr!("Not recording {}: {p}", "No se graba {}: {p}", a.game.name),
                SessionStatus::Starting => tr!("Starting to record {}", "Empezando a grabar {}", a.game.name),
                SessionStatus::WaitingForWindow => {
                    tr!("Waiting for the window of {}", "Esperando la ventana de {}", a.game.name)
                }
                _ => tr!("Recording {}", "Grabando {}", a.game.name),
            },
            None if self.settings.mode == CaptureMode::Off => {
                tr!("Recording is off", "La grabación está desactivada")
            }
            None => tr!("Waiting for a game", "Esperando un juego"),
        }
    }

    /// For the title bar of Kept's window.
    fn show_status(&self) {
        let status = match &self.active {
            Some(a) => match a.session.status() {
                SessionStatus::Problem(_) => Status::Problem(a.game.name.clone()),
                SessionStatus::Starting | SessionStatus::WaitingForWindow => {
                    Status::Starting(a.game.name.clone())
                }
                _ => Status::Recording(a.game.name.clone()),
            },
            None if self.settings.mode == CaptureMode::Off => Status::Off,
            None => Status::Waiting,
        };
        let report = Report { status, long: self.is_long(), desktop: self.desktop.is_some() };
        self.window.set_title(&report.to_title());
    }

    /// Kept's window is a program of its own, so it uses no memory while closed.
    fn open_library(&self) {
        let program = std::env::current_exe().map(|p| p.with_file_name("kept-library.exe"));
        match program {
            Ok(p) if p.exists() => shell::open(&p),
            _ => self.tray.notify(&tr!(
                "Kept's window is missing. Installing Kept again brings it back.",
                "Falta la ventana de Kept. Al volver a instalar Kept se recupera."
            )),
        }
    }

    fn write_settings(&mut self) {
        if let Err(e) = self.settings.save(&self.paths.settings) {
            self.tray.notify(&tr!(
                "The settings could not be saved: {e}",
                "No se pudieron guardar los ajustes: {e}"
            ));
        }
        self.settings_time = modified(&self.paths.settings);
    }

    fn load_settings(&mut self) {
        self.settings_time = modified(&self.paths.settings);
        let mut new = match Settings::load(&self.paths.settings) {
            Ok((s, warnings)) => {
                self.settings_broken = false;
                if !warnings.is_empty() {
                    self.tray.notify(&warnings.join("\n"));
                }
                s
            }
            Err(e) => {
                tracing::warn!("{e}");
                self.settings_broken = true;
                self.tray.notify(&tr!(
                    "The previous settings are still in use: {e}",
                    "Se siguen usando los ajustes anteriores: {e}"
                ));
                if self.hotkeys.is_some() {
                    return;
                }
                Settings::default()
            }
        };
        if new.clip_dir.as_os_str().is_empty() {
            new.clip_dir = self.paths.clips.clone();
        }
        // These cannot change during a recording, so it starts again.
        let recording = |s: &Settings| {
            let s = s.clone();
            (
                s.clip_dir,
                s.mode,
                s.after_hotkey_seconds,
                s.hotkeys,
                s.video,
                s.audio,
                s.games,
                s.record_desktop,
            )
        };
        if recording(&self.settings) != recording(&new) {
            if self.is_long() {
                self.outdated = true;
            } else {
                self.finish_recording();
            }
        }
        self.settings = new;
        texts::set_spanish(shell::spanish(self.settings.language));
        self.libraries = libraries::find();
        self.windows_games = libraries::windows_games();
        self.not_a_game = 0;
        self.failed = None;
        // The old keys must be free before the new ones are registered.
        self.hotkeys = None;
        let mut keys: Vec<_> = self.settings.hotkeys.iter().map(|h| h.keys.clone()).collect();
        let more = &self.settings.keys;
        keys.extend([more.long.clone(), more.desktop.clone(), more.screenshot.clone()]);
        let (hotkeys, errors) = Hotkeys::register(&self.window, &keys);
        self.hotkeys = Some(hotkeys);
        if !errors.is_empty() {
            self.tray.notify(&errors.join("\n"));
        }
        if let Err(e) = start_with_windows(self.settings.start_with_system) {
            self.tray.notify(&tr!(
                "\"Start with Windows\" could not be changed: {e}",
                "No se pudo cambiar \"Iniciar con Windows\": {e}"
            ));
        }
    }

    fn toggle_start(&mut self) {
        if self.settings_broken {
            self.tray.notify(&tr!(
                "Fix the mistake in the settings file first.",
                "Corrige antes el error del archivo de ajustes."
            ));
            return;
        }
        let on = !self.settings.start_with_system;
        match start_with_windows(on) {
            Ok(()) => {
                self.settings.start_with_system = on;
                self.write_settings();
            }
            Err(e) => self.tray.notify(&tr!(
                "\"Start with Windows\" could not be changed: {e}",
                "No se pudo cambiar \"Iniciar con Windows\": {e}"
            )),
        }
    }

    /// Runs every two seconds.
    fn look(&mut self) {
        if modified(&self.paths.settings) != self.settings_time {
            self.load_settings();
        }
        self.stopping.retain(|t| !t.is_finished());
        if let Some(a) = &self.active {
            a.session.take_notices().iter().for_each(|n| self.tray.notify(n));
            let gone = a.pid().is_some_and(|p| !process_is_running(p));
            if gone || a.session.status() == SessionStatus::Ended {
                self.finish_recording();
            }
        }
        if let Some(a) = &self.desktop {
            a.session.take_notices().iter().for_each(|n| self.tray.notify(n));
            // It ends by itself when the disk is full.
            if a.session.status() != SessionStatus::Starting && !a.session.is_long() {
                let a = self.desktop.take();
                a.into_iter().for_each(|a| self.stop(a));
            }
        }
        if self.outdated && !self.is_long() {
            self.outdated = false;
            self.finish_recording();
        }
        self.check_finished();
        shell::stay_awake(self.is_long() || self.desktop.is_some());
        if self.recent.as_ref().is_some_and(|a| a.session.is_over()) {
            self.recent = None;
        }
        self.explain_missing_picture();
        if let Some((pid, window, game)) = self.game_in_front() {
            self.look_at(pid, window, game);
        } else if self.active.is_none() && self.settings.record_desktop {
            let game = GameId { id: "desktop".into(), name: "Desktop".into() };
            self.start(game, None, 0);
        }
        let status = self.status();
        self.tray.set_tip(&format!("Kept: {status}"));
    }

    /// Handles a game that is in front.
    fn look_at(&mut self, pid: u32, window: u64, game: GameId) {
        let front = Running { game: game.id.clone(), pid, started: process_started(pid) };
        let looks = if self.other.0 == pid { self.other.1 + 1 } else { 1 };
        self.other = (pid, looks);
        let current = self.active.as_ref().and_then(|a| Some((a, a.running.as_ref()?)));
        let Some((a, running)) = current else {
            return self.start(game, Some(front), window);
        };
        if running.pid == pid {
            // Games may replace their window, for example after a splash screen.
            let recorded = a.window.load(Ordering::Relaxed);
            let better = || shown(window).is_some_and(|front| should_use_window(shown(recorded), front));
            if recorded != window && better() {
                tracing::info!("recording another window of {}", a.game.name);
                a.window.store(window, Ordering::Relaxed);
                a.session.use_new_window();
            }
        } else if !a.session.is_long() && should_switch(running, &front, looks) {
            self.start(game, Some(front), window);
        }
    }

    /// Says once when a recording has no picture, since clips would be missing.
    fn explain_missing_picture(&mut self) {
        let Some(a) = &mut self.active else { return };
        let name = &a.game.name;
        match a.session.status() {
            SessionStatus::Starting => {
                a.looks_without_picture += 1;
                if a.looks_without_picture >= LOOKS_WITHOUT_PICTURE && !a.told_no_picture {
                    a.told_no_picture = true;
                    self.tray.notify(&tr!(
                        "{name} is not being recorded yet, because it shows no picture. If this does not \
                         change, choose \"borderless window\" in the game's video settings.",
                        "Todavía no se graba {name}, porque no muestra imagen. Si no cambia, elige \
                         \"ventana sin bordes\" en los ajustes de vídeo del juego."
                    ));
                }
            }
            SessionStatus::Problem(p) if !a.told_problem => {
                a.told_problem = true;
                self.tray
                    .notify(&tr!("{name} is not being recorded: {p}", "No se está grabando {name}: {p}"));
            }
            _ => a.looks_without_picture = 0,
        }
    }

    fn game_in_front(&mut self) -> Option<(u32, u64, GameId)> {
        let (window, mut pid) = (unsafe { GetForegroundWindow() }, 0);
        unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
        if pid != self.other.0 {
            self.other = (0, 0);
        }
        if pid == 0 || pid == self.not_a_game {
            return None;
        }
        let game = process_path(pid).and_then(|p| {
            identify_game(&p, &self.libraries, &self.settings.extra_games)
                .or_else(|| recognize_game(&p, &self.windows_games, &libraries::beside(&p)))
        });
        if game.is_none() {
            self.not_a_game = pid;
        }
        Some((pid, window.0 as u64, game?))
    }

    fn start(&mut self, game: GameId, running: Option<Running>, window: u64) {
        let pid = running.as_ref().map(|r| r.pid);
        let settings = self.settings.for_game(&game.id);
        let waiting = self.failed.is_some_and(|(p, at)| p == pid && at.elapsed() < TRY_AGAIN);
        if settings.mode == CaptureMode::Off || waiting {
            return;
        }
        self.finish_recording();
        let name = game.name.clone();
        match self.open(game, running, window, settings) {
            Ok(a) => {
                self.failed = None;
                self.active = Some(a);
            }
            Err(e) => {
                tracing::warn!("{name} cannot be recorded: {e}");
                // Tried again every ten seconds, but said only once.
                if self.failed.is_none_or(|(p, _)| p != pid) {
                    self.tray
                        .notify(&tr!("{name} cannot be recorded: {e}", "No se puede grabar {name}: {e}"));
                }
                self.failed = Some((pid, Instant::now()));
            }
        }
    }

    /// Starts recording a game, or the desktop when nothing is `running`.
    fn open(
        &self,
        game: GameId,
        running: Option<Running>,
        window: u64,
        settings: Settings,
    ) -> Result<Active, PlatformError> {
        let pid = running.as_ref().map(|r| r.pid);
        let clock = Clock::start();
        let window = Arc::new(AtomicU64::new(window));
        let target = window.clone();
        let icons = Some(self.paths.icons.clone());
        let backends = Backends {
            start_video: Box::new(move |v, tx| {
                let target = match pid {
                    Some(_) => CaptureTarget::Window(target.load(Ordering::Relaxed)),
                    None => CaptureTarget::PrimaryMonitor,
                };
                start_video(target, v, clock, tx)
            }),
            game_is_running: Box::new(move || pid.is_some_and(process_is_running)),
            start_audio: Box::new(move |a, tx| {
                let o = AudioOptions {
                    game_pid: pid,
                    voice_apps: a.voice_apps.clone(),
                    never_record: a.never_record.clone(),
                    record_microphone: a.record_microphone,
                    microphone: a.microphone.clone(),
                    mic_mono: a.mic_mono,
                    icons: icons.clone(),
                };
                start_audio(o, clock, tx)
            }),
            new_encoder: Box::new(|| new_aac_encoder(160_000)),
            now: Box::new(move || clock.now()),
            local_time: Box::new(local_time),
        };
        tracing::info!("recording {}", game.name);
        let session = Session::start(game.clone(), settings, self.paths.buffer.clone(), backends)?;
        Ok(Active {
            session,
            clock,
            game,
            running,
            window,
            looks_without_picture: 0,
            told_no_picture: false,
            told_problem: false,
        })
    }

    /// The game's long recording. The desktop has its own.
    fn is_long(&self) -> bool {
        self.active.as_ref().is_some_and(|a| a.session.is_long())
    }

    fn toggle_long(&mut self) {
        let Some(a) = &self.active else {
            return self.tray.notify(&tr!(
                "No game is being recorded. The desktop can be recorded with its own key.",
                "No se está grabando ningún juego. El escritorio se graba con su propia tecla."
            ));
        };
        if a.session.is_long() {
            a.session.stop_long();
            self.wait_for_file();
        } else {
            a.session.start_long(self.finished.0.clone());
            self.tray.play_saved();
        }
        self.show_status();
    }

    fn toggle_desktop(&mut self) {
        if let Some(a) = self.desktop.take() {
            self.stop(a);
            self.wait_for_file();
        } else {
            let game = GameId { id: "desktop".into(), name: tr!("Desktop", "Escritorio") };
            match self.open(game, None, 0, self.settings.clone()) {
                Ok(a) => {
                    a.session.start_long(self.finished.0.clone());
                    self.desktop = Some(a);
                    self.tray.play_saved();
                }
                Err(e) => self.tray.notify(&tr!(
                    "The desktop cannot be recorded: {e}",
                    "No se puede grabar el escritorio: {e}"
                )),
            }
        }
        self.show_status();
    }

    /// Looks often for a while, so the sound comes as soon as the file is there.
    fn wait_for_file(&mut self) {
        self.ending += 1;
        self.window.start_timer(SAVING, SAVING_EVERY);
    }

    fn check_finished(&mut self) {
        while let Ok(r) = self.finished.1.try_recv() {
            self.ending = self.ending.saturating_sub(1);
            match r {
                SaveResult::Saved(path) => {
                    tracing::info!("saved {}", path.display());
                    self.tray.play_saved();
                }
                SaveResult::Failed(why) => {
                    tracing::warn!("{why}");
                    self.tray.notify(&why);
                }
            }
        }
    }

    /// The game when it is in front, and the whole screen otherwise.
    fn screenshot(&mut self) {
        let front = unsafe { GetForegroundWindow() }.0 as u64;
        let game = self.active.as_ref().filter(|a| {
            a.running.is_some() && a.window.load(Ordering::Relaxed) == front && shown(front).is_some()
        });
        let (target, name) = match game {
            Some(a) => (CaptureTarget::Window(front), a.game.name.clone()),
            None => (CaptureTarget::PrimaryMonitor, tr!("Desktop", "Escritorio")),
        };
        let dir = self.settings.clip_dir.join("Screenshots");
        let path = dir.join(naming::file_name(&name, &local_time(), "png", |n| dir.join(n).exists()));
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(match take_picture(target, &path) {
                Ok(()) => SaveResult::Saved(path),
                Err(e) => SaveResult::Failed(tr!(
                    "The screenshot could not be taken: {e}",
                    "No se pudo hacer la captura: {e}"
                )),
            });
        });
        self.saving.push(rx);
        self.window.start_timer(SAVING, SAVING_EVERY);
    }

    /// Stops recording, and keeps the footage for a while in case it is wanted.
    fn finish_recording(&mut self) {
        if let Some(a) = self.active.take() {
            tracing::info!("stopped recording {}", a.game.name);
            a.session.finish();
            if let Some(older) = self.recent.replace(a) {
                self.stop(older);
            }
        }
    }

    /// Finishing the last clips can take a moment, so it happens in the background.
    fn stop(&mut self, a: Active) {
        self.stopping.push(std::thread::spawn(move || a.session.stop()));
    }

    /// The recording that clips come from.
    fn footage(&self) -> Option<&Active> {
        let recent = self.recent.as_ref().filter(|a| !a.session.is_over());
        self.active.as_ref().or(recent).or(self.desktop.as_ref())
    }

    /// The settings, with the changes for the game that clips come from.
    fn settings_now(&self) -> Settings {
        self.footage().map_or_else(|| self.settings.clone(), |a| self.settings.for_game(&a.game.id))
    }

    /// A clip as long as asked, or as long as the first hotkey's.
    fn save_first(&mut self, seconds: Option<u32>, at: Instant) {
        let usual = self.settings_now().hotkeys.first().map_or(30, |h| h.seconds);
        let seconds = seconds.map_or(usual, |s| s.clamp(MIN_SECONDS, MAX_SECONDS));
        self.save(seconds, at, true);
    }

    fn save(&mut self, seconds: u32, at: Instant, explain: bool) {
        let Some(a) = self.footage() else {
            // Hotkeys may be pressed for other reasons when nothing is recording.
            if explain {
                self.tray.notify(&tr!(
                    "There is nothing to save: no game is being recorded.",
                    "No hay nada que guardar: no se está grabando ningún juego."
                ));
            }
            return;
        };
        let pressed_at = a.clock.now() - at.elapsed().as_micros() as i64;
        let result = a.session.save(SaveRequest { pressed_at, seconds });
        self.saving.push(result);
        self.window.start_timer(SAVING, SAVING_EVERY);
    }

    fn check_saves(&mut self) {
        self.check_finished();
        let tray = &self.tray;
        self.saving.retain(|rx| match rx.try_recv() {
            Ok(SaveResult::Saved(path)) => {
                tracing::info!("saved {}", path.display());
                tray.play_saved();
                false
            }
            Ok(SaveResult::Failed(why)) => {
                tracing::warn!("{why}");
                tray.notify(&why);
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => {
                tray.notify(&tr!(
                    "The clip could not be saved: recording ended first.",
                    "No se pudo guardar el clip: la grabación terminó antes."
                ));
                false
            }
        });
        if self.saving.is_empty() && self.ending == 0 {
            self.window.stop_timer(SAVING);
        }
    }
}
