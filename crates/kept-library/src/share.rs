//! Copies of clips for other places: under Discord's free limit, upright for TikTok, or to send
//! for a link.

use crate::app::{later, with, App};
use crate::*;
use kept_core::{mp4, tr, Micros};
use kept_library::choices::{recorded, Sound as Heard};
use kept_library::edit::{fit_into, upright, Fitted};
use kept_library::reading::Reading;
use kept_library::{fit, names};
use kept_platform::{copy_file, drag_file, shell, PlatformError, Shape};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, Timer, TimerMode};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// Copies may still be on the clipboard, so they stay for a while.
const KEPT_FOR: Duration = Duration::from_secs(24 * 3600);
/// Nobody wants a copy for every step of a volume line.
const WAIT: Duration = Duration::from_millis(700);

/// More than TikTok's phone app takes would be wasted on a picture of this size.
const TIKTOK: u64 = 250_000_000;

/// What a copy is for.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Discord,
    Upright(Shape),
    /// No more bytes than this, for a link. True when the user drags it there.
    Link(u64, bool),
}

impl Kind {
    /// Whether the copy is made as soon as the user looks.
    fn at_once(self) -> bool {
        !matches!(self, Self::Link(_, false))
    }
}

/// What happens to a copy as soon as it is ready.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum After {
    Nothing,
    Copy,
    Upload,
}

/// What a copy is made of. The same again needs no new copy.
#[derive(Debug, Clone, PartialEq)]
pub struct Recipe {
    kind: Kind,
    file: String,
    size: u64,
    modified: SystemTime,
    sounds: Vec<Heard>,
    part: Option<(Micros, Micros)>,
}

struct Job {
    recipe: Recipe,
    stop: Arc<AtomicBool>,
    after: After,
}

#[derive(Default)]
pub struct Share {
    job: Option<Job>,
    made: Option<(Recipe, PathBuf, u64)>,
    wait: Timer,
}

/// Throws away copies from other days.
pub fn clean(dir: PathBuf) {
    std::thread::spawn(move || {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let age = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
            if age.is_some_and(|a| a > KEPT_FOR) {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    });
}

pub fn connect(window: &Main) {
    crate::links::connect(window);
    let list = window.global::<Library>();
    list.on_copy(|file| {
        with(|a| {
            if let Some(r) = a.recipe(&file) {
                a.make(r, After::Copy);
            }
        })
    });
    list.on_share(|file| {
        with(|a| {
            a.open(&file);
            a.share(true);
        })
    });
    list.on_stop_copy(|| with(App::stop_copy));
    let e = window.global::<Editor>();
    e.on_share(|on| with(|a| a.share(on)));
    e.on_copy(|| {
        with(|a| {
            if let Some(r) = a.open_recipe() {
                a.make(r, After::Copy);
            }
        })
    });
    let window = window.as_weak();
    e.on_drag(move || {
        let window = window.clone();
        // Windows takes over until the file is dropped, so the app must be free meanwhile.
        Timer::single_shot(Duration::ZERO, move || {
            let mut path = None;
            with(|a| {
                let now = a.open_recipe();
                path = a.share.made.as_ref().filter(|m| Some(&m.0) == now.as_ref()).map(|m| m.1.clone());
            });
            let Some(path) = path else { return };
            let result = drag_file(&path);
            // The window never hears that the button went up.
            if let Some(w) = window.upgrade() {
                let (position, button) = (LogicalPosition::new(-1.0, -1.0), PointerEventButton::Left);
                let _ =
                    w.window().dispatch_event_with_result(WindowEvent::PointerReleased { position, button });
                let _ = w.window().dispatch_event_with_result(WindowEvent::PointerExited);
            }
            with(|a| match result {
                Ok(true) => a.was_shared(),
                Ok(false) => {}
                Err(e) => a.report(Err(e)),
            });
        });
    });
}

fn free_folder(dir: &Path) -> std::io::Result<PathBuf> {
    let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_millis();
    let dir = dir.join(stamp.to_string());
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

impl App {
    /// A clip as it was left the last time.
    fn recipe(&self, file: &str) -> Option<Recipe> {
        let c = self.clip(file)?;
        let notes = self.saved.notes(file);
        let apps: Vec<_> = mp4::read_sources(&c.path).ok()?.into_iter().skip(1).collect();
        let sounds = notes.sounds.filter(|s| s.len() == apps.len()).unwrap_or_else(|| recorded(&apps));
        let part = notes.part.filter(|p| 0 <= p.0 && p.0 < p.1);
        Some(Recipe {
            kind: Kind::Discord,
            file: file.into(),
            size: c.size,
            modified: c.modified,
            sounds,
            part,
        })
    }

    /// The open clip as it is now.
    pub fn open_recipe(&self) -> Option<Recipe> {
        let mut kind = Kind::Discord;
        self.ui(|w| {
            let e = w.global::<Editor>();
            kind = match e.get_place() {
                Place::Tiktok => Kind::Upright(if e.get_whole() { Shape::Whole } else { Shape::Fill }),
                Place::Link => Kind::Link(self.links.limit(), self.links.by_hand()),
                _ => Kind::Discord,
            };
        });
        let (file, sounds, part) = self.edit.as_ref()?.state();
        let c = self.clip(&file)?;
        Some(Recipe { kind, size: c.size, modified: c.modified, file, sounds, part })
    }

    fn ready(&self, ready: Ready, size: u64) {
        self.ui(|w| {
            let e = w.global::<Editor>();
            e.set_ready(ready);
            e.set_copied(false);
            e.set_copy_size(names::size(size).into());
        });
    }

    /// Opens or closes the share panel.
    pub fn share(&mut self, on: bool) {
        self.ui(|w| w.global::<Editor>().set_sharing(on && w.get_editing()));
        self.share.wait.stop();
        match self.open_recipe() {
            Some(r) if on && r.kind.at_once() => self.make(r, After::Nothing),
            // One that was asked for goes on, whatever is open.
            _ if self.share.job.as_ref().is_some_and(|j| j.after == After::Copy) => {}
            _ => self.stop_copy(),
        }
    }

    /// Before the file of a clip changes or goes. A copy that was asked for may finish first,
    /// unless the clip is going away.
    pub fn let_go(&mut self, file: &str, gone: bool) {
        self.share.wait.stop();
        if self.share.job.as_ref().is_some_and(|j| j.recipe.file == file && (gone || j.after != After::Copy))
        {
            self.stop_copy();
        }
    }

    /// After a change to the open clip: its copy is no longer right.
    pub fn share_again(&mut self) {
        let Some(now) = self.open_recipe() else { return };
        let mut sharing = false;
        self.ui(|w| sharing = w.global::<Editor>().get_sharing());
        let same = match (&self.share.job, &self.share.made) {
            (Some(j), _) => j.recipe == now,
            (None, Some(m)) => m.0 == now,
            _ => false,
        };
        if !sharing || same {
            return;
        }
        self.stop_copy();
        self.forget_link();
        if !now.kind.at_once() {
            return;
        }
        self.ready(Ready::Making, 0);
        self.ui(|w| w.global::<Editor>().set_copied_part(0.0));
        self.share.wait.start(TimerMode::SingleShot, WAIT, || {
            with(|a| {
                if let Some(r) = a.open_recipe() {
                    a.make(r, After::Nothing);
                }
            })
        });
    }

    pub fn stop_copy(&mut self) {
        if let Some(j) = self.share.job.take() {
            j.stop.store(true, Relaxed);
        }
        self.ui(|w| w.global::<Library>().set_copying("".into()));
    }

    /// Makes the copy, unless it is there already or on its way.
    pub fn make(&mut self, recipe: Recipe, after: After) {
        if let Some(j) = self.share.job.as_mut().filter(|j| j.recipe == recipe) {
            if after != After::Nothing {
                j.after = after;
            }
            return;
        }
        if let Some((_, path, size)) = self.share.made.clone().filter(|m| m.0 == recipe && m.1.exists()) {
            return self.copy_ready(path, size, after);
        }
        self.stop_copy();
        let Some(path) = self.clip(&recipe.file).map(|c| c.path.clone()) else { return };
        let title = self.saved.notes(&recipe.file).title;
        let title =
            title.unwrap_or_else(|| path.file_stem().unwrap_or_default().to_string_lossy().into_owned());
        let (stop, dir) = (Arc::new(AtomicBool::new(false)), self.paths.shared.clone());
        self.share.job = Some(Job { recipe: recipe.clone(), stop: stop.clone(), after });
        self.ready(Ready::Making, 0);
        self.ui(|w| {
            w.global::<Editor>().set_copied_part(0.0);
            w.global::<Library>().set_progress(0.0);
            w.global::<Library>().set_copying(recipe.file.as_str().into());
            w.set_notice(Notice::None);
        });
        let reading = Reading::of(&path);
        std::thread::spawn(move || {
            let mut shown = 0.0;
            let progress = |p: f32| {
                if p < shown || p - shown > 0.01 {
                    shown = p;
                    let stop = stop.clone();
                    later(move |a| {
                        if !stop.load(Relaxed) {
                            a.ui(|w| {
                                w.global::<Editor>().set_copied_part(p);
                                w.global::<Library>().set_progress(p);
                            });
                        }
                    });
                }
                !stop.load(Relaxed)
            };
            let made = free_folder(&dir).map_err(|e| PlatformError::Os(e.to_string())).and_then(|dir| {
                let to = dir.join(names::export(&title, |_| false));
                let (sounds, part) = (&recipe.sounds, recipe.part);
                let result = match recipe.kind {
                    Kind::Discord => fit_into(&path, sounds, part, fit::DISCORD, &to, progress),
                    Kind::Link(limit, _) => fit_into(&path, sounds, part, limit, &to, progress),
                    Kind::Upright(shape) => upright(&path, sounds, part, shape, TIKTOK, &to, progress),
                };
                if !matches!(result, Ok(Fitted::Done(_))) {
                    let _ = std::fs::remove_dir(&dir);
                }
                Ok((result?, to))
            });
            drop(reading);
            later(move |a| {
                // Another copy may have taken its place.
                if a.share.job.as_ref().is_some_and(|j| Arc::ptr_eq(&j.stop, &stop)) {
                    a.copy_made(made);
                }
            });
        });
    }

    fn copy_made(&mut self, made: Result<(Fitted, PathBuf), PlatformError>) {
        let Some(job) = self.share.job.take() else { return };
        self.ui(|w| w.global::<Library>().set_copying("".into()));
        match made {
            Ok((Fitted::Done(size), path)) => {
                self.share.made = Some((job.recipe, path.clone(), size));
                self.copy_ready(path, size, job.after);
            }
            Ok((Fitted::TooLong, _)) => {
                self.ready(Ready::TooLong, 0);
                match job.after {
                    After::Copy => self.tell(Notice::TooLong, ""),
                    After::Upload => self.link_step(
                        LinkStep::Failed,
                        &tr!("The clip is too long for this place. Keep a shorter part."),
                    ),
                    After::Nothing => {}
                }
            }
            Ok((Fitted::Stopped, _)) => {}
            Err(e) => {
                self.ready(Ready::Failed, 0);
                self.link_step(LinkStep::None, "");
                self.report(Err(e));
            }
        }
    }

    fn copy_ready(&mut self, path: PathBuf, size: u64, after: After) {
        self.ready(Ready::Done, size);
        match after {
            After::Nothing => return,
            After::Upload => return self.upload(path, size),
            After::Copy => {}
        }
        // Tests have a folder of their own, and must leave the user's clipboard alone.
        let test = std::env::var_os("KEPT_DATA").is_some();
        match if test { Ok(()) } else { copy_file(&path) } {
            Ok(()) => {
                self.ui(|w| w.global::<Editor>().set_copied(true));
                self.tell(Notice::Copied, "");
                self.was_shared();
            }
            Err(e) => self.report(Err(e)),
        }
    }

    fn was_shared(&mut self) {
        // The clip remembers when it was last given to Discord.
        let discord = self.share.made.as_ref().filter(|m| m.0.kind == Kind::Discord);
        let Some(file) = discord.map(|m| m.0.file.clone()) else { return };
        self.saved.change(&file, |n| n.shared = Some(shell::now()));
        self.save_library();
        self.show_header();
    }

    /// "Today, 21:30".
    pub fn moment(&self, time: &str) -> String {
        match (names::day(time, &shell::now()), time.get(11..16)) {
            (day, Some(hour)) if !day.is_empty() => format!("{day}, {hour}"),
            _ => tr!("Unknown"),
        }
    }
}
