//! The tray program: watches for games, records them, and saves clips when asked.

use crate::decide::{recovery_message, should_switch, should_use_window, NotAGame, Running, Shown};
use crate::feed::Feed;
use crate::hotkeys::Hotkeys;
use crate::overlay::{Message, Overlay};
use crate::session::{Backends, NewCleaner, SaveRequest, SaveResult, Session, SessionStatus};
use crate::tray::{Choice, Menu, Sound, Tray};
use crate::update::Updater;
use crate::window::{Event, Window};
use kept_core::games::{identify_game, recognize_game, GameId};
use kept_core::highlights::rocket_league::RocketLeague;
use kept_core::highlights::setup::{self, Setup};
use kept_core::highlights::FOOTAGE;
use kept_core::presence::{presence, Doing};
use kept_core::settings::{CaptureMode, RocketLeaguePlays, Settings, AUTO, MAX_SECONDS, MIN_SECONDS};
use kept_core::status::{Report, Status};
use kept_core::voice::CleanVoice;
use kept_core::{mp4, naming, spill, texts, tr};
use kept_platform::discord::Discord;
use kept_platform::paths::Paths;
use kept_platform::*;
use kept_voice::{Cleaner, Model};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};
use windows::core::{w, HSTRING};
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
const MESSAGE: usize = 3;
/// Looks without a picture before the user is told, about six seconds.
const LOOKS_WITHOUT_PICTURE: u32 = 3;
/// Kept's window is taken for closed after this long without news.
const DOING: Duration = Duration::from_secs(6);
const TRY_AGAIN: Duration = Duration::from_secs(10);

/// Something that is being saved, and what to say once it is.
struct Waiting {
    result: Receiver<SaveResult>,
    sound: Sound,
    message: Message,
}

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
    /// Tells when something worth a clip happens.
    feed: Option<Feed>,
    /// The user was asked about play clips during this game.
    asked: bool,
}

impl Active {
    fn pid(&self) -> Option<u32> {
        self.running.as_ref().map(|r| r.pid)
    }
}

pub struct App {
    window: Window,
    tray: Tray,
    overlay: Overlay,
    /// The game whose player knows that messages can be shown in it.
    greeted: Option<u32>,
    paths: Paths,
    settings: Settings,
    /// The file has a mistake, so it must not be overwritten.
    settings_broken: bool,
    settings_time: Option<SystemTime>,
    hotkeys: Option<Hotkeys>,
    libraries: Vec<PathBuf>,
    /// What games are called, by the names of their folders.
    real_names: HashMap<String, String>,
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
    saving: Vec<Waiting>,
    /// Clips that nobody asked for, so nobody waits for them.
    keeping: Vec<Waiting>,
    not_a_game: NotAGame,
    failed: Option<(Option<u32>, Instant)>,
    discord: Discord,
    /// What the user does in Kept's window, and when it was told.
    doing: Option<(Doing, Instant)>,
    /// When Kept started, and the game that is played and when that did, for Discord.
    since: u64,
    played: Option<(u32, u64)>,
    updater: Option<Updater>,
}

fn words(title: String, text: String) -> Message {
    Message { title, text, play: None }
}

/// Cleans a clip's microphone in a program of its own. That way its memory is given back, it
/// goes on when Kept closes, and recording is safe from it.
fn clean_later(clip: &Path) {
    let program = std::env::current_exe();
    if let Err(e) = program.and_then(|p| Command::new(p).arg("clean").arg(clip).spawn()) {
        tracing::warn!("the microphone is not cleaned: {e}");
    }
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

fn unix_now() -> u64 {
    SystemTime::UNIX_EPOCH.elapsed().map_or(0, |t| t.as_secs())
}

fn is_rocket_league(p: &Path) -> bool {
    p.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("rocketleague"))
}

fn modified(p: &Path) -> Option<SystemTime> {
    p.metadata().and_then(|m| m.modified()).ok()
}

/// Adds or removes the entry that starts Kept when the user signs in.
fn start_with_windows(on: bool, name: &str) -> Result<(), String> {
    let (key, name) = (w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"), &HSTRING::from(name));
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
        texts::choose(shell::language(AUTO));
        let window = Window::new(&paths.window_class)?;
        let tray = Tray::new(&window, "Kept")?;
        let mut app = Self {
            window,
            tray,
            overlay: Overlay::default(),
            greeted: None,
            settings: Settings::default(),
            settings_broken: false,
            settings_time: None,
            hotkeys: None,
            libraries: vec![],
            real_names: HashMap::new(),
            active: None,
            recent: None,
            desktop: None,
            outdated: false,
            finished: channel(),
            ending: 0,
            other: (0, 0),
            stopping: vec![],
            saving: vec![],
            keeping: vec![],
            not_a_game: NotAGame::default(),
            failed: None,
            discord: Discord::default(),
            doing: None,
            since: unix_now(),
            played: None,
            updater: Updater::new(paths.update.clone()),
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

    pub fn tell_updated(&self) {
        let version = env!("CARGO_PKG_VERSION");
        self.tray.notify(&tr!("Kept is up to date, with version {}.", version));
    }

    fn look_for_update(&mut self) {
        // The desktop that is recorded by itself is no reason to wait, but anything else is.
        let playing = self.active.as_ref().is_some_and(|a| a.pid().is_some()) || self.is_long();
        let recent = self.recent.as_ref().is_some_and(|a| !a.session.is_over());
        let saving = !(self.saving.is_empty() && self.keeping.is_empty() && self.stopping.is_empty());
        let busy = playing || recent || saving || self.ending > 0 || self.desktop.is_some();
        let on = self.settings.update;
        if let Some(u) = &mut self.updater {
            let free = on && !busy && !shell::full_screen() && !shell::is_open("Window Class", "Kept");
            u.look(on, free);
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
                Event::StartedAgain | Event::MessageClicked => self.open_library(),
                Event::TaskbarRestarted => self.tray.add(),
                Event::Timer(LOOK) => {
                    self.look();
                    self.show_status();
                    self.show_on_discord();
                    self.look_for_update();
                }
                Event::Timer(MESSAGE) => {
                    let next = self.overlay.tick();
                    self.time_message(next);
                }
                Event::Timer(_) => self.check_saves(),
                Event::Doing(d) => {
                    self.doing = d.map(|d| (d, Instant::now()));
                    self.show_on_discord();
                }
                Event::Close => break,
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
                        Some(Choice::Quit) => {
                            // The window would only start this again.
                            if let Ok(p) = std::env::current_exe() {
                                shell::close_windows(&p.with_file_name("kept-library.exe"), "Window Class");
                            }
                            break;
                        }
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
                SessionStatus::Problem(p) => tr!("Not recording {}: {}", a.game.name, p),
                SessionStatus::Starting => tr!("Starting to record {}", a.game.name),
                SessionStatus::WaitingForWindow => {
                    tr!("Waiting for the window of {}", a.game.name)
                }
                _ => tr!("Recording {}", a.game.name),
            },
            None if self.settings.mode == CaptureMode::Off => {
                tr!("Recording is off")
            }
            None => tr!("Waiting for a game"),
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

    /// Only what the user chose to show, and nothing at all by default.
    fn show_on_discord(&mut self) {
        // The window tells it again every two seconds, so an old one means that it is gone.
        let doing = self.doing.as_ref().filter(|(_, at)| at.elapsed() < DOING).map(|(d, _)| d);
        let game = self.active.as_ref().and_then(|a| Some((a.pid()?, &a.game.name)));
        if self.played.map(|p| p.0) != game.map(|g| g.0) {
            self.played = game.map(|g| (g.0, unix_now()));
        }
        let game = game.zip(self.played).map(|((_, name), (_, since))| (&name[..], since));
        self.discord.show(presence(self.settings.discord, game, doing, self.since));
    }

    /// Kept's window is a program of its own, so it uses no memory while closed.
    fn open_library(&self) {
        let program = std::env::current_exe().map(|p| p.with_file_name("kept-library.exe"));
        match program {
            Ok(p) if p.exists() => shell::open(&p),
            _ => self.tray.notify(&tr!("Kept's window is missing. Installing Kept again brings it back.")),
        }
    }

    fn write_settings(&mut self) {
        if let Err(e) = self.settings.save(&self.paths.settings) {
            self.tray.notify(&tr!("The settings could not be saved: {}", e));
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
                self.tray.notify(&tr!("The previous settings are still in use: {}", e));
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
            let auto = s.plays.rocket_league;
            (
                s.clip_dir,
                s.mode,
                s.after_hotkey_seconds,
                s.hotkeys,
                s.video,
                s.audio,
                s.games,
                s.record_desktop,
                auto.on.then_some(RocketLeaguePlays { asked: true, ..auto }),
            )
        };
        if recording(&self.settings) != recording(&new) {
            if self.is_long() {
                self.outdated = true;
            } else {
                self.finish_recording();
            }
        }
        let switched = self.settings.plays.rocket_league.on != new.plays.rocket_league.on;
        self.settings = new;
        texts::choose(shell::language(&self.settings.language));
        self.prepare_rocket_league(switched);
        self.libraries = libraries::find();
        self.not_a_game = NotAGame::default();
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
        if let Err(e) = start_with_windows(self.settings.start_with_system, &self.paths.window_class) {
            self.tray.notify(&tr!("\"Start with Windows\" could not be changed: {}", e));
        }
    }

    fn ask_about_rocket_league(&self) {
        self.tray.notify(&tr!(
            "Do you want clips of your plays in Rocket League? Click here to choose what to save."
        ));
    }

    /// Asks Rocket League to tell what happens in it, or puts its file back as it was. A game
    /// update can undo the change, so this is checked again now and then.
    fn prepare_rocket_league(&self, explain: bool) {
        let (ini, before) = (&self.paths.rocket_league, self.paths.changed.join("rocket-league.txt"));
        let result = if self.settings.plays.rocket_league.on {
            setup::enable(ini, &before).map(Some)
        } else {
            setup::disable(ini, &before).map(|()| None)
        };
        match result {
            Ok(Some(Setup::Changed)) => {
                tracing::info!("Rocket League will tell what happens in it");
                self.tray.notify(&tr!("Play clips are ready for Rocket League. If the game is open, close it and open it again."));
            }
            Ok(Some(Setup::NoFile)) if explain => self
                .tray
                .notify(&tr!("Open Rocket League once and close it, so Kept can prepare play clips.")),
            Ok(_) => {}
            Err(e) => {
                tracing::warn!("Rocket League's file: {e}");
                self.tray.notify(&tr!("Rocket League's settings file could not be changed: {}", e));
            }
        }
    }

    /// Saves the moments that games told about.
    fn keep_moments(&mut self) {
        for a in [&mut self.active, &mut self.recent].into_iter().flatten() {
            for m in a.feed.as_ref().map(Feed::take).unwrap_or_default() {
                self.keeping.push(Waiting {
                    sound: Sound::Play(m.highlight.play.kind()),
                    message: Message {
                        title: format!("{} · {}", m.highlight.label(), a.game.name),
                        text: tr!("Clip saved"),
                        play: Some(m.highlight.play),
                    },
                    result: a.session.keep(m),
                });
            }
        }
        let waiting = std::mem::take(&mut self.keeping);
        self.keeping = self.check(waiting);
    }

    fn toggle_start(&mut self) {
        if self.settings_broken {
            self.tray.notify(&tr!("Fix the mistake in the settings file first."));
            return;
        }
        let on = !self.settings.start_with_system;
        match start_with_windows(on, &self.paths.window_class) {
            Ok(()) => {
                self.settings.start_with_system = on;
                self.write_settings();
            }
            Err(e) => self.tray.notify(&tr!("\"Start with Windows\" could not be changed: {}", e)),
        }
    }

    /// Runs every two seconds.
    fn look(&mut self) {
        if modified(&self.paths.settings) != self.settings_time {
            self.load_settings();
        }
        self.stopping.retain(|t| !t.is_finished());
        self.keep_moments();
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
            self.greet(pid);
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
                    self.tray.notify(&tr!("{} is not being recorded yet, because it shows no picture. If this does not change, choose \"borderless window\" in the game's video settings.", name));
                }
            }
            SessionStatus::Problem(p) if !a.told_problem => {
                a.told_problem = true;
                self.tray.notify(&tr!("{} is not being recorded: {}", name, p));
            }
            _ => a.looks_without_picture = 0,
        }
    }

    /// Folders often have a shorter name than the game. Asked once for each game.
    fn named(&mut self, game: GameId, exe: &Path) -> GameId {
        let real = self.real_names.entry(game.name.clone()).or_insert_with_key(|known_as| {
            let all = libraries::installed();
            let real = libraries::real_name(&all, known_as);
            // Nothing but the program's own name is known of this one.
            let plain = exe.file_stem().is_some_and(|s| s.eq_ignore_ascii_case(known_as));
            let real = real.or_else(|| libraries::name_at(&all, exe).filter(|_| plain));
            real.unwrap_or_else(|| known_as.clone())
        });
        GameId { id: real.to_lowercase(), name: real.clone() }
    }

    fn game_in_front(&mut self) -> Option<(u32, u64, GameId)> {
        let (window, mut pid) = (unsafe { GetForegroundWindow() }, 0);
        unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
        if pid != self.other.0 {
            self.other = (0, 0);
        }
        let now = Instant::now();
        if pid == 0 || !self.not_a_game.ask(pid, now) {
            return None;
        }
        let game = process_path(pid).and_then(|p| {
            let found = identify_game(&p, &self.libraries, &self.settings.extra_games).or_else(|| {
                recognize_game(&p, &libraries::windows_games(), &libraries::beside(&p), is_exclusive())
            });
            found.map(|g| self.named(g, &p))
        });
        if game.is_none() {
            self.not_a_game.set(pid, now);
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
                    self.tray.notify(&tr!("{} cannot be recorded: {}", name, e));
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
        let wanted = &settings.plays.rocket_league;
        let rocket_league = pid.and_then(process_path).is_some_and(|p| is_rocket_league(&p));
        // Kept's window asks the next time it is open, so the game is never interrupted.
        let asked = rocket_league && !wanted.on && !wanted.asked && !self.paths.question.exists();
        if asked {
            let _ = std::fs::write(&self.paths.question, "");
            self.ask_about_rocket_league();
        }
        let feed = if wanted.on && rocket_league {
            self.prepare_rocket_league(false);
            let port = setup::port(&self.paths.rocket_league);
            Feed::start(port, RocketLeague::new(wanted.clone()), move || clock.now()).ok()
        } else {
            None
        };
        let clean = settings.audio.record_microphone && settings.audio.isolate_voice;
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
            new_cleaner: clean.then(|| {
                let new = || Ok(Box::new(Cleaner::new(Model::Live)?) as Box<dyn CleanVoice>);
                Arc::new(new) as NewCleaner
            }),
            now: Box::new(move || clock.now()),
            local_time: Box::new(local_time),
            footage: if feed.is_some() { FOOTAGE } else { 0 },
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
            feed,
            asked,
        })
    }

    /// The game's long recording. The desktop has its own.
    fn is_long(&self) -> bool {
        self.active.as_ref().is_some_and(|a| a.session.is_long())
    }

    fn toggle_long(&mut self) {
        let Some(a) = &self.active else {
            return self
                .tray
                .notify(&tr!("No game is being recorded. The desktop can be recorded with its own key."));
        };
        if a.session.is_long() {
            a.session.stop_long();
            self.wait_for_file();
        } else {
            a.session.start_long(self.finished.0.clone());
            let name = a.game.name.clone();
            self.say(Sound::Start, &words(tr!("Long recording started"), name));
        }
        self.show_status();
    }

    fn toggle_desktop(&mut self) {
        if let Some(a) = self.desktop.take() {
            self.stop(a);
            self.wait_for_file();
        } else {
            let game = GameId { id: "desktop".into(), name: tr!("Desktop") };
            match self.open(game, None, 0, self.settings.clone()) {
                Ok(a) => {
                    a.session.start_long(self.finished.0.clone());
                    self.desktop = Some(a);
                    self.say(Sound::Start, &words(tr!("Recording the desktop"), String::new()));
                }
                Err(e) => self.tray.notify(&tr!("The desktop cannot be recorded: {}", e)),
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
                    self.say(Sound::Stop, &words(tr!("Recording saved"), String::new()));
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
            None => (CaptureTarget::PrimaryMonitor, tr!("Desktop")),
        };
        let dir = self.settings.clip_dir.join("Screenshots");
        let path = dir.join(naming::file_name(&name, &local_time(), "png", |n| dir.join(n).exists()));
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(match take_picture(target, &path) {
                Ok(()) => SaveResult::Saved(path),
                Err(e) => SaveResult::Failed(tr!("The screenshot could not be taken: {}", e)),
            });
        });
        self.saving.push(Waiting {
            result: rx,
            sound: Sound::Picture,
            message: words(tr!("Screenshot saved"), name),
        });
        self.window.start_timer(SAVING, SAVING_EVERY);
    }

    /// Stops recording, and keeps the footage for a while in case it is wanted.
    fn finish_recording(&mut self) {
        if let Some(a) = self.active.take() {
            tracing::info!("stopped recording {}", a.game.name);
            a.session.finish();
            let auto = &self.settings.plays.rocket_league;
            if a.asked && !auto.on && !auto.asked {
                // Windows hides messages while a game fills the screen.
                self.ask_about_rocket_league();
            }
            if let Some(f) = &a.feed {
                f.finish();
                // An update of the game may have put its file back.
                self.prepare_rocket_league(false);
            }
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
                self.tray.notify(&tr!("There is nothing to save: no game is being recorded."));
            }
            return;
        };
        let pressed_at = a.clock.now() - at.elapsed().as_micros() as i64;
        let waiting = Waiting {
            result: a.session.save(SaveRequest { pressed_at, seconds }),
            sound: Sound::Clip,
            message: words(tr!("Clip saved"), a.game.name.clone()),
        };
        self.saving.push(waiting);
        self.window.start_timer(SAVING, SAVING_EVERY);
    }

    /// Tells about what has been saved, and returns the rest.
    fn check(&mut self, waiting: Vec<Waiting>) -> Vec<Waiting> {
        let mut left = vec![];
        for w in waiting {
            match w.result.try_recv() {
                Ok(SaveResult::Saved(path)) => {
                    tracing::info!("saved {}", path.display());
                    self.say(w.sound, &w.message);
                    let a = &self.settings.audio;
                    if w.sound != Sound::Picture && a.record_microphone && a.isolate_voice {
                        clean_later(&path);
                    }
                }
                Ok(SaveResult::Failed(why)) => {
                    tracing::warn!("{why}");
                    self.tray.notify(&why);
                }
                Err(TryRecvError::Empty) => left.push(w),
                Err(TryRecvError::Disconnected) => {
                    self.tray.notify(&tr!("The clip could not be saved: recording ended first."))
                }
            }
        }
        left
    }

    /// A message over the game, with its sound. The sound comes even where nothing can be shown.
    fn say(&mut self, sound: Sound, message: &Message) {
        self.show_message(message);
        if self.settings.sounds {
            self.tray.play(sound);
        }
    }

    fn show_message(&mut self, message: &Message) -> bool {
        if !self.settings.messages {
            return false;
        }
        let whole_screen =
            self.desktop.is_some() || self.active.as_ref().is_some_and(|a| a.running.is_none());
        let next = self.overlay.show(unsafe { GetForegroundWindow() }, message, whole_screen);
        self.time_message(next);
        next.is_some()
    }

    fn time_message(&self, next: Option<u32>) {
        match next {
            Some(ms) => self.window.start_timer(MESSAGE, ms),
            None => self.window.stop_timer(MESSAGE),
        }
    }

    /// Says once for each game that messages can be shown in it.
    fn greet(&mut self, pid: u32) {
        let Some(a) = self.active.as_ref().filter(|a| a.pid() == Some(pid)) else { return };
        if self.greeted == Some(pid) || a.session.status() != SessionStatus::Recording {
            return;
        }
        let name = a.game.name.clone();
        let title = tr!("Kept overlay available in this game");
        if self.show_message(&words(title, name)) {
            self.greeted = Some(pid);
            if self.settings.sounds {
                self.tray.play(Sound::Ready);
            }
        }
    }

    fn check_saves(&mut self) {
        self.check_finished();
        let waiting = std::mem::take(&mut self.saving);
        self.saving = self.check(waiting);
        if self.saving.is_empty() && self.ending == 0 {
            self.window.stop_timer(SAVING);
        }
    }
}
