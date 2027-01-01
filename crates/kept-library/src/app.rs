//! The list of clips and everything around it. All of this runs on the window's thread.

use crate::editor::Edit;
use crate::thumbs::{Pixels, Thumbs};
use crate::*;
use kept_core::settings::{Quality, Settings};
use kept_core::status::{Report, Status};
use kept_core::texts;
use kept_library::catalog::{self, Clip, Library as Saved};
use kept_library::names;
use kept_platform::paths::Paths;
use kept_platform::{shell, PlatformError};
use slint::{ComponentHandle, Image, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

/// Pictures kept in memory. Others are made again when they are on screen.
const PICTURES: usize = 80;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

pub struct App {
    pub window: slint::Weak<Main>,
    pub paths: Paths,
    pub dir: PathBuf,
    pub saved: Saved,
    pub clips: Vec<Clip>,
    folder_time: Option<SystemTime>,
    settings_time: Option<SystemTime>,
    cards: Rc<VecModel<Card>>,
    show: Show,
    game: String,
    search: String,
    thumbs: Thumbs,
    pictures: HashMap<String, Image>,
    order: VecDeque<String>,
    lengths: HashMap<String, SharedString>,
    pub edit: Option<Edit>,
    pub exported: PathBuf,
    /// The keys in use, to avoid using one twice.
    pub hotkeys: Vec<String>,
    /// The clip opened last, for going forward again.
    pub last: String,
    /// The window closes once the open clip is dealt with.
    pub quitting: bool,
    _look: Timer,
}

/// Runs something with the app, unless the window has closed.
pub fn with(f: impl FnOnce(&mut App)) {
    APP.with_borrow_mut(|a| {
        if let Some(a) = a {
            f(a);
        }
    });
}

/// The same from another thread.
pub fn later(f: impl FnOnce(&mut App) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || with(f));
}

/// Windows may handle other messages during this, so it must not run on the window's thread.
pub fn open(path: PathBuf) {
    std::thread::spawn(move || shell::open(&path));
}

fn modified(p: &Path) -> Option<SystemTime> {
    p.metadata().and_then(|m| m.modified()).ok()
}

pub fn to_quality(p: Preset) -> Quality {
    match p {
        Preset::Featherweight => Quality::Featherweight,
        Preset::SweetSpot => Quality::SweetSpot,
        Preset::Showpiece => Quality::Showpiece,
        Preset::NoLimits => Quality::NoLimits,
        Preset::Custom => Quality::Custom,
    }
}

pub fn start(window: &Main, paths: Paths) {
    let (saved, broken) = Saved::load(&paths.library);
    let look = Timer::default();
    look.start(TimerMode::Repeated, Duration::from_secs(2), || with(App::look));
    let cards = Rc::new(VecModel::default());
    let list = window.global::<Library>();
    list.set_cards(ModelRc::from(cards.clone()));
    let mut app = App {
        window: window.as_weak(),
        dir: paths.clips.clone(),
        paths,
        saved,
        clips: vec![],
        folder_time: None,
        settings_time: None,
        cards,
        show: Show::All,
        game: String::new(),
        search: String::new(),
        thumbs: Thumbs::start(|path, picture, length| later(move |a| a.made(&path, picture, length))),
        pictures: HashMap::new(),
        order: VecDeque::new(),
        lengths: HashMap::new(),
        edit: None,
        exported: PathBuf::new(),
        hotkeys: vec![],
        last: String::new(),
        quitting: false,
        _look: look,
    };
    app.read_settings();
    app.look();
    if broken {
        app.tell(Notice::LibraryBroken, "");
    }
    APP.set(Some(app));

    list.on_choose(|show| {
        with(|a| {
            a.show = show;
            a.list();
        })
    });
    list.on_choose_game(|game| {
        with(|a| {
            a.game = game.into();
            a.list();
        })
    });
    list.on_searched(|t| {
        with(|a| {
            a.search = t.to_lowercase();
            a.list();
        })
    });
    list.on_wanted(|file| with(|a| a.want(&file)));
    list.on_open(|file| with(|a| a.open(&file)));
    list.on_favorite(|file| with(|a| a.flip_favorite(&file)));
    let top = window.global::<Top>();
    top.on_back(|| {
        with(|a| {
            if !a.leave_settings() {
                a.back();
            }
        })
    });
    top.on_go_on(|| {
        with(|a| {
            let last = a.last.clone();
            a.open(&last);
        })
    });
    window.on_quit(|| {
        with(App::quit);
    });
    window.window().on_close_requested(|| {
        with(App::quit);
        slint::CloseRequestResponse::KeepWindowShown
    });
    top.on_start_recorder(|| {
        if let Ok(exe) = std::env::current_exe() {
            open(exe.with_file_name("kept.exe"));
        }
    });
    list.on_open_folder(|| {
        with(|a| {
            let _ = std::fs::create_dir_all(&a.dir);
            open(a.dir.clone());
        })
    });
    window.on_hide_notice(|| with(|a| a.tell(Notice::None, "")));
    window.on_show_result(|| with(|a| crate::editor::show_in_folder(a.exported.clone())));
    crate::editor::connect(window);
    crate::config::connect(window);
}

pub fn end() {
    APP.set(None);
}

impl App {
    /// The window outlives every call, except while it closes.
    pub fn ui(&self, f: impl FnOnce(Main)) {
        if let Some(w) = self.window.upgrade() {
            f(w);
        }
    }

    pub fn tell(&self, notice: Notice, detail: &str) {
        self.ui(|w| {
            w.set_detail(detail.into());
            w.set_notice(notice);
        });
        if matches!(notice, Notice::Saved | Notice::Deleted) {
            Timer::single_shot(Duration::from_secs(3), move || {
                with(|a| {
                    a.ui(|w| {
                        if w.get_notice() == notice {
                            w.set_notice(Notice::None);
                        }
                    })
                })
            });
        }
    }

    pub fn report(&self, result: Result<(), PlatformError>) {
        if let Err(e) = result {
            self.tell(Notice::Failed, &e.to_string());
        }
    }

    pub fn save_library(&self) {
        let result = self.saved.save(&self.paths.library);
        self.report(result.map_err(|e| PlatformError::Os(e.to_string())));
    }

    /// Runs every two seconds, so clips saved from a game appear by themselves.
    fn look(&mut self) {
        let idle = Report { status: Status::Waiting, long: false, desktop: false };
        let report =
            shell::window_title(&self.paths.window_class).map(|t| Report::from_title(&t).unwrap_or(idle));
        let (state, game) = match report.as_ref().map(|r| r.status.clone()) {
            None => (Recorder::Stopped, String::new()),
            Some(Status::Off) => (Recorder::Off, String::new()),
            Some(Status::Waiting) => (Recorder::Waiting, String::new()),
            Some(Status::Starting(g)) => (Recorder::Starting, g),
            Some(Status::Recording(g)) => (Recorder::Recording, g),
            Some(Status::Problem(g)) => (Recorder::Problem, g),
        };
        self.ui(|w| {
            let top = w.global::<Top>();
            top.set_recorder(state);
            top.set_game(game.into());
            top.set_long(report.as_ref().is_some_and(|r| r.long));
            top.set_desktop(report.as_ref().is_some_and(|r| r.desktop));
        });
        if modified(&self.paths.settings) != self.settings_time {
            self.read_settings();
        }
        if modified(&self.dir) != self.folder_time {
            self.refresh();
        }
    }

    pub fn read_settings(&mut self) {
        self.settings_time = modified(&self.paths.settings);
        let loaded = Settings::load(&self.paths.settings);
        self.ui(|w| w.global::<Config>().set_broken(loaded.is_err()));
        let Ok((s, _)) = loaded else { return };
        let dir =
            if s.clip_dir.as_os_str().is_empty() { self.paths.clips.clone() } else { s.clip_dir.clone() };
        if dir != self.dir {
            self.dir = dir;
            self.folder_time = None;
        }
        let spanish = shell::spanish(s.language);
        texts::set_spanish(spanish);
        let _ = slint::select_bundled_translation(if spanish { "es" } else { "en" });
        self.ui(|w| {
            let list = w.global::<Library>();
            if let Some(h) = s.hotkeys.first() {
                list.set_hotkey(h.keys.as_str().into());
                list.set_seconds(h.seconds as i32);
                let keys: Vec<SharedString> = h.keys.split('+').map(|k| k.trim().into()).collect();
                let top = w.global::<Top>();
                top.set_keys(ModelRc::new(VecModel::from(keys)));
                top.set_seconds(h.seconds as i32);
            }
        });
        self.show_settings(&s);
    }

    /// Reads the file again first, since the tray or the user may have changed it.
    pub fn change_settings(&mut self, change: impl FnOnce(&mut Settings)) {
        let Ok((mut s, _)) = Settings::load(&self.paths.settings) else {
            return self.tell(Notice::SettingsBroken, "");
        };
        if s.clip_dir.as_os_str().is_empty() {
            s.clip_dir = self.paths.clips.clone();
        }
        change(&mut s);
        let result = s.save(&self.paths.settings);
        self.report(result.map_err(|e| PlatformError::Os(e.to_string())));
        self.read_settings();
    }

    pub fn refresh(&mut self) {
        self.folder_time = modified(&self.dir);
        let new = catalog::clips(&self.dir);
        // A clip that changed needs its new length and picture.
        for c in &self.clips {
            if !new.contains(c) {
                self.pictures.remove(&c.file);
                self.lengths.remove(&c.file);
            }
        }
        self.clips = new;
        self.list();
    }

    pub fn clip(&self, file: &str) -> Option<&Clip> {
        self.clips.iter().find(|c| c.file == file)
    }

    pub fn title(&self, c: &Clip) -> String {
        self.saved.notes(&c.file).title.unwrap_or_else(|| c.game.clone())
    }

    pub fn list(&mut self) {
        let mut games: Vec<Game> = vec![];
        // The chosen game's last clip may be gone.
        if !self.clips.iter().any(|c| c.game == self.game) {
            self.game.clear();
        }
        let mut cards = vec![];
        for c in &self.clips {
            let notes = self.saved.notes(&c.file);
            match games.iter_mut().find(|g| g.name == c.game) {
                Some(g) => g.count += 1,
                None => games.push(Game { name: c.game.as_str().into(), count: 1 }),
            }
            let title = self.title(c);
            let shown =
                (self.show == Show::All || notes.favorite) && (self.game.is_empty() || c.game == self.game);
            let text = format!("{title} {} {}", c.game, c.time).to_lowercase();
            if shown && self.search.split_whitespace().all(|w| text.contains(w)) {
                let picture = self.pictures.get(&c.file);
                cards.push(Card {
                    file: c.file.as_str().into(),
                    title: title.into(),
                    game: c.game.as_str().into(),
                    // Seconds say little here.
                    time: c.time.get(..16).unwrap_or(&c.time).into(),
                    size: names::size(c.size).into(),
                    length: self.lengths.get(&c.file).cloned().unwrap_or_default(),
                    favorite: notes.favorite,
                    loaded: picture.is_some(),
                    thumb: picture.cloned().unwrap_or_default(),
                });
            }
        }
        games.sort_by_key(|g| g.name.to_lowercase());
        for c in cards.iter().filter(|c| !c.loaded).take(40).collect::<Vec<_>>().into_iter().rev() {
            self.want(&c.file);
        }
        // Changing only what differs keeps the scroll position and avoids drawing everything.
        for (n, c) in cards.iter().enumerate() {
            match self.cards.row_data(n) {
                Some(old) if old == *c => {}
                Some(_) => self.cards.set_row_data(n, c.clone()),
                None => self.cards.push(c.clone()),
            }
        }
        while self.cards.row_count() > cards.len() {
            self.cards.remove(cards.len());
        }
        self.ui(|w| {
            let list = w.global::<Library>();
            list.set_total(self.clips.len() as i32);
            list.set_games(ModelRc::new(VecModel::from(games)));
            list.set_show(self.show);
            list.set_game(self.game.as_str().into());
        });
    }

    fn want(&self, file: &str) {
        if !self.pictures.contains_key(file) {
            if let Some(c) = self.clip(file) {
                self.thumbs.want(c.path.clone());
            }
        }
    }

    fn row(&self, file: &str, change: impl FnOnce(&mut Card)) {
        if let Some((n, mut c)) = self.cards.iter().enumerate().find(|(_, c)| c.file == file) {
            change(&mut c);
            self.cards.set_row_data(n, c);
        }
    }

    fn made(&mut self, path: &Path, picture: Option<Pixels>, length: String) {
        let Some(file) = path.file_name().and_then(|f| f.to_str()).map(String::from) else { return };
        self.lengths.insert(file.clone(), length.as_str().into());
        let picture = picture.map(Image::from_rgb8);
        if let Some(p) = &picture {
            self.pictures.insert(file.clone(), p.clone());
            self.order.retain(|f| *f != file);
            self.order.push_back(file.clone());
        }
        if self.order.len() > PICTURES {
            if let Some(old) = self.order.pop_front() {
                self.pictures.remove(&old);
                self.row(&old, |c| (c.loaded, c.thumb) = (false, Image::default()));
            }
        }
        self.row(&file, |c| {
            c.length = length.into();
            if let Some(p) = picture {
                (c.loaded, c.thumb) = (true, p);
            }
        });
    }

    pub fn flip_favorite(&mut self, file: &str) {
        self.saved.change(file, |n| n.favorite = !n.favorite);
        self.save_library();
        self.list();
    }
}
