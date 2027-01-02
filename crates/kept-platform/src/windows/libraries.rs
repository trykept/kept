//! Finds the folders where game stores install games, and what the games are called.

use kept_core::games::{plain_name, steam_game, steam_libraries};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use windows::core::{HSTRING, PWSTR};
use windows::Win32::Storage::FileSystem::GetLogicalDrives;
use windows::Win32::System::Registry::*;

/// Each holds one folder per game.
const USUAL: &[&str] = &[
    "Epic Games",
    "Riot Games",
    "GOG Games",
    "EA Games",
    "Program Files/Epic Games",
    "Program Files/EA Games",
    "Program Files (x86)/GOG Galaxy/Games",
    "Program Files (x86)/Ubisoft/Ubisoft Game Launcher/games",
    "XboxGames",
    "SteamLibrary/steamapps/common",
];

pub fn find() -> Vec<PathBuf> {
    let drives = unsafe { GetLogicalDrives() };
    let mut all = usual((b'A'..=b'Z').filter(|d| drives >> (d - b'A') & 1 == 1));
    if let Some(steam) = steam_folder() {
        let mut steam_all = vec![steam.clone()];
        if let Ok(text) = std::fs::read_to_string(steam.join("steamapps/libraryfolders.vdf")) {
            steam_all.extend(steam_libraries(&text));
        }
        all.extend(steam_all.iter().map(|l| l.join("steamapps").join("common")));
    }
    all
}

fn usual(drives: impl Iterator<Item = u8>) -> Vec<PathBuf> {
    let on = |d: u8| USUAL.iter().map(move |u| Path::new(&format!("{}:/", char::from(d))).join(u));
    drives.flat_map(on).collect()
}

fn steam_folder() -> Option<PathBuf> {
    read_from(HKEY_CURRENT_USER, "Software\\Valve\\Steam", "SteamPath").map(PathBuf::from)
}

/// The programs that Windows itself has seen as games, for its Game Mode.
pub fn windows_games() -> Vec<String> {
    let all = children(HKEY_CURRENT_USER, "System\\GameConfigStore\\Children");
    let path = |key: &String| read_from(HKEY_CURRENT_USER, key, "MatchedExeFullPath");
    all.iter().filter_map(path).filter(|p| !p.is_empty()).collect()
}

/// The keys inside one of Windows' registry.
fn children(from: HKEY, root: &str) -> Vec<String> {
    let mut all = vec![];
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(from, &HSTRING::from(root), None, KEY_READ, &mut key).is_err() {
            return all;
        }
        for n in 0.. {
            let (mut name, mut len) = ([0u16; 256], 256);
            let text = Some(PWSTR(name.as_mut_ptr()));
            if RegEnumKeyExW(key, n, text, &mut len, None, None, None, None).is_err() {
                break;
            }
            all.push(format!("{root}\\{}", String::from_utf16_lossy(&name[..len as usize])));
        }
        let _ = RegCloseKey(key);
    }
    all
}

/// A game on this PC: its folder and its real name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub folder: PathBuf,
    pub name: String,
}

/// What the stores, and Windows' own list of programs, say is installed.
pub fn installed() -> Vec<Installed> {
    let mut all = vec![];
    for library in find().iter().filter(|l| l.ends_with("steamapps/common")) {
        let Some(steam) = library.parent() else { continue };
        for (folder, name) in texts(steam, "acf").iter().filter_map(|t| steam_game(t)) {
            all.push(Installed { folder: library.join(folder), name });
        }
    }
    let data = std::env::var_os("ProgramData").map(PathBuf::from).unwrap_or_default();
    for text in texts(&data.join("Epic/EpicGamesLauncher/Data/Manifests"), "item") {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
        if let (Some(folder), Some(name)) = (v["InstallLocation"].as_str(), v["DisplayName"].as_str()) {
            all.push(Installed { folder: folder.into(), name: name.into() });
        }
    }
    let list = "Microsoft\\Windows\\CurrentVersion\\Uninstall";
    let places = [
        (HKEY_LOCAL_MACHINE, "Software"),
        (HKEY_LOCAL_MACHINE, "Software\\WOW6432Node"),
        (HKEY_CURRENT_USER, "Software"),
    ];
    for (from, root) in places {
        for key in children(from, &format!("{root}\\{list}")) {
            let read = |v| read_from(from, &key, v).filter(|t| !t.is_empty());
            if let (Some(folder), Some(name)) = (read("InstallLocation"), read("DisplayName")) {
                all.push(Installed { folder: folder.trim_matches('"').into(), name });
            }
        }
    }
    for i in &mut all {
        i.name = plain_name(&i.name);
    }
    all.retain(|i| !i.name.is_empty());
    all
}

/// The real name of a game that is known by the name of its folder, or by that of its clips,
/// which cannot have every sign.
pub fn real_name(all: &[Installed], known_as: &str) -> Option<String> {
    let letters = |t: &str| t.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    let wanted = letters(known_as);
    let folder = |i: &&Installed| i.folder.file_name().is_some_and(|f| f.eq_ignore_ascii_case(known_as));
    let name = |i: &&Installed| !wanted.is_empty() && letters(&i.name) == wanted;
    all.iter().find(name).or_else(|| all.iter().find(folder)).map(|i| i.name.clone())
}

/// The real name of the game that a program belongs to.
pub fn name_at(all: &[Installed], exe: &Path) -> Option<String> {
    let exe = PathBuf::from(exe.to_string_lossy().to_lowercase());
    let holds = |i: &&Installed| {
        let folder = PathBuf::from(i.folder.to_string_lossy().to_lowercase().replace('/', "\\"));
        // A store's own folder, or a whole disk, is no game.
        folder.components().count() > 2 && exe.starts_with(&folder)
    };
    all.iter().filter(holds).max_by_key(|i| i.folder.as_os_str().len()).map(|i| i.name.clone())
}

/// Where a game's program is, which may not be running.
pub fn program(all: &[Installed], file: &str, game: &str) -> Option<PathBuf> {
    let same = |p: &Path| p.file_name().is_some_and(|f| f.eq_ignore_ascii_case(file));
    let listed = windows_games().into_iter().map(PathBuf::from).find(|p| same(p) && p.exists());
    listed.or_else(|| all.iter().filter(|i| i.name == game).find_map(|i| inside(&i.folder, &same)))
}

/// Looks through a game's folder, from the top. Some hold very many files, so it gives up in time.
fn inside(folder: &Path, same: &impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let mut next = VecDeque::from([folder.to_path_buf()]);
    for _ in 0..400 {
        let Ok(here) = std::fs::read_dir(next.pop_front()?) else { continue };
        for e in here.flatten() {
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_dir() {
                next.push_back(e.path());
            } else if same(&e.path()) {
                return Some(e.path());
            }
        }
    }
    None
}

/// What every file of a kind in a folder says.
fn texts(folder: &Path, kind: &str) -> Vec<String> {
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path());
    let wanted = files.filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(kind)));
    wanted.filter_map(|p| std::fs::read_to_string(p).ok()).collect()
}

/// What stores leave in a game's own folder, which may be some folders above its program.
const ABOVE: &[&str] = &[".egstore", ".build.info"];

/// The names of the files and folders in a program's folder, and of a store's marks above it.
pub fn beside(exe: &Path) -> Vec<String> {
    let files = exe.parent().and_then(|d| std::fs::read_dir(d).ok());
    let files = files.into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned());
    let above = exe.ancestors().skip(2).take(4);
    let marks = above.flat_map(|d| ABOVE.iter().filter(move |m| d.join(m).exists()));
    files.chain(marks.map(|m| m.to_string())).collect()
}

fn read_from(from: HKEY, key: &str, value: &str) -> Option<String> {
    let mut text = [0u16; 1_024];
    let mut size = size_of_val(&text) as u32;
    let (key, value) = (HSTRING::from(key), HSTRING::from(value));
    let data = Some(text.as_mut_ptr().cast());
    let found = unsafe { RegGetValueW(from, &key, &value, RRF_RT_REG_SZ, None, data, Some(&mut size)) };
    found.ok().ok()?;
    let len = text.iter().position(|c| *c == 0)?;
    Some(String::from_utf16_lossy(&text[..len]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kept_core::games::identify_game;

    #[test]
    fn games_have_their_real_name_and_program() {
        let d = tempfile::tempdir().unwrap();
        let folder = d.path().join("BloonsTD6");
        std::fs::create_dir_all(folder.join("bin/x64")).unwrap();
        std::fs::write(folder.join("bin/x64/No Such Game 6.exe"), "").unwrap();
        let all = [Installed { folder: folder.clone(), name: "Bloons TD 6".into() }];
        assert_eq!(real_name(&all, "bloonstd6").as_deref(), Some("Bloons TD 6"));
        assert_eq!(real_name(&all, "Bloons"), None);
        let more = [Installed { folder: r"C:\Games\x1".into(), name: "Half-Life: Alyx".into() }];
        assert_eq!(real_name(&more, "Half-Life Alyx").as_deref(), Some("Half-Life: Alyx"));
        assert_eq!(
            name_at(&more, Path::new(r"c:\games\X1\bin\hlvr.exe")).as_deref(),
            Some("Half-Life: Alyx")
        );
        assert_eq!(name_at(&more, Path::new(r"c:\games\x12\hlvr.exe")), None);
        let found = program(&all, "no such game 6.EXE", "Bloons TD 6").unwrap();
        assert!(found.ends_with("bin/x64/No Such Game 6.exe"));
        assert_eq!(program(&all, "no such game 6.exe", "Other"), None);
        assert_eq!(program(&all, "no such game 7.exe", "Bloons TD 6"), None);
    }

    #[test]
    fn usual_folders_find_games_but_not_launchers() {
        let all = usual(b"CD".iter().copied());
        let name = |exe: &str| identify_game(Path::new(exe), &all, &[]).map(|g| g.name);
        let valorant = r"C:\Riot Games\VALORANT\live\ShooterGame\Binaries\Win64\VALORANT.exe";
        assert_eq!(name(valorant).as_deref(), Some("VALORANT"));
        assert_eq!(name(r"D:\XboxGames\Forza\Content\forza.exe").as_deref(), Some("Forza"));
        assert_eq!(name(r"C:\Riot Games\Riot Client\RiotClientServices.exe"), None);
        assert_eq!(name(r"C:\Program Files\Epic Games\Launcher\Portal\EpicGamesLauncher.exe"), None);
        assert_eq!(name(r"C:\Windows\explorer.exe"), None);
    }
}
