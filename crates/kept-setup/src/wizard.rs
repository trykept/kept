//! The installer's window.

use crate::picture::{about, bytes, keep_drawing, language};
use crate::scene::{Mood, Scene};
use crate::{Advice, Part, SetupWindow, Voice};
use kept_core::advice::{clip_megabytes, isolate_voice, recommend, Pc, Reason, GB};
use kept_core::settings::{DiscordStatus, Quality, Settings, VideoSettings};
use kept_core::texts::{chosen, in_all, LANGUAGES};
use kept_core::tr;
use kept_platform::{keys, pc, shell};
use kept_setup::install::{self, Places};
use kept_setup::package::Package;
use slint::{ComponentHandle, ModelRc, VecModel, Weak};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const QUALITIES: [Quality; 4] =
    [Quality::Featherweight, Quality::SweetSpot, Quality::Showpiece, Quality::NoLimits];
const DISCORD: [DiscordStatus; 3] = [DiscordStatus::Off, DiscordStatus::Playing, DiscordStatus::Always];
/// Each thing stays on the screen long enough to be read.
const READING: Duration = Duration::from_millis(650);
const WORKING: Duration = Duration::from_millis(450);

struct State {
    settings: Settings,
    /// Settings that were there before are the user's own, and no advice changes them.
    had: bool,
    pc: Option<Pc>,
    looking: bool,
}

type Shared = (Arc<Places>, Arc<Mutex<Package>>);

fn on_window(w: &Weak<SetupWindow>, f: impl FnOnce(SetupWindow) + Send + 'static) {
    let _ = w.upgrade_in_event_loop(f);
}

/// Waits until this much time has passed since `start`, which then is now.
fn until(start: &mut Instant, wait: Duration) {
    std::thread::sleep(wait.saturating_sub(start.elapsed()));
    *start = Instant::now();
}

/// "AMD Ryzen 7 5800X 8-Core Processor" is called Ryzen 7 5800X by everyone.
fn short(name: &str) -> String {
    let mut name = name.replace("(R)", "").replace("(TM)", "").replace("(C)", "");
    for end in [" with ", " w/ ", " @ ", " CPU"] {
        if let Some(at) = name.find(end) {
            name.truncate(at);
        }
    }
    let skip = |w: &&str| {
        let core = w.to_lowercase().ends_with("-core");
        !core && !["AMD", "Intel", "NVIDIA", "Processor", "Graphics", "Laptop", "GPU"].contains(w)
    };
    let words = name.split_whitespace().filter(skip).collect::<Vec<_>>().join(" ");
    if words.is_empty() {
        name.trim().to_string()
    } else {
        words
    }
}

/// What was bought, since Windows keeps a little for itself.
fn whole_gigabytes(bytes: u64) -> u64 {
    let n = bytes.div_ceil(1 << 30);
    let usual = [4, 6, 8, 12, 16, 24, 32, 48, 64, 96, 128, 192, 256];
    usual.into_iter().find(|u| *u >= n && *u - n <= u / 8).unwrap_or(n)
}

fn parts(pc: &Pc) -> Vec<Part> {
    let part = |value: String, note: String| Part { value: value.into(), note: note.into() };
    let memory = whole_gigabytes(pc.memory);
    let chip = pc.chip();
    vec![
        part(short(&pc.processor), tr!("{} threads", pc.threads)),
        part(tr!("{} GB", memory), if memory >= 16 { tr!("More than enough") } else { tr!("Enough") }),
        part(
            chip.map_or_else(|| tr!("None found"), |c| short(&c.name)),
            if pc.can_record() { tr!("Records without slowing the game") } else { tr!("Cannot record") },
        ),
        part(bytes(pc.free), tr!("free")),
    ]
}

impl State {
    /// Everything on the screen that depends on the PC or on the language.
    fn show(&self, w: &SetupWindow) {
        w.set_language(LANGUAGES.iter().position(|l| l.code == chosen().code).unwrap_or(0) as i32);
        let clips = &self.settings.clip_dir;
        w.set_folder(clips.display().to_string().into());
        let Some(pc) = &self.pc else { return };
        if w.get_pc_done() {
            w.set_pc(ModelRc::new(VecModel::from(parts(pc))));
        }
        let height = self.settings.video.height;
        w.set_lines(format!("{height}p").into());
        let sizes = QUALITIES.map(|q| clip_megabytes(q, height) as i32);
        w.set_sizes(ModelRc::new(VecModel::from(sizes.to_vec())));
        let free = shell::disk_space(clips).map_or(pc.free, |(free, _)| free);
        let size = sizes[w.get_quality().clamp(0, 3) as usize] as u64;
        w.set_fits(about(free / (size * 1_000_000)).into());
    }

    fn found(&mut self, w: &SetupWindow, pc: Pc) {
        let a = recommend(&pc);
        w.set_advised(QUALITIES.iter().position(|q| *q == a.video.quality).unwrap_or(1) as i32);
        w.set_advice(match a.reason {
            Reason::Usual => Advice::Usual,
            Reason::Plenty => Advice::Plenty,
            Reason::LittleSpace => Advice::LittleSpace,
            Reason::SmallPc => Advice::SmallPc,
        });
        w.set_can_record(pc.can_record());
        w.set_small(pc.small() || pc.memory < 8 * GB);
        if !self.had {
            w.set_quality(w.get_advised());
            self.settings.video = a.video;
        }
        self.pc = Some(pc);
        w.set_pc_done(true);
        self.show(w);
    }

    fn answers(&self, w: &SetupWindow) -> Settings {
        let mut s = self.settings.clone();
        // A quality set by hand has no place on the list, and stays unless another is chosen.
        if let Some(q) = usize::try_from(w.get_quality()).ok().and_then(|n| QUALITIES.get(n)) {
            // Leaves behind the size and speed of a custom quality.
            let height = if s.video.quality == Quality::Custom { 1080 } else { s.video.height };
            s.video = VideoSettings { quality: *q, height, fps: 60, ..s.video };
        }
        s.language = chosen().code.into();
        s.audio.isolate_voice = w.get_isolate();
        // Settings is the place to turn it off, and that stays when Kept is installed again.
        s.start_with_system |= !self.had;
        s.discord = DISCORD[w.get_discord().clamp(0, 2) as usize];
        s
    }
}

/// Looks at the PC on a thread of its own, telling each part as it is found.
fn look(w: Weak<SetupWindow>, state: &Rc<RefCell<State>>, (_, package): &Shared) {
    let mut s = state.borrow_mut();
    if std::mem::replace(&mut s.looking, true) {
        return;
    }
    let (clips, had, package) = (s.settings.clip_dir.clone(), s.had, package.clone());
    FOUND.with_borrow_mut(|f| *f = Some(state.clone()));
    std::thread::spawn(move || {
        let mut start = Instant::now();
        let pc = pc::look(&clips);
        let all = parts(&pc);
        for n in 1..=all.len() {
            until(&mut start, READING);
            let some = all[..n].to_vec();
            on_window(&w, move |w| w.set_pc(ModelRc::new(VecModel::from(some))));
        }
        until(&mut start, READING);
        on_window(&w, move |w| {
            FOUND.with_borrow(|f| {
                if let Some(s) = f {
                    s.borrow_mut().found(&w, pc);
                }
            });
        });
        let speed = package.lock().ok().and_then(|mut p| install::voice_speed(&mut p));
        on_window(&w, move |w| {
            let good = isolate_voice(speed);
            w.set_voice_seconds(format!("{:.0}", speed.map_or(0.0, |s| (s * 30.0).max(1.0))).into());
            w.set_voice(if good { Voice::Good } else { Voice::Slow });
            if !had && !w.get_isolate_chosen() {
                w.set_isolate(good);
            }
        });
    });
}

thread_local! {
    /// For the thread that looks at the PC, which cannot hold it itself.
    static FOUND: RefCell<Option<Rc<RefCell<State>>>> = const { RefCell::new(None) };
}

/// Installs on a thread of its own. Without settings, those on the PC stay as they are.
fn install(w: &SetupWindow, (places, package): &Shared, settings: Option<Settings>) {
    w.set_problem("".into());
    w.set_ready(false);
    w.set_progress(0.0);
    w.set_job(0);
    w.set_step(6);
    let (places, package, w) = (places.clone(), package.clone(), w.as_weak());
    std::thread::spawn(move || {
        let job = |n: i32| {
            on_window(&w, move |w| {
                w.set_job(n);
                w.set_progress(0.7 + 0.1 * n as f32);
            });
        };
        let work = || {
            let mut start = Instant::now();
            let mut package = package.lock().map_err(|e| e.to_string())?;
            let mut shown = Instant::now();
            install::copy(&mut package, &places, |f| {
                if shown.elapsed() > Duration::from_millis(15) || f >= 1.0 {
                    shown = Instant::now();
                    on_window(&w, move |w| w.set_progress(f * 0.7));
                }
            })?;
            until(&mut start, WORKING);
            job(1);
            if let Some(s) = &settings {
                install::save_settings(&places, s)?;
            }
            until(&mut start, WORKING);
            job(2);
            install::register(&places, package.size())?;
            until(&mut start, WORKING);
            job(3);
            install::start(&places, false)?;
            until(&mut start, WORKING);
            Ok::<(), String>(())
        };
        let result = work();
        on_window(&w, move |w| match result {
            Ok(()) => {
                w.set_job(4);
                w.set_progress(1.0);
                w.set_ready(true);
            }
            Err(e) => w.set_problem(e.into()),
        });
    });
}

fn change_key(s: &mut Settings, name: String) -> Result<String, String> {
    keys::parse(&name)?;
    let others = [&s.keys.long, &s.keys.desktop, &s.keys.screenshot].into_iter();
    let others = others.chain(s.hotkeys.iter().skip(1).map(|h| &h.keys));
    if others.into_iter().any(|k| k.eq_ignore_ascii_case(&name)) {
        return Err(tr!("{} already does something else in Kept.", name));
    }
    if let Some(h) = s.hotkeys.first_mut() {
        h.keys = name.clone();
    }
    Ok(name)
}

pub fn run(places: Places, package: Package) -> Result<(), Box<dyn std::error::Error>> {
    let loaded =
        places.paths.settings.exists().then(|| Settings::load(&places.paths.settings).ok()).flatten();
    let had = loaded.is_some();
    let mut settings = loaded.map_or_else(Settings::default, |(s, _)| s);
    if settings.clip_dir == PathBuf::new() {
        settings.clip_dir = places.paths.clips.clone();
    }
    let w = SetupWindow::new()?;
    language(shell::language(&settings.language));
    let hello = in_all("Choose your language");
    w.set_hello(ModelRc::new(VecModel::from_iter(hello.into_iter().map(Into::into))));
    w.set_languages(ModelRc::new(VecModel::from_iter(LANGUAGES.iter().map(|l| l.name.into()))));
    w.set_installed(
        places.installed().map_or_else(String::new, |v| if v.is_empty() { "?".into() } else { v }).into(),
    );
    w.set_key(settings.hotkeys.first().map_or("F8", |h| &h.keys).into());
    if had {
        w.set_quality(QUALITIES.iter().position(|q| *q == settings.video.quality).map_or(-1, |n| n as i32));
        w.set_isolate(settings.audio.isolate_voice);
        w.set_discord(DISCORD.iter().position(|d| *d == settings.discord).unwrap_or(0) as i32);
    }
    let state = Rc::new(RefCell::new(State { settings, had, pc: None, looking: false }));
    state.borrow().show(&w);
    let shared: Shared = (Arc::new(places), Arc::new(Mutex::new(package)));

    let weak = w.as_weak();
    let with = move |f: &dyn Fn(&SetupWindow)| {
        if let Some(w) = weak.upgrade() {
            f(&w);
        }
    };
    let with = Rc::new(with);
    w.on_choose_language({
        let (with, state) = (with.clone(), state.clone());
        move |at| {
            language(at.max(0) as usize);
            with(&|w| state.borrow().show(w));
        }
    });
    w.on_go({
        let (with, state, shared) = (with.clone(), state.clone(), shared.clone());
        move |step| {
            with(&|w| {
                w.set_step(step);
                if step == 1 {
                    look(w.as_weak(), &state, &shared);
                }
            });
        }
    });
    w.on_press({
        let (with, state) = (with.clone(), state.clone());
        move |text, ctrl, alt, shift, win| {
            // Keys such as Ctrl alone have no name, and wait for the next one.
            let Some(name) = keys::pressed(&text, ctrl, alt, shift, win) else { return false };
            let result = change_key(&mut state.borrow_mut().settings, name);
            with(&|w| match &result {
                Ok(name) => {
                    w.set_key(name.into());
                    w.set_key_problem("".into());
                }
                Err(e) => w.set_key_problem(e.into()),
            });
            result.is_ok()
        }
    });
    w.on_pick_folder({
        let (with, state) = (with.clone(), state.clone());
        move || {
            with(&|w| {
                FOUND.with_borrow_mut(|f| *f = Some(state.clone()));
                let w = w.as_weak();
                // The dialog blocks, and the pictures go on meanwhile.
                std::thread::spawn(move || {
                    let Some(folder) = shell::pick(shell::Pick::Folder) else { return };
                    on_window(&w, move |w| {
                        FOUND.with_borrow(|f| {
                            if let Some(s) = f {
                                s.borrow_mut().settings.clip_dir = folder;
                                s.borrow().show(&w);
                            }
                        });
                    });
                });
            });
        }
    });
    // Set again by an update that failed, to try the same again.
    let updating = Rc::new(std::cell::Cell::new(false));
    w.on_update({
        let (with, shared, updating) = (with.clone(), shared.clone(), updating.clone());
        move || {
            updating.set(true);
            with(&|w| install(w, &shared, None));
        }
    });
    w.on_install({
        let (with, state, shared) = (with.clone(), state.clone(), shared.clone());
        move || {
            with(&|w| {
                let again = w.get_step() == 6 && updating.get();
                updating.set(again);
                let settings = (!again).then(|| state.borrow().answers(w));
                install(w, &shared, settings);
            });
        }
    });
    w.on_open({
        let places = shared.0.clone();
        move || {
            shell::open(&places.programs.join(install::WINDOW));
            let _ = slint::quit_event_loop();
        }
    });
    w.on_minimize({
        let with = with.clone();
        move || with(&|w| w.window().set_minimized(true))
    });
    w.on_leave(|| {
        let _ = slint::quit_event_loop();
    });
    // Closing from the taskbar must not stop half way.
    w.window().on_close_requested({
        let with = with.clone();
        move || {
            let busy = std::cell::Cell::new(false);
            with(&|w| busy.set(w.get_step() == 6 && !w.get_ready() && w.get_problem().is_empty()));
            if busy.get() {
                slint::CloseRequestResponse::KeepWindowShown
            } else {
                slint::CloseRequestResponse::HideWindow
            }
        }
    });

    let (mut mood, mut quality) = (Mood { quality: 1.0, clean: 1.0 }, -1);
    let _pictures = keep_drawing(
        &w,
        move |w| {
            // The number of clips that fit depends on the answer.
            if w.get_quality() != quality {
                quality = w.get_quality();
                state.borrow().show(w);
            }
            let to = |from: f32, to: f32| from + (to - from) * 0.12;
            mood.quality = to(mood.quality, w.get_quality().max(0) as f32);
            mood.clean = to(mood.clean, if w.get_isolate() { 1.0 } else { 0.0 });
            let scene = [Scene::Welcome, Scene::Scan, Scene::Quality, Scene::Voice];
            usize::try_from(w.get_step()).ok().and_then(|n| scene.get(n)).map(|s| (*s, mood))
        },
        |w, p| w.set_scene(p),
    );
    w.run()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_as_people_say_them() {
        assert_eq!(short("AMD Ryzen 7 5800X 8-Core Processor"), "Ryzen 7 5800X");
        assert_eq!(short("AMD Ryzen AI 7 350 w/ Radeon 860M"), "Ryzen AI 7 350");
        assert_eq!(short("Intel(R) Core(TM) i5-9400F CPU @ 2.90GHz"), "Core i5-9400F");
        assert_eq!(short("13th Gen Intel(R) Core(TM) i7-13700K"), "13th Gen Core i7-13700K");
        assert_eq!(short("NVIDIA GeForce RTX 5060 Laptop GPU"), "GeForce RTX 5060");
        assert_eq!(short("AMD Radeon(TM) 860M Graphics"), "Radeon 860M");
        assert_eq!(short("Intel(R) Graphics"), "Intel Graphics");
    }

    #[test]
    fn memory_as_it_was_bought() {
        let gib = |n: f64| (n * 1_073_741_824.0) as u64;
        assert_eq!(
            [31.1, 15.9, 7.7, 3.9, 27.5, 20.0].map(|n| whole_gigabytes(gib(n))),
            [32, 16, 8, 4, 32, 20]
        );
    }

    #[test]
    fn a_key_in_use_is_refused() {
        let mut s = Settings::default();
        assert!(change_key(&mut s, "Ctrl+F8".into()).is_err());
        assert!(change_key(&mut s, "A".into()).is_err());
        assert_eq!(s.hotkeys[0].keys, "F8");
        assert_eq!(change_key(&mut s, "F9".into()).as_deref(), Ok("F9"));
        assert_eq!(s.hotkeys[0].keys, "F9");
    }
}
