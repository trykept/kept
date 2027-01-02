//! The settings page. Every change is written at once, and the recorder picks it up by itself.

use crate::app::{later, open, to_quality, with, App};
use crate::*;
use kept_core::settings::{CaptureMode, DiscordStatus, Hotkey, Quality, Settings, AUTO};
use kept_core::texts::LANGUAGES;
use kept_core::tr;
use kept_library::{names, options};
use kept_platform::shell::{self, Pick as Browse};
use kept_platform::{keys, microphones, update};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::path::{Path, PathBuf};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const CODE: &str = "https://github.com/trykept/kept";
const LENGTHS: [u32; 7] = [15, 30, 60, 120, 300, 600, 1_200];
const AFTER: [u32; 6] = [0, 3, 5, 10, 15, 30];
const DISCORD: [DiscordStatus; 3] = [DiscordStatus::Off, DiscordStatus::Playing, DiscordStatus::Always];
const HEIGHTS: [u32; 4] = [720, 1080, 1440, 2160];
const RATES: [u32; 4] = [30, 60, 120, 144];
const BITRATES: [u32; 6] = [10, 20, 30, 50, 80, 120];

fn list<T: Clone + 'static>(all: impl IntoIterator<Item = T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(all.into_iter().collect::<Vec<_>>()))
}

fn pick(usual: &[u32], now: u32, label: impl Fn(u32) -> String) -> Pick {
    let (all, at) = options::with_present(usual, now);
    Pick { labels: list(all.into_iter().map(|v| SharedString::from(label(v)))), index: at as i32 }
}

/// The value at a place in the list that `pick` made.
fn picked(usual: &[u32], now: u32, at: i32) -> u32 {
    options::with_present(usual, now).0.get(at as usize).copied().unwrap_or(now)
}

fn texts(all: &[String]) -> ModelRc<SharedString> {
    list(all.iter().map(|t| SharedString::from(t.as_str())))
}

fn preset(q: Quality) -> Preset {
    match q {
        Quality::Featherweight => Preset::Featherweight,
        Quality::SweetSpot => Preset::SweetSpot,
        Quality::Showpiece => Preset::Showpiece,
        Quality::NoLimits => Preset::NoLimits,
        Quality::Custom => Preset::Custom,
    }
}

/// The microphones to choose from. The first is the one Windows uses.
fn microphone_list(chosen: &Option<String>) -> (Vec<String>, usize) {
    let mut all = microphones();
    let mut at = 0;
    if let Some(c) = chosen {
        let found = all.iter().position(|m| m.to_lowercase().contains(&c.to_lowercase()));
        // One that is unplugged now must not be forgotten.
        at = found.unwrap_or_else(|| {
            all.push(c.clone());
            all.len() - 1
        }) + 1;
    }
    all.insert(0, tr!("The one Windows uses"));
    (all, at)
}

fn stem(p: &Path) -> String {
    p.file_stem().unwrap_or_default().to_string_lossy().to_lowercase()
}

fn change(f: impl FnOnce(&mut Settings)) {
    with(|a| a.change_settings(f));
}

fn add(all: &mut Vec<String>, new: String) {
    if !new.is_empty() && !all.iter().any(|a| a.eq_ignore_ascii_case(&new)) {
        all.push(new);
    }
}

fn remove(all: &mut Vec<String>, at: i32) {
    if (at as usize) < all.len() {
        all.remove(at as usize);
    }
}

/// The dialog has its own thread, so the window stays alive behind it.
fn ask(what: Browse, then: impl FnOnce(&mut App, PathBuf) + Send + 'static) {
    std::thread::spawn(move || {
        if let Some(p) = shell::pick(what) {
            later(move |a| then(a, p));
        }
    });
}

/// The keys that are not for clips: -1 long, -2 desktop, -3 screenshot.
fn other_key(s: &mut Settings, at: i32) -> Option<&mut String> {
    match at {
        -1 => Some(&mut s.keys.long),
        -2 => Some(&mut s.keys.desktop),
        -3 => Some(&mut s.keys.screenshot),
        _ => None,
    }
}

pub fn connect(window: &Main) {
    window.on_open_screenshots(|| {
        with(|a| {
            let dir = a.dir.join("Screenshots");
            let _ = std::fs::create_dir_all(&dir);
            open(dir);
        })
    });
    window.on_open_settings(|section| {
        with(|a| {
            a.pause();
            a.ui(|w| {
                w.global::<Config>().set_section(section);
                w.global::<Config>().set_key_problem("".into());
                w.set_settings(true);
            });
            // Microphones and folder sizes may have changed.
            a.read_settings();
        })
    });
    let c = window.global::<Config>();
    c.on_leave(|| {
        with(|a| {
            a.leave_settings();
        })
    });
    c.on_open_file(|| {
        with(|a| {
            if !a.paths.settings.exists() {
                a.change_settings(|_| ());
            }
            open(a.paths.settings.clone());
        })
    });
    c.on_set_key(|at, text, ctrl, alt, shift, win| {
        // Alt, Ctrl and the like arrive by themselves first.
        let Some(name) = keys::pressed(&text, ctrl, alt, shift, win) else { return false };
        let mut done = false;
        with(|a| {
            let clips = a.hotkeys.len() as i32 - 3;
            // The other keys stand after the clip keys.
            let place = if at < 0 { clips - 1 - at } else { at };
            let used = a.hotkeys.iter().enumerate().any(|(n, h)| n as i32 != place && *h == name);
            let problem = if used {
                tr!("You already use {} for something else.", name)
            } else {
                keys::parse(&name).err().unwrap_or_default()
            };
            a.ui(|w| w.global::<Config>().set_key_problem(problem.as_str().into()));
            if problem.is_empty() {
                done = true;
                a.change_settings(|s| match (other_key(s, at), at) {
                    (Some(k), _) => *k = name,
                    (None, n) => {
                        if let Some(h) = usize::try_from(n).ok().and_then(|n| s.hotkeys.get_mut(n)) {
                            h.keys = name;
                        }
                    }
                });
            }
        });
        done
    });
    c.on_clear_key(|at| {
        change(|s| {
            if let Some(k) = other_key(s, at) {
                k.clear();
            }
        })
    });
    c.on_set_length(|at, n| {
        change(|s| {
            if let Some(h) = s.hotkeys.get_mut(at as usize) {
                h.seconds = picked(&LENGTHS, h.seconds, n);
            }
        })
    });
    c.on_add_hotkey(|| {
        change(|s| {
            // A key that is free, since an empty one would be a mistake in the file.
            let free = (1..=12).rev().map(|n| format!("Alt+F{n}"));
            let used = |k: &String| s.hotkeys.iter().any(|h| h.keys.eq_ignore_ascii_case(k));
            // Alt+F4 closes windows.
            if let Some(keys) = free.filter(|k| k != "Alt+F4").find(|k| !used(k)) {
                s.hotkeys.push(Hotkey { keys, seconds: 60 });
            }
        })
    });
    c.on_remove_hotkey(|at| {
        change(|s| {
            if s.hotkeys.len() > 1 && (at as usize) < s.hotkeys.len() {
                s.hotkeys.remove(at as usize);
            }
        })
    });
    c.on_set_after(|n| change(|s| s.after_hotkey_seconds = picked(&AFTER, s.after_hotkey_seconds, n)));
    c.on_set_record(|on| {
        change(|s| s.mode = if on { CaptureMode::Manual } else { CaptureMode::Off });
    });
    c.on_set_desktop(|on| change(|s| s.record_desktop = on));
    c.on_add_game(|| {
        ask(Browse::Program, |a, p| {
            a.change_settings(|s| add(&mut s.extra_games, p.to_string_lossy().into_owned()))
        })
    });
    c.on_remove_game(|n| change(|s| remove(&mut s.extra_games, n)));
    c.on_set_preset(|p| change(|s| s.video.quality = to_quality(p)));
    c.on_set_height(|n| change(|s| s.video.height = picked(&HEIGHTS, s.video.height, n)));
    c.on_set_fps(|n| change(|s| s.video.fps = picked(&RATES, s.video.fps, n)));
    c.on_set_bitrate(|n| {
        change(|s| {
            // The first place means the four choices decide.
            if n == 0 {
                s.video.quality = Quality::SweetSpot;
            } else {
                s.video.bitrate_mbps = picked(&BITRATES, s.video.bitrate_mbps, n - 1);
                s.video.quality = Quality::Custom;
            }
        })
    });
    c.on_set_microphone_on(|on| change(|s| s.audio.record_microphone = on));
    c.on_set_microphone(|n| {
        change(|s| {
            let (all, _) = microphone_list(&s.audio.microphone);
            s.audio.microphone = if n <= 0 { None } else { all.get(n as usize).cloned() };
        })
    });
    c.on_set_mono(|on| change(|s| s.audio.mic_mono = on));
    c.on_set_isolate_voice(|on| change(|s| s.audio.isolate_voice = on));
    c.on_add_voice(|| {
        ask(Browse::Program, |a, p| a.change_settings(|s| add(&mut s.audio.voice_apps, stem(&p))))
    });
    c.on_remove_voice(|n| change(|s| remove(&mut s.audio.voice_apps, n)));
    c.on_add_never(|| {
        ask(Browse::Program, |a, p| a.change_settings(|s| add(&mut s.audio.never_record, stem(&p))))
    });
    c.on_remove_never(|n| change(|s| remove(&mut s.audio.never_record, n)));
    c.on_set_auto_rocket(|on| {
        with(|a| {
            let _ = std::fs::remove_file(&a.paths.question);
            a.change_settings(|s| (s.plays.rocket_league.on, s.plays.rocket_league.asked) = (on, true));
        })
    });
    let weak = window.as_weak();
    c.on_ask_auto_rocket(move || {
        if let Some(w) = weak.upgrade() {
            w.set_box(Ask::RocketLeague);
        }
    });
    c.on_set_auto_play(|play, on| {
        change(|s| {
            let r = &mut s.plays.rocket_league;
            match play {
                Play::Goals => r.goals = on,
                Play::Assists => r.assists = on,
                Play::Saves => r.saves = on,
                Play::Demolitions => r.demolitions = on,
            }
        })
    });
    c.on_set_game(|name, on| {
        change(|s| {
            let g = s.games.entry(name.to_lowercase()).or_default();
            // Following the main switch needs no entry of its own.
            g.enabled = (!on).then_some(false);
            tidy(s, &name);
        })
    });
    c.on_set_game_length(|name, n| {
        change(|s| {
            let usual = s.hotkeys.first().map_or(30, |h| h.seconds);
            let g = s.games.entry(name.to_lowercase()).or_default();
            let chosen = picked(&LENGTHS, g.seconds.unwrap_or(usual), n);
            g.seconds = (chosen != usual).then_some(chosen);
            tidy(s, &name);
        })
    });
    c.on_change_folder(|| ask(Browse::Folder, |a, p| a.change_settings(|s| s.clip_dir = p)));
    c.on_open_folder(|| {
        with(|a| {
            let _ = std::fs::create_dir_all(&a.dir);
            open(a.dir.clone());
        })
    });
    c.on_set_language(|n| {
        change(|s| {
            s.language =
                usize::try_from(n - 1).ok().and_then(|n| LANGUAGES.get(n)).map_or(AUTO, |l| l.code).into()
        })
    });
    c.on_set_messages(|on| change(|s| s.messages = on));
    c.on_set_discord(|n| change(|s| s.discord = DISCORD[n.clamp(0, 2) as usize]));
    c.set_version(VERSION.into());
    c.on_look_for_newer(|| {
        with(|a| a.newer(Newer::Looking));
        std::thread::spawn(|| {
            let found = update::look(&update::Source::usual(), VERSION, &|| true);
            later(|a| match found {
                Ok(Some(u)) => {
                    a.ui(|w| w.global::<Config>().set_newer_version(u.version.as_str().into()));
                    a.found = Some(u);
                    a.newer(Newer::Found);
                }
                Ok(None) => a.newer(Newer::None),
                Err(_) => a.newer(Newer::Failed),
            });
        });
    });
    c.on_get_newer(|| {
        with(|a| {
            // One that was not installed has nothing that an installer could replace.
            let Some(u) = a.found.clone() else { return };
            if !update::installed() {
                return open(format!("{CODE}/releases/latest").into());
            }
            a.newer(Newer::Getting);
            let dir = a.paths.update.clone();
            std::thread::spawn(move || {
                let file = update::bring(&u, &dir, &|| true);
                later(|a| match file {
                    Ok(file) => {
                        a.install = Some(file);
                        a.quit();
                    }
                    Err(_) => a.newer(Newer::Failed),
                });
            });
        })
    });
    c.on_open_page(|p| {
        open(match p {
            Page::Website => kept_core::presence::WEBSITE.into(),
            Page::Code => CODE.into(),
            Page::Problem => format!("{CODE}/issues/new/choose").into(),
            Page::Licenses => licenses(),
            Page::Slint => "https://slint.dev".into(),
            Page::Dpdfnet => "https://github.com/ceva-ip/DPDFNet".into(),
            Page::Tract => "https://github.com/sonos/tract".into(),
            Page::Icons => "https://github.com/google/material-design-icons".into(),
        })
    });
    c.on_set_update(|on| change(|s| s.update = on));
    c.on_set_sounds(|on| change(|s| s.sounds = on));
    c.on_set_start(|on| change(|s| s.start_with_system = on));
}

/// Everyone's licenses come with the installed Kept.
fn licenses() -> PathBuf {
    let here = std::env::current_exe().map(|exe| exe.with_file_name("LICENSE-others.txt"));
    here.ok().filter(|f| f.exists()).unwrap_or_else(|| format!("{CODE}/blob/main/LICENSE").into())
}

/// Removes a game's entry when nothing in it differs from the rest.
fn tidy(s: &mut Settings, name: &str) {
    let id = name.to_lowercase();
    if s.games.get(&id).is_some_and(|g| *g == Default::default()) {
        s.games.remove(&id);
    }
}

impl App {
    fn newer(&self, state: Newer) {
        self.ui(|w| w.global::<Config>().set_newer(state));
    }

    /// True if the page was open.
    pub fn leave_settings(&mut self) -> bool {
        let mut was = false;
        self.ui(|w| {
            was = w.get_settings();
            w.set_settings(false);
        });
        was
    }

    pub fn show_settings(&mut self, s: &Settings) {
        self.hotkeys = s.hotkeys.iter().map(|h| h.keys.clone()).collect();
        self.hotkeys.extend([s.keys.long.clone(), s.keys.desktop.clone(), s.keys.screenshot.clone()]);
        let mut shown = false;
        self.ui(|w| shown = w.get_settings());
        let usual = s.hotkeys.first().map_or(30, |h| h.seconds);
        let mut games: Vec<String> = self.clips.iter().map(|c| c.game.clone()).collect();
        for id in s.games.keys() {
            if !games.iter().any(|g| g.to_lowercase() == *id) {
                games.push(id.clone());
            }
        }
        games.sort_by_key(|g| g.to_lowercase());
        games.dedup();
        let games = games.into_iter().map(|name| {
            let g = s.games.get(&name.to_lowercase());
            GameRow {
                on: g.is_none_or(|g| g.enabled != Some(false)),
                length: pick(&LENGTHS, g.and_then(|g| g.seconds).unwrap_or(usual), options::seconds),
                name: name.into(),
            }
        });
        let hotkeys = s.hotkeys.iter().map(|h| Key {
            keys: h.keys.as_str().into(),
            length: pick(&LENGTHS, h.seconds, options::seconds),
        });
        let none = || tr!("No");
        let after = |v| if v == 0 { none() } else { options::seconds(v) };
        let custom = s.video.quality == Quality::Custom;
        let (rates, at) = options::with_present(&BITRATES, s.video.bitrate_mbps);
        let mut bitrates = vec![SharedString::from(none())];
        bitrates.extend(rates.iter().map(|v| SharedString::from(format!("{v} Mbps"))));
        let space: u64 = self.clips.iter().map(|c| c.size).sum();
        let program = |p: &String| {
            let path = Path::new(p);
            path.file_name().map_or(p.clone(), |f| f.to_string_lossy().into_owned())
        };
        let extra: Vec<String> = s.extra_games.iter().map(program).collect();
        self.ui(|w| {
            let c = w.global::<Config>();
            // Asking Windows for microphones takes a moment, so only when they are seen.
            if shown {
                let (all, at) = microphone_list(&s.audio.microphone);
                c.set_microphone(Pick { labels: texts(&all), index: at as i32 });
            }
            let (long, desktop, screenshot) = (&s.keys.long, &s.keys.desktop, &s.keys.screenshot);
            c.set_long_key(long.into());
            c.set_desktop_key(desktop.into());
            c.set_screenshot_key(screenshot.into());
            let top = w.global::<Top>();
            top.set_long_key(crate::app::keys(long));
            top.set_desktop_key(crate::app::keys(desktop));
            top.set_screenshot_key(crate::app::keys(screenshot));
            c.set_hotkeys(list(hotkeys));
            c.set_after(pick(&AFTER, s.after_hotkey_seconds, after));
            c.set_record(s.mode != CaptureMode::Off);
            c.set_desktop(s.record_desktop);
            c.set_extra_games(texts(&extra));
            c.set_preset(preset(s.video.quality));
            c.set_height(pick(&HEIGHTS, s.video.height, |v| format!("{v}p")));
            c.set_fps(pick(&RATES, s.video.fps, |v| v.to_string()));
            c.set_bitrate(Pick { labels: list(bitrates), index: if custom { at as i32 + 1 } else { 0 } });
            c.set_microphone_on(s.audio.record_microphone);
            c.set_mono(s.audio.mic_mono);
            c.set_isolate_voice(s.audio.isolate_voice);
            c.set_voice_apps(texts(&s.audio.voice_apps));
            c.set_never_record(texts(&s.audio.never_record));
            let r = &s.plays.rocket_league;
            c.set_auto_rocket(r.on);
            c.set_auto_goals(r.goals);
            c.set_auto_assists(r.assists);
            c.set_auto_saves(r.saves);
            c.set_auto_demolitions(r.demolitions);
            c.set_games(list(games));
            c.set_folder(self.dir.to_string_lossy().as_ref().into());
            c.set_space(names::size(space).into());
            let names = LANGUAGES.iter().map(|l| l.name.into());
            let all: Vec<SharedString> = [tr!("Same as Windows").into()].into_iter().chain(names).collect();
            let at = LANGUAGES.iter().position(|l| l.code == s.language).map_or(0, |n| n as i32 + 1);
            c.set_language(Pick { labels: list(all), index: at });
            c.set_start_with_windows(s.start_with_system);
            c.set_messages(s.messages);
            c.set_sounds(s.sounds);
            c.set_update(s.update);
            c.set_discord(DISCORD.iter().position(|d| *d == s.discord).unwrap_or(0) as i32);
        });
    }
}
