//! The window that removes Kept.

use crate::picture::{bytes, keep_drawing, language};
use crate::scene::{Mood, Scene};
use crate::RemoveWindow;
use kept_core::belongings::{self, Belongings};
use kept_core::settings::Settings;
use kept_platform::shell;
use kept_setup::install::Places;
use kept_setup::remove::{remove, to_bin, Also};
use slint::ComponentHandle;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const REPORT: &str = "https://github.com/trykept/kept/issues/new/choose";

pub fn run(places: Places) -> Result<(), Box<dyn std::error::Error>> {
    // Its own folder goes away, and could not while this program works in it.
    let _ = std::env::set_current_dir(std::env::temp_dir());
    let settings = Settings::load(&places.paths.settings).map_or_else(|_| Settings::default(), |(s, _)| s);
    let clips = Some(settings.clip_dir).filter(|d| *d != PathBuf::new());
    let clips = clips.unwrap_or_else(|| places.paths.clips.clone());
    let w = RemoveWindow::new()?;
    language(shell::language(&settings.language));
    w.set_folder(clips.display().to_string().into());

    let found = Arc::new(Mutex::new(Belongings::default()));
    std::thread::spawn({
        let (found, clips, w) = (found.clone(), clips.clone(), w.as_weak());
        move || {
            let all = belongings::find(&clips);
            let (videos, pictures) = (all.clips.len() as i32, all.screenshots.len() as i32);
            let size = bytes(all.size);
            if let Ok(mut f) = found.lock() {
                *f = all;
            }
            let _ = w.upgrade_in_event_loop(move |w| {
                w.set_clips(videos);
                w.set_screenshots(pictures);
                w.set_size(size.into());
                w.set_counted(true);
            });
        }
    });

    w.on_report(|| shell::open(Path::new(REPORT)));
    w.on_open_folder(move || shell::open(&clips));
    w.on_leave(|| {
        let _ = slint::quit_event_loop();
    });
    let weak = w.as_weak();
    w.on_minimize(move || {
        if let Some(w) = weak.upgrade() {
            w.window().set_minimized(true);
        }
    });
    let weak = w.as_weak();
    w.window().on_close_requested(move || {
        let busy = |w: RemoveWindow| w.get_step() == 2 && !w.get_ready() && w.get_problem().is_empty();
        if weak.upgrade().is_some_and(busy) {
            slint::CloseRequestResponse::KeepWindowShown
        } else {
            slint::CloseRequestResponse::HideWindow
        }
    });
    let (places, weak) = (Arc::new(places), w.as_weak());
    w.on_remove(move || {
        let Some(w) = weak.upgrade() else { return };
        w.set_problem("".into());
        w.set_job(0);
        w.set_step(2);
        let also = Also { clips: w.get_delete_clips(), data: w.get_delete_data() };
        let (places, found, w) = (places.clone(), found.clone(), w.as_weak());
        std::thread::spawn(move || {
            let mut job = 0;
            let clips = found.lock().map(|f| f.clone()).unwrap_or_default();
            let result = remove(&places, also, &clips, to_bin, |f| {
                let now = if f < 0.1 {
                    0
                } else if f < 0.9 {
                    1
                } else {
                    2
                };
                if now != job {
                    job = now;
                    let _ = w.upgrade_in_event_loop(move |w| w.set_job(now));
                    // Long enough to be read.
                    std::thread::sleep(Duration::from_millis(450));
                }
            });
            let _ = w.upgrade_in_event_loop(move |w| match result {
                Ok(left) if left.programs => w.set_problem(
                    kept_core::tr!("Windows does not let go of Kept's files. Restart the PC and try again.")
                        .into(),
                ),
                Ok(left) => {
                    w.set_left(left.clips as i32);
                    w.set_ready(true);
                }
                Err(e) => w.set_problem(e.into()),
            });
        });
    });

    let _pictures = keep_drawing(&w, |_| Some((Scene::Rain, Mood::default())), |w, p| w.set_scene(p));
    w.run()?;
    Ok(())
}
