//! The files that an installer carries behind its own program.

use flate2::read::ZlibDecoder;
use flate2::{write::ZlibEncoder, Compression};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

const MAGIC: &[u8; 8] = b"KEPTPACK";
/// The list's length, the program's length, and the mark.
const END: u64 = 24;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    name: String,
    size: u64,
    at: u64,
    packed: u64,
}

pub struct Package {
    file: File,
    program: u64,
    entries: Vec<Entry>,
}

fn broken() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "the installer is damaged")
}

/// The program with these files behind it.
pub fn pack(program: &[u8], files: &[(&str, Vec<u8>)]) -> io::Result<Vec<u8>> {
    let mut out = program.to_vec();
    let mut entries = vec![];
    for (name, data) in files {
        let at = out.len() as u64;
        let mut z = ZlibEncoder::new(&mut out, Compression::best());
        z.write_all(data)?;
        z.finish()?;
        let packed = out.len() as u64 - at;
        entries.push(Entry { name: name.to_string(), size: data.len() as u64, at, packed });
    }
    let list = serde_json::to_vec(&entries)?;
    out.extend_from_slice(&list);
    out.extend_from_slice(&(list.len() as u64).to_le_bytes());
    out.extend_from_slice(&(program.len() as u64).to_le_bytes());
    out.extend_from_slice(MAGIC);
    Ok(out)
}

impl Package {
    /// None when the program carries nothing, as the one that removes Kept.
    pub fn open(path: &Path) -> io::Result<Option<Self>> {
        let mut file = File::open(path)?;
        let all = file.metadata()?.len();
        if all < END {
            return Ok(None);
        }
        let mut end = [0; END as usize];
        file.seek(SeekFrom::Start(all - END))?;
        file.read_exact(&mut end)?;
        let (numbers, magic) = end.split_at(16);
        if magic != MAGIC {
            return Ok(None);
        }
        let number = |at: usize| numbers[at..at + 8].try_into().map_or(0, u64::from_le_bytes);
        let (list, program) = (number(0), number(8));
        let start = (all - END).checked_sub(list).filter(|s| *s >= program).ok_or_else(broken)?;
        file.seek(SeekFrom::Start(start))?;
        let mut text = vec![0; list as usize];
        file.read_exact(&mut text)?;
        let entries: Vec<Entry> = serde_json::from_slice(&text).map_err(|_| broken())?;
        Ok(Some(Self { file, program, entries }))
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|e| &e.name[..])
    }

    /// Bytes of all the files once unpacked.
    pub fn size(&self) -> u64 {
        self.entries.iter().map(|e| e.size).sum()
    }

    /// The program alone.
    pub fn program(&mut self) -> io::Result<Vec<u8>> {
        let mut out = vec![];
        self.file.seek(SeekFrom::Start(0))?;
        (&mut self.file).take(self.program).read_to_end(&mut out)?;
        Ok(out)
    }

    /// Writes one file, telling how many bytes at a time. Fails if it did not arrive whole.
    pub fn unpack(&mut self, name: &str, to: &Path, mut done: impl FnMut(u64)) -> io::Result<()> {
        let e = self.entries.iter().find(|e| e.name == name).cloned().ok_or_else(broken)?;
        self.file.seek(SeekFrom::Start(e.at))?;
        let mut from = ZlibDecoder::new((&mut self.file).take(e.packed));
        let mut out = File::create(to)?;
        let mut piece = vec![0; 1 << 18];
        let mut size = 0;
        loop {
            // The end of the packed data carries a sum that is checked here.
            let n = from.read(&mut piece)?;
            if n == 0 {
                break;
            }
            out.write_all(&piece[..n])?;
            size += n as u64;
            done(n as u64);
        }
        out.sync_all()?;
        if size == e.size {
            Ok(())
        } else {
            Err(broken())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_come_out_as_they_went_in() {
        let d = tempfile::tempdir().unwrap();
        let exe = d.path().join("setup.exe");
        let big: Vec<u8> = (0..900_000u32).map(|n| (n % 251) as u8).collect();
        std::fs::write(&exe, pack(b"program", &[("a.exe", big.clone()), ("empty", vec![])]).unwrap())
            .unwrap();
        let mut p = Package::open(&exe).unwrap().unwrap();
        assert_eq!(p.names().collect::<Vec<_>>(), ["a.exe", "empty"]);
        assert_eq!(p.size(), 900_000);
        assert_eq!(p.program().unwrap(), b"program");
        let mut seen = 0;
        p.unpack("a.exe", &d.path().join("a"), |n| seen += n).unwrap();
        p.unpack("empty", &d.path().join("b"), |_| ()).unwrap();
        assert_eq!(std::fs::read(d.path().join("a")).unwrap(), big);
        assert_eq!(seen, 900_000);
        assert!(p.unpack("none", &d.path().join("c"), |_| ()).is_err());
    }

    #[test]
    fn a_bare_program_carries_nothing_and_damage_is_noticed() {
        let d = tempfile::tempdir().unwrap();
        let exe = d.path().join("setup.exe");
        for bare in [&b""[..], b"short", &[7; 500]] {
            std::fs::write(&exe, bare).unwrap();
            assert!(Package::open(&exe).unwrap().is_none());
        }
        let big: Vec<u8> = (0..9_000u32).map(|n| (n * n % 251) as u8).collect();
        let mut all = pack(b"program", &[("a", big)]).unwrap();
        all[40] ^= 0xff;
        std::fs::write(&exe, &all).unwrap();
        let mut p = Package::open(&exe).unwrap().unwrap();
        assert!(p.unpack("a", &d.path().join("a"), |_| ()).is_err());
        // A list that says it is longer than the file.
        let at = all.len() - 24;
        all[at..at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
        std::fs::write(&exe, &all).unwrap();
        assert!(Package::open(&exe).is_err());
    }
}
