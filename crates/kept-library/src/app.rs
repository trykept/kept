//! The list of clips and everything around it. All of this runs on the window's thread.

use crate::editor::Edit;
use crate::links::Links;
use crate::thumbs::{Pixels, Thumbs};
use crate::*;
use kept_core::presence::Doing;
use kept_core::settings::{DiscordStatus, Quality, Settings};
use kept_core::status::{Report, Status};
use kept_core::update::Update;
use kept_core::{texts, tr, Micros};
use kept_library::catalog::{self, Clip, Library as Saved, Order as Sorting, Used};
use kept_library::names;
use kept_platform::apps::InstalledApp;
use kept_platform::libraries::{self, Installed};
use kept_platform::paths::Paths;
use kept_platform::{icons, shell, PlatformError};
use slint::{
    ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, TimerMode,
    VecModel,
};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

/// A recorder that did not open in this many looks will not do so by itself.
const MANY_LOOKS: u32 = 8;
/// How many looks go by before the folders are added up again.
const COUNT_EVERY: u32 = 15;
/// Longer than the longest clip by this much is a long recording.
const MORE: Micros = 10_000_000;
/// Pictures kept in memory, unless more are on the screen. Others are made again when they are on screen.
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
    groups: Rc<VecModel<Group>>,
    /// The clips of each group.
    cards: Vec<Rc<VecModel<Card>>>,
    show: Show,
    order: Order,
    icons: HashMap<String, Image>,
    /// The apps on this PC, looked for when the settings are first seen.
    pub apps: Option<Vec<InstalledApp>>,
    pub finding: bool,
    /// How many looks in a row found no recorder.
    missing: u32,
    pub links: Links,
    pub app_icons: HashMap<String, Image>,
    /// The games on this PC, which give clips their real names and pictures.
    installed: Vec<Installed>,
    used: Used,
    longest: Micros,
    looks: u32,
    pub share: crate::share::Share,
    game: String,
    search: String,
    thumbs: Thumbs,
    pictures: HashMap<String, Image>,
    /// Their files, oldest first.
    made: VecDeque<String>,
    pub edit: Option<Edit>,
    pub exported: PathBuf,
    /// The keys in use, to avoid using one twice.
    pub hotkeys: Vec<String>,
    /// What the user's Discord profile may show.
    pub discord: DiscordStatus,
    /// The user has said whether Rocket League clips are saved by themselves.
    asked: bool,
    /// The window closes once the open clip is dealt with.
    pub quitting: bool,
    /// A newer Kept, and its installer, which starts when the window has closed.
    pub found: Option<Update>,
    pub install: Option<PathBuf>,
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
    let groups = Rc::new(VecModel::default());
    let list = window.global::<Library>();
    list.set_groups(ModelRc::from(groups.clone()));
    crate::share::clean(paths.shared.clone());
    let mut app = App {
        window: window.as_weak(),
        dir: paths.clips.clone(),
        saved,
        clips: vec![],
        folder_time: None,
        settings_time: None,
        groups,
        cards: vec![],
        show: Show::All,
        order: Order::Newest,
        icons: HashMap::new(),
        apps: None,
        finding: true,
        missing: 0,
        links: Links::open(&paths.links),
        app_icons: HashMap::new(),
        installed: libraries::installed(),
        used: Used::default(),
        longest: Micros::MAX,
        looks: 0,
        share: Default::default(),
        game: String::new(),
        search: String::new(),
        thumbs: Thumbs::start(|path, picture| later(move |a| a.pictured(&path, picture))),
        pictures: HashMap::new(),
        made: VecDeque::new(),
        edit: None,
        exported: PathBuf::new(),
        hotkeys: vec![],
        discord: DiscordStatus::Off,
        asked: false,
        quitting: false,
        found: None,
        install: None,
        paths,
        _look: look,
    };
    window.global::<Motion>().set_still(!shell::animates());
    app.read_settings();
    crate::config::advise(app.dir.clone());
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
    list.on_choose_order(|order| {
        with(|a| {
            a.order = order;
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
    list.on_rename(|file, title| {
        with(|a| {
            if a.set_title(&file, &title) {
                a.save_library();
            }
        })
    });
    list.on_renamed(|| with(|a| a.list()));
    list.on_favorite(|file| with(|a| a.flip_favorite(&file)));
    let top = window.global::<Top>();
    let frame = window.global::<Frame>();
    frame.on_minimize(|| with(|a| a.ui(|w| w.window().set_minimized(true))));
    frame.on_maximize(|| with(|a| a.ui(|w| w.window().set_maximized(!w.window().is_maximized()))));
    frame.on_close(|| with(App::quit));
    window.window().on_close_requested(|| {
        with(App::quit);
        slint::CloseRequestResponse::KeepWindowShown
    });
    top.on_start_recorder(|| {
        with(|a| {
            a.missing = 0;
            a.look();
        })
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
    crate::share::connect(window);
    crate::config::connect(window);
}

pub fn end() {
    if let Some(file) = APP.take().and_then(|a| a.install) {
        // Without it, this Kept goes on as it is, and the recorder tries again another day.
        let _ = kept_platform::update::install(&file);
    }
}

/// "Ctrl+F8" as two keys. Nothing for a key that is turned off.
pub fn keys(text: &str) -> ModelRc<SharedString> {
    let all = text.split('+').map(|k| k.trim().into()).filter(|k: &SharedString| !k.is_empty());
    ModelRc::new(VecModel::from_iter(all))
}

/// Changes only what differs, which keeps the scroll position and avoids drawing everything.
fn update<T: Clone + PartialEq + 'static>(model: &VecModel<T>, new: Vec<T>) {
    while model.row_count() > new.len() {
        model.remove(new.len());
    }
    for (n, c) in new.into_iter().enumerate() {
        match model.row_data(n) {
            Some(old) if old == c => {}
            Some(_) => model.set_row_data(n, c),
            None => model.push(c),
        }
    }
}

/// Why Kept saved a clip by itself. Empty for other clips.
fn tag(c: &Clip) -> String {
    c.highlight.map(|h| h.label()).unwrap_or_default()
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
        let short = [Notice::Saved, Notice::Deleted, Notice::Copied, Notice::NewClip, Notice::Picture];
        if short.contains(&notice) {
            Timer::single_shot(Duration::from_secs(4), move || {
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
    /// For the user's Discord profile, if it shows that.
    fn tell_doing(&self) {
        if self.discord != DiscordStatus::Always {
            return;
        }
        let mut doing = None;
        self.ui(|w| {
            if !w.window().is_minimized() {
                doing = Some(if w.get_settings() { Doing::Settings } else { Doing::Library });
            }
        });
        if let (Some(d @ Doing::Library), Some(e)) = (&mut doing, &self.edit) {
            let file = e.file();
            let game = self.clips.iter().find(|c| c.file == file).map(|c| c.game.clone());
            *d = Doing::Clip { game: game.filter(|g| !g.is_empty()) };
        }
        if let Ok(text) = serde_json::to_string(&doing) {
            shell::tell(&self.paths.window_class, &text);
        }
    }

    /// Recording is what Kept is for, so its recorder never stays closed while the window is open.
    fn start_recorder(&mut self) -> Recorder {
        let program = std::env::current_exe().map(|p| p.with_file_name("kept.exe"));
        let Some(program) = program.ok().filter(|p| p.exists()) else { return Recorder::Stopped };
        self.missing += 1;
        if self.missing > MANY_LOOKS {
            return Recorder::Stopped;
        }
        // It takes a moment to open.
        if self.missing % 4 == 1 {
            open(program);
        }
        Recorder::Opening
    }

    fn look(&mut self) {
        let idle = Report { status: Status::Waiting, long: false, desktop: false };
        let report =
            shell::window_title(&self.paths.window_class).map(|t| Report::from_title(&t).unwrap_or(idle));
        let (state, game) = match report.as_ref().map(|r| r.status.clone()) {
            None => (self.start_recorder(), String::new()),
            Some(Status::Off | Status::Waiting) => (Recorder::Waiting, String::new()),
            Some(Status::Starting(g)) => (Recorder::Starting, g),
            Some(Status::Recording(g)) => (Recorder::Recording, g),
            Some(Status::Problem(g)) => (Recorder::Problem, g),
        };
        if report.is_some() {
            self.missing = 0;
        }
        self.ui(|w| {
            w.global::<Motion>().set_awake(shell::in_front());
            let top = w.global::<Top>();
            top.set_recorder(state);
            top.set_game(game.into());
            top.set_long(report.as_ref().is_some_and(|r| r.long));
            top.set_desktop(report.as_ref().is_some_and(|r| r.desktop));
        });
        if modified(&self.paths.settings) != self.settings_time {
            self.read_settings();
        }
        self.tell_doing();
        if !self.asked && self.paths.question.exists() {
            self.ui(|w| {
                if w.get_box() == Ask::None && !w.get_editing() {
                    w.set_box(Ask::RocketLeague);
                }
            });
        }
        self.looks += 1;
        if modified(&self.dir) != self.folder_time {
            self.refresh();
        } else if self.looks.is_multiple_of(COUNT_EVERY) {
            self.count();
        }
        self.show_space();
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
        texts::choose(shell::language(&s.language));
        // English is what the window is written in.
        let _ = slint::select_bundled_translation(texts::chosen().code);
        self.ui(|w| {
            let list = w.global::<Library>();
            if let Some(h) = s.hotkeys.first() {
                list.set_hotkey(keys(&h.keys));
                list.set_seconds(h.seconds as i32);
                let top = w.global::<Top>();
                top.set_keys(keys(&h.keys));
                top.set_seconds(h.seconds as i32);
            }
        });
        let games = s.games.values().filter_map(|g| g.seconds);
        let longest = s.hotkeys.iter().map(|h| h.seconds).chain(games).max().unwrap_or(0);
        self.longest = Micros::from(longest + s.after_hotkey_seconds) * 1_000_000 + MORE;
        self.discord = s.discord;
        self.asked = s.plays.rocket_league.on || s.plays.rocket_league.asked;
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
        let mut new = catalog::clips(&self.dir, &self.clips);
        for c in &mut new {
            if let Some(real) = libraries::real_name(&self.installed, &c.game) {
                c.game = real;
            }
        }
        // A clip that changed needs its new picture.
        for c in &self.clips {
            if !new.contains(c) {
                self.pictures.remove(&c.file);
            }
        }
        self.clips = new;
        self.count();
        self.list();
        self.show_space();
    }

    fn count(&mut self) {
        self.used = catalog::used(&self.dir, &self.clips, self.longest);
    }

    /// How much of the disk Kept uses, and how much is left.
    fn show_space(&self) {
        let Some((free, whole)) = shell::disk_space(&self.dir) else { return };
        let (u, all) = (&self.used, self.used.all());
        let of = |part: u64, whole: u64| part as f32 / whole.max(1) as f32;
        let space = |kind, s: catalog::Space| Space {
            kind,
            count: s.count as i32,
            size: names::size(s.size).into(),
            part: of(s.size, all),
        };
        let kinds = [
            (Kind::Clips, u.clips),
            (Kind::Long, u.long),
            (Kind::Pictures, u.pictures),
            (Kind::Exports, u.exports),
        ];
        let spaces: Vec<_> = kinds
            .into_iter()
            .filter(|k| k.1.count > 0 || k.0 == Kind::Clips)
            .map(|(k, s)| space(k, s))
            .collect();
        let drive: String = self.dir.to_string_lossy().chars().take_while(|c| *c != '\\').collect();
        self.ui(|w| {
            let list = w.global::<Library>();
            list.set_used(if all == 0 { tr!("{} MB", 0).into() } else { names::size(all).into() });
            list.set_free(names::size(free).into());
            list.set_whole(names::size(whole).into());
            list.set_drive(drive.into());
            list.set_used_part(of(all, whole));
            list.set_other_part(of(whole.saturating_sub(free).saturating_sub(all), whole));
            if !list.get_spaces().iter().eq(spaces.iter().cloned()) {
                list.set_spaces(ModelRc::new(VecModel::from(spaces)));
            }
        });
    }

    /// An app's icon, or an empty picture.
    pub fn icon(&mut self, program: Option<&str>, game: &str) -> Image {
        let Some(program) = program else { return Image::default() };
        let (dir, installed) = (&self.paths.icons, &self.installed);
        let made = self.icons.entry(program.to_lowercase()).or_insert_with(|| {
            let Some(pixels) = icons::find(dir, program, installed, game) else { return Image::default() };
            let b = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&pixels, icons::SIZE, icons::SIZE);
            Image::from_rgba8(b)
        });
        made.clone()
    }

    /// The picture of a game that has a clip.
    pub fn game_icon(&mut self, game: &str) -> Image {
        let same = |c: &&Clip| c.game.eq_ignore_ascii_case(game) && c.program.is_some();
        let program = self.clips.iter().find(same).and_then(|c| c.program.clone());
        self.icon(program.as_deref(), game)
    }

    pub fn clip(&self, file: &str) -> Option<&Clip> {
        self.clips.iter().find(|c| c.file == file)
    }

    /// What a clip without a name is called: the hour it was made.
    pub fn plain_title(c: &Clip) -> String {
        c.time.get(11..16).unwrap_or(&c.game).into()
    }

    pub fn title(&self, c: &Clip) -> String {
        self.saved.notes(&c.file).title.unwrap_or_else(|| Self::plain_title(c))
    }

    pub fn list(&mut self) {
        let mut games: Vec<Game> = vec![];
        // The chosen game's last clip may be gone.
        if !self.clips.iter().any(|c| c.game == self.game) {
            self.game.clear();
        }
        let programs: Vec<(String, Option<String>)> =
            self.clips.iter().map(|c| (c.game.clone(), c.program.clone())).collect();
        for (game, program) in programs {
            match games.iter_mut().find(|g| g.name == game) {
                Some(g) => g.count += 1,
                None => {
                    let icon = self.icon(program.as_deref(), &game);
                    games.push(Game { name: game.into(), count: 1, icon });
                }
            }
        }
        let fits = |c: &&Clip| {
            let notes = self.saved.notes(&c.file);
            let tag = tag(c);
            let text = format!("{} {} {} {tag}", self.title(c), c.game, c.time).to_lowercase();
            (self.show == Show::All || notes.favorite)
                && (self.game.is_empty() || c.game == self.game)
                && self.search.split_whitespace().all(|w| text.contains(w))
        };
        let mut shown: Vec<&Clip> = self.clips.iter().filter(fits).collect();
        catalog::sort(
            &mut shown,
            match self.order {
                Order::Newest => Sorting::Newest,
                Order::Oldest => Sorting::Oldest,
                Order::Biggest => Sorting::Biggest,
            },
        );
        let (now, by_size) = (shell::now(), self.order == Order::Biggest);
        let picture_of =
            |game: &str| games.iter().find(|g| g.name == game).map(|g| g.icon.clone()).unwrap_or_default();
        let mut groups: Vec<(String, &str, Vec<Card>)> = vec![];
        for c in &shown {
            let notes = self.saved.notes(&c.file);
            let picture = self.pictures.get(&c.file);
            let day = names::day(&c.time, &now);
            let mut title = self.title(c);
            if by_size && notes.title.is_none() && !day.is_empty() {
                title = format!("{day}, {title}");
            }
            let card = Card {
                file: c.file.as_str().into(),
                name: self.title(c).into(),
                title: title.into(),
                length: names::length(c.length).into(),
                size: names::size(c.size).into(),
                game: c.game.as_str().into(),
                icon: picture_of(&c.game),
                favorite: notes.favorite,
                tag: tag(c).into(),
                loaded: picture.is_some(),
                thumb: picture.cloned().unwrap_or_default(),
            };
            // Without a day there is no heading, so everything can stand together.
            let (day, game) = if by_size { (String::new(), "") } else { (day, c.game.as_str()) };
            match groups.iter_mut().find(|g| g.0 == day && g.1 == game) {
                Some(g) => g.2.push(card),
                None => groups.push((day, game, vec![card])),
            }
        }
        let count = shown.len();
        let mut rows = vec![];
        for (n, (day, game, cards)) in groups.into_iter().enumerate() {
            if self.cards.len() == n {
                self.cards.push(Rc::default());
            }
            update(&self.cards[n], cards);
            rows.push(Group {
                day: day.into(),
                game: game.into(),
                icon: picture_of(game),
                cards: self.cards[n].clone().into(),
            });
        }
        self.cards.truncate(rows.len());
        update(&self.groups, rows);
        games.sort_by_key(|g| g.name.to_lowercase());
        self.ui(|w| {
            let list = w.global::<Library>();
            list.set_total(self.clips.len() as i32);
            list.set_shown(count as i32);
            list.set_games(ModelRc::new(VecModel::from(games)));
            list.set_show(self.show);
            list.set_order(self.order);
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
        for cards in &self.cards {
            if let Some((n, mut c)) = cards.iter().enumerate().find(|(_, c)| c.file == file) {
                change(&mut c);
                return cards.set_row_data(n, c);
            }
        }
    }

    /// The picture of a card, if it is in memory.
    pub fn picture(&self, file: &str) -> Option<Image> {
        self.pictures.get(file).cloned()
    }

    fn pictured(&mut self, path: &Path, picture: Option<Pixels>) {
        let Some(file) = path.file_name().and_then(|f| f.to_str()).map(String::from) else { return };
        let Some(picture) = picture.map(Image::from_rgb8) else { return };
        self.pictures.insert(file.clone(), picture.clone());
        self.made.retain(|f| *f != file);
        self.made.push_back(file.clone());
        // Dropping one that is on the screen would only have it made again. Cards are never
        // smaller than this.
        let mut on_screen = 0;
        self.ui(|w| {
            let s = w.window().size().to_logical(w.window().scale_factor());
            on_screen = (s.width / 258.0 + 1.0) as usize * (s.height / 230.0 + 2.0) as usize;
        });
        if self.made.len() > PICTURES.max(on_screen) {
            if let Some(old) = self.made.pop_front() {
                self.pictures.remove(&old);
                self.row(&old, |c| (c.loaded, c.thumb) = (false, Image::default()));
            }
        }
        self.row(&file, |c| (c.loaded, c.thumb) = (true, picture));
    }

    /// Gives a clip a name, or takes it away when it is empty. True if that changed anything.
    pub fn set_title(&mut self, file: &str, title: &str) -> bool {
        let Some(c) = self.clip(file) else { return false };
        let title = title.trim();
        if title == self.title(c) {
            return false;
        }
        let new = (!title.is_empty() && title != Self::plain_title(c)).then(|| title.to_string());
        self.saved.change(file, |n| n.title = new);
        true
    }

    pub fn flip_favorite(&mut self, file: &str) {
        self.saved.change(file, |n| n.favorite = !n.favorite);
        self.save_library();
        self.list();
    }
}
