//! Buffer files on disk. Each is deleted when nothing refers to it any more.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Debug)]
pub struct SpillFile {
    /// None for a file that is only read, and stays.
    path: Option<PathBuf>,
    file: Mutex<Option<File>>,
}

static NEXT: AtomicU64 = AtomicU64::new(0);

impl SpillFile {
    /// Writes the pieces one after another into a new file.
    pub fn create(dir: &Path, pieces: &[Arc<[u8]>]) -> io::Result<Self> {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("kept-{}-{}.seg", std::process::id(), n));
        let file = File::options().create_new(true).read(true).write(true).open(&path)?;
        // Built before writing, so a failed write still removes the file.
        let spill = Self { path: Some(path), file: Mutex::new(Some(file)) };
        {
            let guard = spill.file.lock().unwrap();
            let mut out = io::BufWriter::with_capacity(1 << 20, guard.as_ref().unwrap());
            for p in pieces {
                out.write_all(p)?;
            }
            out.flush()?;
        }
        Ok(spill)
    }

    /// Reads from a file that belongs to someone else.
    pub fn borrow(path: &Path) -> io::Result<Self> {
        Ok(Self { path: None, file: Mutex::new(Some(File::open(path)?)) })
    }

    pub fn read(&self, offset: u64, len: usize) -> io::Result<Arc<[u8]>> {
        let guard = self.file.lock().unwrap();
        let mut file = guard.as_ref().ok_or(io::ErrorKind::NotFound)?;
        file.seek(SeekFrom::Start(offset))?;
        let mut data = vec![0; len];
        file.read_exact(&mut data)?;
        Ok(data.into())
    }
}

impl Drop for SpillFile {
    fn drop(&mut self) {
        // Windows will not delete an open file.
        if let Ok(mut f) = self.file.lock() {
            f.take();
        }
        if let Some(p) = &self.path {
            let _ = fs::remove_file(p);
        }
    }
}

/// Removes files left by a recorder that crashed. A file that is still open
/// elsewhere belongs to a live recorder, and `in_use` says which process ids those are.
pub fn remove_leftovers(dir: &Path, in_use: impl Fn(u32) -> bool) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let pid = name
            .strip_prefix("kept-")
            .and_then(|n| n.strip_suffix(".seg"))
            .and_then(|n| n.split_once('-'))
            .and_then(|(pid, _)| pid.parse::<u32>().ok());
        if let Some(pid) = pid {
            if !in_use(pid) {
                let _ = fs::remove_file(&path);
            }
        }
    }
    Ok(())
}
