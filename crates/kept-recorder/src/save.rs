//! Writes clips on their own thread, so recording never waits for the disk.

use crate::session::SaveResult;
use kept_core::buffer::ClipData;
use kept_core::tr;
use kept_core::{mp4, naming};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::thread::JoinHandle;

pub struct Job {
    pub clip: ClipData,
    pub game: String,
    pub local_time: String,
    pub reply: Sender<SaveResult>,
}

pub struct Saver {
    jobs: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
}

impl Saver {
    pub fn start(dir: PathBuf) -> std::io::Result<Self> {
        let (tx, rx) = channel::<Job>();
        let thread = std::thread::Builder::new().name("save".into()).spawn(move || {
            for job in rx {
                let result = match write(&dir, &job) {
                    Ok(path) => SaveResult::Saved(path),
                    Err(e) => SaveResult::Failed(tr!(
                        "The clip could not be saved: {e}",
                        "No se pudo guardar el clip: {e}"
                    )),
                };
                let _ = job.reply.send(result);
            }
        })?;
        Ok(Self { jobs: Some(tx), thread: Some(thread) })
    }

    pub fn save(&self, job: Job) {
        if let Some(tx) = &self.jobs {
            let _ = tx.send(job);
        }
    }

    /// Waits for every clip still being written.
    pub fn finish(&mut self) {
        self.jobs = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Saver {
    fn drop(&mut self) {
        self.finish();
    }
}

fn write(dir: &Path, job: &Job) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    // A long recording may be using the name already, for a file that is not finished.
    let taken = |name: &str| dir.join(name).exists() || dir.join(format!("{name}.partial")).exists();
    let path = dir.join(naming::clip_file_name(&job.game, &job.local_time, taken));
    mp4::save_clip(&job.clip, &path)?;
    Ok(path)
}
