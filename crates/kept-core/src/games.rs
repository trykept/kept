//! Decides whether a running program is a game.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameId {
    pub id: String,
    pub name: String,
}

/// Folders inside a game library that are not games.
const NOT_GAMES: &[&str] = &[
    "steamworks shared",
    "steam controller configs",
    "steamvr",
    "wallpaper_engine",
    "riot client",
    "launcher",
    "directxredist",
];
const NOT_GAME_PREFIXES: &[&str] = &["proton ", "steamlinuxruntime"];

fn parts(p: &Path) -> Vec<String> {
    let text = p.to_string_lossy().replace('\\', "/");
    text.split('/').filter(|s| !s.is_empty()).map(str::to_string).collect()
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// `libraries` are folders that hold one folder per game. `user_games` are program
/// names or full paths the user added.
pub fn identify_game(exe: &Path, libraries: &[PathBuf], user_games: &[String]) -> Option<GameId> {
    let exe = parts(exe);
    let file = exe.last()?;
    let stem = file.rsplit_once('.').map_or(file.as_str(), |(stem, _)| stem);
    let added = user_games.iter().map(|g| parts(Path::new(g))).any(|g| match g.len() {
        0 => false,
        1 => same(&g[0], file) || same(&g[0], stem),
        n => n == exe.len() && g.iter().zip(&exe).all(|(a, b)| same(a, b)),
    });
    if added {
        return Some(GameId { id: stem.to_lowercase(), name: stem.into() });
    }
    libraries.iter().map(|l| parts(l)).find_map(|lib| {
        // The game's folder and at least the program must follow the library.
        let inside = exe.len() > lib.len() + 1 && lib.iter().zip(&exe).all(|(a, b)| same(a, b));
        let name = inside.then(|| exe[lib.len()].clone())?;
        let id = name.to_lowercase();
        let excluded =
            NOT_GAMES.contains(&id.as_str()) || NOT_GAME_PREFIXES.iter().any(|p| id.starts_with(p));
        (!excluded).then_some(GameId { id, name })
    })
}

/// Programs that look like games to Windows or carry the same files, but are not.
const NEVER: &[&str] = &[
    "chrome",
    "msedge",
    "firefox",
    "opera",
    "brave",
    "vivaldi",
    "discord",
    "spotify",
    "vlc",
    "obs64",
    "obs32",
    "steam",
    "steamwebhelper",
    "epicgameslauncher",
    "explorer",
    "applicationframehost",
    "code",
    "devenv",
    "blender",
    "photoshop",
    "premiere",
    "resolve",
    "unity",
    "unityhub",
    "unrealeditor",
    "godot",
    "kept",
    "kept-library",
    "medal",
    "powerpnt",
    "winword",
    "excel",
    "teams",
    "ms-teams",
    "zoom",
    "whatsapp",
    "wallpaper32",
    "wallpaper64",
    "mpc-hc64",
    "mpv",
    "notepad",
    "taskmgr",
];

/// Names that say little by themselves.
const KNOWN: &[(&str, &str)] = &[
    ("javaw", "Minecraft"),
    ("java", "Minecraft"),
    ("minecraft.windows", "Minecraft"),
    ("robloxplayerbeta", "Roblox"),
    ("rocketleague", "Rocket League"),
    ("cs2", "Counter-Strike 2"),
    ("fortniteclient-win64-shipping", "Fortnite"),
    ("valorant-win64-shipping", "VALORANT"),
];
const SHIPPING: &[&str] = &["-win64-shipping", "-wingdk-shipping", "-win32-shipping"];

/// For programs outside the usual folders. `windows_games` are the programs that Windows
/// itself lists as games, and `beside` are the names of the files in the program's folder.
pub fn recognize_game(exe: &Path, windows_games: &[String], beside: &[String]) -> Option<GameId> {
    let path = parts(exe);
    let file = path.last()?;
    let stem = file.rsplit_once('.').map_or(file.as_str(), |(stem, _)| stem);
    let low = stem.to_lowercase();
    if NEVER.contains(&low.as_str()) {
        return None;
    }
    let listed = || {
        let same_path = |g: &String| {
            let g = parts(Path::new(g));
            g.len() == path.len() && g.iter().zip(&path).all(|(a, b)| same(a, b))
        };
        windows_games.iter().any(same_path)
    };
    if !listed() && !has_game_files(&low, beside) {
        return None;
    }
    let known = KNOWN.iter().find(|(k, _)| *k == low).map(|(_, name)| (*name).to_string());
    let name = known.unwrap_or_else(|| {
        let end = SHIPPING.iter().find(|s| low.ends_with(*s)).map_or(0, |s| s.len());
        // Lowercase letters can have another length, so the cut is checked.
        stem.get(..stem.len() - end).unwrap_or(stem).to_string()
    });
    Some(GameId { id: name.to_lowercase(), name })
}

/// Files that game engines and game stores leave beside a game's program.
fn has_game_files(stem: &str, beside: &[String]) -> bool {
    const SIGNS: &[&str] = &[
        "unityplayer.dll",
        "gameassembly.dll",
        "steam_api64.dll",
        "steam_api.dll",
        "galaxy64.dll",
        "galaxy.dll",
        "microsoftgame.config",
        "data.win",
        "fna.dll",
        "monogame.framework.dll",
        "love.dll",
        "nvngx_dlss.dll",
        "sl.interposer.dll",
        "steam_appid.txt",
        "goggame.sdb",
    ];
    let own = [format!("{stem}_data"), format!("{stem}.pck")];
    SHIPPING.iter().any(|s| stem.ends_with(s))
        || beside.iter().map(|f| f.to_lowercase()).any(|f| SIGNS.contains(&f.as_str()) || own.contains(&f))
}

/// Reads the folders listed in Steam's `libraryfolders.vdf`.
pub fn steam_libraries(text: &str) -> Vec<PathBuf> {
    let mut strings = Vec::new();
    let mut chars = text.chars();
    while chars.by_ref().any(|c| c == '"') {
        let mut s = String::new();
        while let Some(c) = chars.next() {
            match c {
                '"' => break,
                '\\' => s.extend(chars.next()),
                c => s.push(c),
            }
        }
        strings.push(s);
    }
    strings.windows(2).filter(|w| w[0] == "path").map(|w| PathBuf::from(&w[1])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(exe: &str) -> Option<GameId> {
        let libraries = [PathBuf::from(r"D:\Steam\steamapps\common"), PathBuf::from(r"C:\Riot Games")];
        let user = ["mygame.exe".to_string(), r"C:\Tools\Emu\emu.exe".to_string()];
        identify_game(Path::new(exe), &libraries, &user)
    }

    #[test]
    fn finds_games() {
        let dota = find(r"d:\steam\SteamApps\common\Dota 2\game\bin\win64\dota2.exe").unwrap();
        assert_eq!(dota, GameId { id: "dota 2".into(), name: "Dota 2".into() });
        assert_eq!(find(r"E:\x\MyGame.exe").unwrap().name, "MyGame");
        assert_eq!(find(r"c:\tools\emu\emu.exe").unwrap().name, "emu");
        for no in [
            r"C:\Program Files\Browser\browser.exe",
            r"D:\Other\emu.exe",
            r"D:\Steam\steamapps\common\Steamworks Shared\setup.exe",
            r"D:\Steam\steamapps\common\loose.exe",
            r"D:\Steam\steamapps\common extras\Game\game.exe",
        ] {
            assert_eq!(find(no), None, "{no}");
        }
    }

    #[test]
    fn recognizes_games_anywhere() {
        let listed = [r"C:\Users\x\Epic Games\rocketleague\Binaries\Win64\RocketLeague.exe".to_string()];
        let name = |exe: &str, beside: &[&str]| {
            let beside: Vec<_> = beside.iter().map(|b| b.to_string()).collect();
            recognize_game(Path::new(exe), &listed, &beside).map(|g| g.name)
        };
        let some = |n: &str| Some(n.to_string());
        let rocket = r"c:\users\X\epic games\rocketleague\binaries\win64\rocketleague.exe";
        assert_eq!(name(rocket, &[]), some("Rocket League"));
        assert_eq!(name(r"D:\x\Hollow.exe", &["UnityPlayer.dll"]), some("Hollow"));
        assert_eq!(name(r"D:\x\Hollow.exe", &["Hollow_Data"]), some("Hollow"));
        assert_eq!(name(r"D:\x\Cave.exe", &["cave.pck"]), some("Cave"));
        assert_eq!(name(r"D:\x\Pal-Win64-Shipping.exe", &[]), some("Pal"));
        assert_eq!(name(r"D:\x\FortniteClient-Win64-Shipping.exe", &[]), some("Fortnite"));
        assert_eq!(name(r"D:\x\tool.exe", &["readme.txt", "sdl2.dll", "other_data"]), None);
        assert_eq!(name(r"D:\x\chrome.exe", &["steam_api64.dll"]), None);
        assert_eq!(name("", &["steam_api64.dll"]), None);
    }

    #[test]
    fn reads_steam_library_list() {
        let text = r#""libraryfolders" { "0" { "path" "C:\\Program Files (x86)\\Steam" "label" "" }
            "1" { "path" "D:\\Games" } }"#;
        assert_eq!(
            steam_libraries(text),
            [PathBuf::from(r"C:\Program Files (x86)\Steam"), PathBuf::from(r"D:\Games")]
        );
    }

    #[test]
    fn user_games_work_without_the_extension() {
        let exe = Path::new(r"D:\Stuff\Doom.x64.exe");
        for name in ["doom.x64", "Doom.x64.exe"] {
            assert_eq!(identify_game(exe, &[], &[name.into()]).unwrap().name, "Doom.x64", "{name}");
        }
        assert!(identify_game(exe, &[], &["doom".into()]).is_none());
    }
}
