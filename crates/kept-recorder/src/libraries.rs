//! Finds the folders where game stores install games.

use kept_core::games::steam_libraries;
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
    read_text("Software\\Valve\\Steam", "SteamPath").map(PathBuf::from)
}

/// The programs that Windows itself has seen as games, for its Game Mode.
pub fn windows_games() -> Vec<String> {
    let root = "System\\GameConfigStore\\Children";
    let mut all = vec![];
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(root), None, KEY_READ, &mut key).is_err() {
            return all;
        }
        for n in 0.. {
            let (mut name, mut len) = ([0u16; 256], 256);
            let text = Some(PWSTR(name.as_mut_ptr()));
            if RegEnumKeyExW(key, n, text, &mut len, None, None, None, None).is_err() {
                break;
            }
            let child = format!("{root}\\{}", String::from_utf16_lossy(&name[..len as usize]));
            all.extend(read_text(&child, "MatchedExeFullPath").filter(|p| !p.is_empty()));
        }
        let _ = RegCloseKey(key);
    }
    all
}

/// The names of the files and folders in a program's folder.
pub fn beside(exe: &Path) -> Vec<String> {
    let files = exe.parent().and_then(|d| std::fs::read_dir(d).ok());
    files.into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()
}

fn read_text(key: &str, value: &str) -> Option<String> {
    let mut text = [0u16; 1_024];
    let mut size = size_of_val(&text) as u32;
    let (key, value) = (HSTRING::from(key), HSTRING::from(value));
    let data = Some(text.as_mut_ptr().cast());
    let found =
        unsafe { RegGetValueW(HKEY_CURRENT_USER, &key, &value, RRF_RT_REG_SZ, None, data, Some(&mut size)) };
    found.ok().ok()?;
    let len = text.iter().position(|c| *c == 0)?;
    Some(String::from_utf16_lossy(&text[..len]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kept_core::games::identify_game;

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
