//! One open clip: playing, choosing what is heard, trimming, saving and sharing.

use crate::app::{later, to_quality, with, App};
use crate::thumbs::{pixels, Pixels};
use crate::*;
use kept_core::buffer::ClipData;
use kept_core::{mp4, naming, Micros, SourceInfo, SourceKind};
use kept_library::catalog::Notes;
use kept_library::choices::{recorded, BuiltIn, Saved, Sound as Heard};
use kept_library::edit::{self, Smaller};
use kept_library::names;
use kept_library::reading::{wait_for, Reading};
use kept_platform::{shell, Pictures, PlatformError, Player};
use slint::{
    ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode, VecModel,
};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const WAVE: (u32, u32) = (600, 40);
/// Pictures along the clip, and the largest size of each.
const FILM: (Micros, (u32, u32)) = (12, (160, 90));
/// The largest picture played. Larger ones cost more than they show in this window.
const LARGEST: (u32, u32) = (1280, 720);

static OPENED: AtomicU64 = AtomicU64::new(0);

type Part = (Micros, Micros);

pub struct Edit {
    /// Tells work for this clip apart from work for one opened before.
    id: u64,
    path: PathBuf,
    file: String,
    length: Micros,
    /// "1080p, 60 fps".
    quality: String,
    /// Moments where a picture can start.
    keys: Vec<Micros>,
    apps: Vec<SourceInfo>,
    sounds: Vec<Heard>,
    solo: Vec<bool>,
    part: Part,
    /// What the file and the notes hold now.
    saved: (Vec<Heard>, Part),
    rows: Rc<VecModel<Sound>>,
    builtin: Vec<BuiltIn>,
    /// None while the file is being replaced.
    player: Option<Player>,
    /// Stops the waveforms when the clip closes.
    closed: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    busy: bool,
    leave_after: bool,
    clock: Timer,
}

impl Edit {
    pub fn file(&self) -> &str {
        &self.file
    }

    /// The file, what is heard, and the part when it is not all of it.
    pub fn state(&self) -> (String, Vec<Heard>, Option<Part>) {
        (self.file.clone(), self.sounds.clone(), (self.part != (0, self.length)).then_some(self.part))
    }
}

impl Drop for Edit {
    fn drop(&mut self) {
        self.closed.store(true, Relaxed);
        self.stop.store(true, Relaxed);
    }
}

/// Windows may handle other messages during this, so it must not run on the window's thread.
pub fn show_in_folder(path: PathBuf) {
    std::thread::spawn(move || {
        let result = shell::show_in_folder(&path);
        later(move |a| a.report(result));
    });
}

fn os(e: std::io::Error) -> PlatformError {
    PlatformError::Os(e.to_string())
}

fn seconds(t: Micros) -> f32 {
    t as f32 / 1e6
}

fn micros(s: f32) -> Micros {
    (f64::from(s) * 1e6) as Micros
}

pub fn connect(window: &Main) {
    let e = window.global::<Editor>();
    e.on_back(|| with(App::back));
    e.on_save_new(|| with(App::save_new));
    e.on_save_picture(|| with(App::save_picture));
    e.on_play(|| with(App::play));
    e.on_seek(|s| with(|a| a.seek(micros(s))));
    e.on_trimmed(|| with(App::trimmed));
    e.on_renamed(|t| with(|a| a.rename(&t)));
    e.on_toggle(|n| with(|a| a.sound(n, |s| s.on = !s.on)));
    e.on_volume(|n, v| with(|a| a.sound(n, |s| s.volume = v.max(0) as u32)));
    e.on_solo(|n| {
        with(|a| {
            if let Some(s) = a.edit.as_mut().and_then(|e| e.solo.get_mut(n as usize)) {
                *s = !*s;
            }
            a.show_sounds();
        })
    });
    e.on_choose(|n| with(|a| a.choose(n as usize)));
    e.on_forget(|n| {
        with(|a| {
            let Some(first) = a.edit.as_ref().map(|e| e.builtin.len()) else { return };
            if (first..first + a.saved.saved.len()).contains(&(n as usize)) {
                a.saved.saved.remove(n as usize - first);
                a.save_library();
                a.show_sounds();
            }
        })
    });
    e.on_flip_favorite(|| {
        with(|a| {
            if let Some(file) = a.edit.as_ref().map(|e| e.file.clone()) {
                a.flip_favorite(&file);
                a.show_header();
            }
        })
    });
    e.on_show_file(|| {
        with(|a| {
            if let Some(e) = &a.edit {
                show_in_folder(e.path.clone());
            }
        })
    });
    e.on_save(|| with(App::save));
    e.on_export(|| with(App::export));
    e.on_stop(|| with(|a| a.edit.iter().for_each(|e| e.stop.store(true, Relaxed))));
    window.on_make_smaller(|p| with(|a| a.shrink(p)));
    window.on_delete(|| with(App::delete));
    window.on_leave(|save| {
        with(|a| {
            if save {
                a.edit.iter_mut().for_each(|e| e.leave_after = true);
                a.save();
            } else {
                a.close();
            }
        })
    });
    window.on_name_choice(|name| {
        with(|a| {
            let Some(e) = &a.edit else { return };
            if !name.trim().is_empty() {
                let new = Saved::new(name.trim(), &e.apps, &e.sounds);
                a.saved.saved.retain(|s| s.name != new.name);
                a.saved.saved.push(new);
                a.save_library();
                a.show_sounds();
            }
        })
    });
}

/// Draws a waveform. The window gives it its color.
fn draw(peaks: &[f32]) -> SharedPixelBuffer<Rgba8Pixel> {
    let mut b = SharedPixelBuffer::<Rgba8Pixel>::new(WAVE.0, WAVE.1);
    let middle = WAVE.1 as f32 / 2.0;
    let row = WAVE.0 as usize;
    for (n, p) in b.make_mut_slice().iter_mut().enumerate() {
        // Quiet sounds are easier to see this way.
        let tall = peaks.get(n % row / 3).map_or(0.0, |v| v.min(1.0).sqrt() * middle);
        let away = ((n / row) as f32 + 0.5 - middle).abs();
        let shown = n % row % 3 != 2 && away < tall;
        *p = Rgba8Pixel { r: 255, g: 255, b: 255, a: if shown { 255 } else { 0 } };
    }
    b
}

/// Hands pictures to the window, and skips those it has no time for.
fn screen(id: u64) -> impl FnMut(kept_platform::Picture) + Send {
    let next: Arc<Mutex<Option<Pixels>>> = Arc::default();
    move |p| {
        let new = pixels(&p);
        let waiting = next.lock().map(|mut n| n.replace(new).is_some()).unwrap_or(true);
        if !waiting {
            let next = next.clone();
            later(move |a| {
                let picture = next.lock().ok().and_then(|mut n| n.take());
                if let (Some(p), true) = (picture, a.is_open(id)) {
                    a.ui(|w| w.global::<Editor>().set_picture(Image::from_rgb8(p)));
                }
            });
        }
    }
}

impl App {
    fn is_open(&self, id: u64) -> bool {
        self.edit.as_ref().is_some_and(|e| e.id == id)
    }

    pub fn open(&mut self, file: &str) {
        let Some((path, game)) = self.clip(file).map(|c| (c.path.clone(), c.game.clone())) else { return };
        let clip = match mp4::open_clip(&path) {
            Ok(c) => c,
            Err(e) => return self.tell(Notice::CannotOpen, &e.to_string()),
        };
        let id = OPENED.fetch_add(1, Relaxed);
        let apps = edit::apps(&clip);
        let notes = self.saved.notes(file);
        let length = clip.end - clip.start;
        let sounds = notes.sounds.filter(|s| s.len() == apps.len()).unwrap_or_else(|| recorded(&apps));
        let whole = (0, length);
        let part = notes.part.filter(|p| 0 <= p.0 && p.0 < p.1 && p.1 <= length).unwrap_or(whole);
        let keys = clip.video.iter().filter(|p| p.keyframe).map(|p| p.pts - clip.start).collect();
        let rows = Rc::new(VecModel::default());
        for a in &apps {
            rows.push(Sound {
                icon: self.icon(a.exe.as_deref(), ""),
                // The file may hold only the name of the game's program.
                name: if a.kind == SourceKind::Game && !game.is_empty() {
                    game.as_str().into()
                } else {
                    names::app(&a.name).into()
                },
                source: match a.kind {
                    SourceKind::Game => Source::Game,
                    SourceKind::VoiceChat => Source::Voice,
                    SourceKind::Microphone => Source::Microphone,
                    SourceKind::OtherApps => Source::Others,
                    SourceKind::AllSystem => Source::System,
                    _ => Source::App,
                },
                ..Default::default()
            });
        }
        let closed = Arc::new(AtomicBool::new(false));
        waves(id, clip.clone(), closed.clone());
        film(id, path.clone(), length, closed.clone());
        let f = &clip.video_format;
        let quality = format!("{}p, {} fps", f.width.min(f.height), f.fps);
        let thumb = self.picture(file).unwrap_or_default();
        self.edit = Some(Edit {
            id,
            file: file.into(),
            quality,
            length,
            keys,
            solo: vec![false; apps.len()],
            builtin: BuiltIn::useful(&apps),
            saved: (sounds.clone(), part),
            part,
            sounds,
            apps,
            rows: rows.clone(),
            player: None,
            closed,
            stop: Arc::default(),
            busy: false,
            leave_after: false,
            clock: Timer::default(),
            path,
        });
        self.ui(|w| {
            let e = w.global::<Editor>();
            e.set_sounds(ModelRc::from(rows));
            e.set_picture(Image::default());
            e.set_thumb(thumb);
            e.set_film(ModelRc::new(VecModel::<Image>::default()));
            e.set_sharing(false);
            e.set_place(Place::Discord);
            e.set_length(seconds(length));
            e.set_from(seconds(part.0));
            e.set_to(seconds(part.1));
            e.set_position(seconds(part.0));
            e.set_playing(false);
            e.set_work(Work::None);
            w.set_notice(Notice::None);
            w.set_editing(true);
        });
        self.forget_link();
        self.show_links();
        self.start_player(clip, part.0);
        self.show_header();
        self.show_sounds();
    }

    fn start_player(&mut self, clip: ClipData, at: Micros) {
        let Some(e) = &mut self.edit else { return };
        match Player::open(&e.path, clip, LARGEST, screen(e.id)) {
            Ok(p) => {
                p.seek(at);
                e.player = Some(p);
            }
            Err(e) => self.tell(Notice::CannotOpen, &e.to_string()),
        }
        self.set_gains();
    }

    /// After the file was replaced, or the work was stopped.
    fn reopen(&mut self) {
        let Some(path) = self.edit.as_ref().map(|e| e.path.clone()) else { return };
        let at = self.edit.as_ref().map_or(0, |e| e.part.0);
        match mp4::open_clip(&path) {
            Ok(c) => self.start_player(c, at),
            Err(e) => {
                self.close();
                self.tell(Notice::CannotOpen, &e.to_string());
            }
        }
        self.ui(|w| w.global::<Editor>().set_position(seconds(at)));
    }

    pub fn show_header(&self) {
        let Some(e) = &self.edit else { return };
        let Some(c) = self.clip(&e.file) else { return };
        let notes = self.saved.notes(&e.file);
        let day = names::day(&c.time, &shell::now());
        // "Today" stands in the middle of a line there, and the name of a month is a name.
        let day = if day.contains(|c: char| c.is_ascii_digit()) { day } else { day.to_lowercase() };
        self.ui(|w| {
            let ed = w.global::<Editor>();
            ed.set_title(self.title(c).into());
            ed.set_favorite(notes.favorite);
            ed.set_game(c.game.as_str().into());
            ed.set_day(day.into());
            ed.set_recorded(self.moment(&c.time).into());
            ed.set_quality(e.quality.as_str().into());
            ed.set_size(names::size(c.size).into());
            ed.set_shared(notes.shared.map(|t| self.moment(&t)).unwrap_or_default().into());
        });
    }

    fn set_gains(&self) {
        let Some(e) = &self.edit else { return };
        let Some(p) = &e.player else { return };
        let any = e.solo.contains(&true);
        for (n, (s, solo)) in e.sounds.iter().zip(&e.solo).enumerate() {
            p.set_gain(n, if any && !solo { 0.0 } else { s.gain() });
        }
    }

    fn show_sounds(&mut self) {
        self.set_gains();
        let Some(e) = &self.edit else { return };
        for (n, (s, solo)) in e.sounds.iter().zip(&e.solo).enumerate() {
            if let Some(mut r) = e.rows.row_data(n) {
                (r.on, r.volume, r.solo) = (s.on, s.volume as i32, *solo);
                e.rows.set_row_data(n, r);
            }
        }
        let builtin = e.builtin.iter().map(|b| {
            let kind = match b {
                BuiltIn::Recorded => ChoiceKind::Recorded,
                BuiltIn::Game => ChoiceKind::Game,
                BuiltIn::GameAndChat => ChoiceKind::GameAndChat,
                BuiltIn::Everything => ChoiceKind::Everything,
            };
            Choice { kind, name: "".into(), chosen: b.apply(&e.apps) == e.sounds }
        });
        let own = self.saved.saved.iter().map(|s| {
            let chosen = s.apply(&e.apps) == e.sounds;
            Choice { kind: ChoiceKind::Saved, name: s.name.as_str().into(), chosen }
        });
        let choices: Vec<Choice> = builtin.chain(own).collect();
        let changed = e.saved != (e.sounds.clone(), e.part);
        self.ui(|w| {
            let ed = w.global::<Editor>();
            ed.set_choices(ModelRc::new(VecModel::from(choices)));
            ed.set_any_solo(e.solo.contains(&true));
            ed.set_changed(changed);
        });
        self.share_again();
    }

    fn sound(&mut self, n: i32, change: impl FnOnce(&mut Heard)) {
        if let Some(s) = self.edit.as_mut().and_then(|e| e.sounds.get_mut(n as usize)) {
            change(s);
        }
        self.show_sounds();
    }

    fn choose(&mut self, n: usize) {
        let Some(e) = &mut self.edit else { return };
        if let Some(b) = e.builtin.get(n) {
            e.sounds = b.apply(&e.apps);
        } else if let Some(s) = self.saved.saved.get(n - e.builtin.len()) {
            e.sounds = s.apply(&e.apps);
        }
        e.solo.fill(false);
        self.show_sounds();
    }

    fn play(&mut self) {
        let Some(e) = &mut self.edit else { return };
        let Some(p) = &e.player else { return };
        if p.is_playing() {
            p.pause();
        } else {
            let at = p.position();
            if at < e.part.0 || at >= e.part.1 - 50_000 {
                p.seek(e.part.0);
            }
            p.play();
            e.clock.start(TimerMode::Repeated, Duration::from_millis(33), || with(App::tick));
        }
        self.tick();
    }

    /// Moves the line along while the clip plays.
    pub fn pause(&mut self) {
        self.edit.iter().filter_map(|e| e.player.as_ref()).for_each(Player::pause);
        self.tick();
    }

    fn tick(&mut self) {
        let Some(e) = &self.edit else { return };
        let Some(p) = &e.player else { return e.clock.stop() };
        let at = p.position();
        if p.is_playing() && at >= e.part.1 && e.part.1 < e.length {
            p.pause();
        }
        let playing = p.is_playing();
        if !playing {
            e.clock.stop();
        }
        self.ui(|w| {
            let ed = w.global::<Editor>();
            ed.set_position(seconds(at));
            ed.set_playing(playing);
        });
    }

    fn seek(&mut self, to: Micros) {
        if let Some(p) = self.edit.as_ref().and_then(|e| e.player.as_ref()) {
            p.seek(to);
            let at = p.position();
            self.ui(|w| w.global::<Editor>().set_position(seconds(at)));
        }
    }

    /// A part can only start at a whole picture, so the mark moves to where it really starts.
    fn trimmed(&mut self) {
        let Some(e) = &mut self.edit else { return };
        let (mut from, mut to) = (0.0, 0.0);
        if let Some(w) = self.window.upgrade() {
            let ed = w.global::<Editor>();
            (from, to) = (ed.get_from(), ed.get_to());
        }
        let wanted = micros(from) + 1_000;
        let from = e.keys.iter().copied().take_while(|k| *k <= wanted).last().unwrap_or(0);
        // The mark's place on screen is not exact enough to reach the very end.
        let to = if micros(to) > e.length - 20_000 { e.length } else { micros(to) };
        e.part = (from, to);
        self.ui(|w| {
            let ed = w.global::<Editor>();
            ed.set_from(seconds(from));
            ed.set_to(seconds(to));
        });
        self.show_sounds();
    }

    fn rename(&mut self, title: &str) {
        let Some(e) = &self.edit else { return };
        let file = e.file.clone();
        if !self.set_title(&file, title) {
            return;
        }
        self.save_library();
        self.show_header();
        self.list();
    }

    /// Closes the window, unless there is something to save first.
    pub fn quit(&mut self) {
        self.leave_settings();
        self.back();
        if self.edit.is_none() {
            let _ = slint::quit_event_loop();
        } else {
            self.quitting = true;
        }
    }

    pub fn back(&mut self) {
        self.quitting = false;
        if self.edit.as_ref().is_some_and(|e| e.busy) {
            return;
        }
        let Some(e) = &self.edit else { return };
        if e.saved == (e.sounds.clone(), e.part) {
            self.close();
        } else {
            e.player.iter().for_each(Player::pause);
            self.tick();
            self.ui(|w| w.set_box(Ask::Leave));
        }
    }

    fn close(&mut self) {
        if self.quitting {
            let _ = slint::quit_event_loop();
        }
        self.share(false);
        self.edit = None;
        self.ui(|w| {
            w.set_editing(false);
            let e = w.global::<Editor>();
            e.set_picture(Image::default());
            e.set_film(ModelRc::default());
        });
        self.list();
    }

    /// Does slow work on its own thread. `done` runs on the window's thread, if the clip is
    /// still open.
    fn work<T: Send + 'static>(
        &mut self,
        kind: Work,
        job: impl FnOnce(&mut dyn FnMut(f32) -> bool) -> Result<T, PlatformError> + Send + 'static,
        done: impl FnOnce(&mut App, Result<T, PlatformError>) + Send + 'static,
    ) {
        let Some(e) = &mut self.edit else { return };
        if e.busy {
            return;
        }
        e.busy = true;
        e.stop = Arc::default();
        e.player.iter().for_each(Player::pause);
        let (id, stop) = (e.id, e.stop.clone());
        self.tick();
        self.ui(|w| {
            let ed = w.global::<Editor>();
            ed.set_progress(0.0);
            ed.set_work(kind);
            w.set_notice(Notice::None);
        });
        std::thread::spawn(move || {
            let mut shown = 0.0;
            let result = job(&mut |p| {
                if p - shown > 0.01 {
                    shown = p;
                    later(move |a| a.ui(|w| w.global::<Editor>().set_progress(p)));
                }
                !stop.load(Relaxed)
            });
            later(move |a| {
                if a.is_open(id) {
                    a.edit.iter_mut().for_each(|e| e.busy = false);
                    a.ui(|w| w.global::<Editor>().set_work(Work::None));
                    done(a, result);
                }
            });
        });
    }

    /// Writes the chosen sounds into the clip. Every app stays in it, so this can be undone.
    fn save(&mut self) {
        let Some(e) = &mut self.edit else { return };
        if e.busy {
            return;
        }
        if e.sounds == e.saved.0 {
            return self.saved_now();
        }
        // Windows cannot replace a file that is being played.
        e.player = None;
        let (path, sounds, file) = (e.path.clone(), e.sounds.clone(), e.file.clone());
        self.let_go(&file, false);
        let job = move |progress: &mut dyn FnMut(f32) -> bool| {
            let mut clip = mp4::open_clip(&path).map_err(os)?;
            let Some(mix) = edit::remix(&clip, &sounds, &mut *progress)? else { return Ok(false) };
            clip.tracks[0] = mix;
            if !wait_for(&path, || progress(1.0)) {
                return Ok(false);
            }
            mp4::replace_clip(&clip, &path).map_err(os)?;
            Ok(true)
        };
        self.work(Work::Saving, job, |a, result| match result {
            Ok(true) => {
                a.refresh();
                a.saved_now();
                if a.edit.is_some() {
                    a.reopen();
                }
            }
            other => {
                a.edit.iter_mut().for_each(|e| e.leave_after = false);
                a.reopen();
                a.report(other.map(|_| ()));
            }
        });
    }

    fn saved_now(&mut self) {
        let Some(e) = &mut self.edit else { return };
        e.saved = (e.sounds.clone(), e.part);
        let (file, leave) = (e.file.clone(), e.leave_after);
        let sounds = (e.sounds != recorded(&e.apps)).then(|| e.sounds.clone());
        let part = (e.part != (0, e.length)).then_some(e.part);
        self.saved.change(&file, |n| (n.sounds, n.part) = (sounds, part));
        self.save_library();
        self.show_header();
        self.show_sounds();
        if leave {
            self.close();
        }
        self.tell(Notice::Saved, "");
    }

    fn export(&mut self) {
        let Some(e) = &self.edit else { return };
        let Some(c) = self.clip(&e.file) else { return };
        let title = match &self.saved.notes(&e.file).title {
            Some(t) => t.clone(),
            None => Path::new(&c.file).file_stem().unwrap_or_default().to_string_lossy().into_owned(),
        };
        let (path, sounds, part) = (e.path.clone(), e.sounds.clone(), e.part);
        let part = (part != (0, e.length)).then_some(part);
        let dir = self.dir.join("Exports");
        let job = move |progress: &mut dyn FnMut(f32) -> bool| {
            let clip = mp4::open_clip(&path).map_err(os)?;
            let Some(mix) = edit::remix(&clip, &sounds, progress)? else { return Ok(None) };
            std::fs::create_dir_all(&dir).map_err(os)?;
            let to = dir.join(names::export(&title, |n| dir.join(n).exists()));
            mp4::save_clip(&edit::for_sharing(clip, mix, part), &to).map_err(os)?;
            Ok(Some(to))
        };
        self.work(Work::Exporting, job, |a, result| match result {
            Ok(Some(to)) => {
                a.exported = to;
                a.tell(Notice::Exported, "");
            }
            other => a.report(other.map(|_| ())),
        });
    }

    /// Keeps the chosen part and sounds as another clip, and leaves this one as it is.
    fn save_new(&mut self) {
        let Some(e) = &self.edit else { return };
        let (file, sounds, part) = e.state();
        let (path, dir, title) = (e.path.clone(), self.dir.clone(), self.saved.notes(&file).title);
        let name = names::beside(&file, |n| dir.join(n).exists());
        let job = move |progress: &mut dyn FnMut(f32) -> bool| {
            let clip = mp4::open_clip(&path).map_err(os)?;
            let Some(mix) = edit::remix(&clip, &sounds, progress)? else { return Ok(None) };
            mp4::save_clip(&edit::as_new(clip, mix, part), &dir.join(&name)).map_err(os)?;
            Ok(Some((name, sounds)))
        };
        self.work(Work::Cutting, job, move |a, result| match result {
            Ok(Some((name, sounds))) => {
                let usual = a.edit.as_ref().is_some_and(|e| sounds == recorded(&e.apps));
                let sounds = (!usual).then_some(sounds);
                a.saved.start(&name, Notes { title, sounds, ..Default::default() });
                a.save_library();
                a.refresh();
                a.tell(Notice::NewClip, "");
            }
            other => a.report(other.map(|_| ())),
        });
    }

    /// Saves the picture on screen, in the clip's full size.
    fn save_picture(&mut self) {
        let Some(e) = &self.edit else { return };
        let Some(at) = e.player.as_ref().map(Player::position) else { return };
        let Some(game) = self.clip(&e.file).map(|c| c.game.clone()) else { return };
        let (path, dir) = (e.path.clone(), self.dir.join("Screenshots"));
        let reading = Reading::of(&path);
        std::thread::spawn(move || {
            let _reading = reading;
            let save = || {
                let mut p = Pictures::open(&path, (u32::MAX, u32::MAX), false)?;
                p.seek(at)?;
                // Past the last picture there is none, so the last second will do.
                let mut picture = p.next(at)?;
                if picture.is_none() {
                    p.seek(at - 1_000_000)?;
                    picture = p.next(at - 100_000)?;
                }
                let picture = picture.ok_or_else(|| PlatformError::Os("no picture here".into()))?;
                std::fs::create_dir_all(&dir).map_err(os)?;
                let time = shell::now().replace(':', "-");
                let to = dir.join(naming::file_name(&game, &time, "png", |n| dir.join(n).exists()));
                kept_platform::save_picture(&to, &picture)?;
                Ok(to)
            };
            let result: Result<PathBuf, PlatformError> = save();
            later(move |a| match result {
                Ok(to) => {
                    a.exported = to;
                    a.tell(Notice::Picture, "");
                }
                Err(e) => a.report(Err(e)),
            });
        });
    }

    fn shrink(&mut self, preset: Preset) {
        let Some(e) = &mut self.edit else { return };
        if e.busy {
            return;
        }
        e.player = None;
        let (path, file) = (e.path.clone(), e.file.clone());
        self.let_go(&file, false);
        let job = move |progress: &mut dyn FnMut(f32) -> bool| {
            if !wait_for(&path, || progress(0.0)) {
                return Ok(Smaller::Stopped);
            }
            edit::make_smaller(&path, to_quality(preset), shell::recycle, progress)
        };
        self.work(Work::Shrinking, job, |a, result| {
            a.refresh();
            a.reopen();
            a.show_header();
            match result {
                Ok(Smaller::Done(old, new)) => {
                    a.tell(Notice::Smaller, &format!("{} → {}", names::size(old), names::size(new)));
                }
                Ok(Smaller::NoGain) => a.tell(Notice::NoGain, ""),
                other => a.report(other.map(|_| ())),
            }
        });
    }

    fn delete(&mut self) {
        let Some(e) = &mut self.edit else { return };
        if e.busy {
            return;
        }
        // The waveforms read the file too.
        e.closed.store(true, Relaxed);
        e.player = None;
        let (path, file) = (e.path.clone(), e.file.clone());
        e.busy = true;
        self.let_go(&file, true);
        std::thread::spawn(move || {
            wait_for(&path, || true);
            let result = shell::recycle(&path);
            later(move |a| match result {
                Ok(()) => {
                    // The notes stay, in case the clip comes back from the bin.
                    a.close();
                    a.refresh();
                    a.tell(Notice::Deleted, "");
                }
                Err(e) => {
                    a.edit.iter_mut().for_each(|e| e.busy = false);
                    a.reopen();
                    a.report(Err(e));
                }
            });
        });
    }
}

/// Takes pictures along the clip, one after another for the same reason.
fn film(id: u64, path: PathBuf, length: Micros, closed: Arc<AtomicBool>) {
    let reading = Reading::of(&path);
    std::thread::spawn(move || {
        // Closes the file before it says so.
        let _reading = reading;
        let Ok(mut p) = Pictures::open(&path, FILM.1, false) else { return };
        for n in 0..FILM.0 {
            let found = p.seek(length * (2 * n + 1) / (2 * FILM.0)).and_then(|_| p.next(0));
            let Ok(Some(found)) = found else { return };
            if closed.load(Relaxed) {
                return;
            }
            let picture = pixels(&found);
            later(move |a| {
                if a.is_open(id) {
                    a.ui(|w| {
                        let film = w.global::<Editor>().get_film();
                        if let Some(film) = film.as_any().downcast_ref::<VecModel<Image>>() {
                            film.push(Image::from_rgb8(picture));
                        }
                    });
                }
            });
        }
    });
}

/// Draws every app's waveform, one after another, so the processor stays quiet.
fn waves(id: u64, clip: ClipData, closed: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        for n in 1..clip.tracks.len() {
            let found = edit::peaks(&clip, n, WAVE.0 as usize / 3, || !closed.load(Relaxed));
            let Ok(Some(p)) = found else { return };
            let picture = draw(&p);
            later(move |a| {
                let Some(e) = a.edit.as_ref().filter(|e| e.id == id) else { return };
                if let Some(mut r) = e.rows.row_data(n - 1) {
                    r.wave = Image::from_rgba8(picture);
                    e.rows.set_row_data(n - 1, r);
                }
            });
        }
    });
}
