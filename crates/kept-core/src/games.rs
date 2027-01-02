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
    "epic online services",
    "social club",
    "launcher",
];
const NOT_GAME_PREFIXES: &[&str] = &["proton ", "steamlinuxruntime", "ue_"];

/// What stores call the folder that holds one folder per game, wherever the user put it.
const STORES: &[&[&str]] = &[
    &["steamapps", "common"],
    &["epic games"],
    &["riot games"],
    &["gog games"],
    &["ea games"],
    &["xboxgames"],
    &["ubisoft game launcher", "games"],
    &["amazon games", "library"],
    &["rockstar games"],
];
/// Where games made with Unreal Engine keep their program.
const UNREAL: &[&[&str]] = &[&["binaries", "win64"], &["binaries", "win32"], &["binaries", "wingdk"]];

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
        let real = known(&stem.to_lowercase()).filter(|_| !stem.to_lowercase().starts_with("java"));
        let name = real.unwrap_or(name);
        is_game_folder(&id).then(|| GameId { id: name.to_lowercase(), name })
    })
}

fn is_game_folder(low: &str) -> bool {
    !NOT_GAMES.contains(&low) && !NOT_GAME_PREFIXES.iter().any(|p| low.starts_with(p))
}

fn known(stem: &str) -> Option<String> {
    KNOWN.iter().find(|(k, _)| *k == stem).map(|(_, name)| (*name).to_string())
}

/// The game's folder, when the program is in a store's folder.
fn store_folder(path: &[String]) -> Option<&String> {
    let starts = |at: usize, s: &[&str]| s.iter().zip(&path[at..]).all(|(a, b)| same(a, b));
    (0..path.len()).find_map(|at| {
        let store = STORES.iter().find(|s| at + s.len() + 1 < path.len() && starts(at, s))?;
        path.get(at + store.len())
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
    "crashreportclient",
    "battle.net",
    "galaxyclient",
    "eadesktop",
    "upc",
    "mpc-be64",
    "potplayermini64",
    "kodi",
    "stremio",
    "plex",
    "moonlight",
    "parsecd",
    "mstsc",
    "vmware",
    "virtualboxvm",
    "3dsmax",
    "maya",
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
    // Emulators, which are games as far as clips go.
    ("dolphin", "Dolphin"),
    ("pcsx2-qt", "PCSX2"),
    ("rpcs3", "RPCS3"),
    ("ppssppwindows64", "PPSSPP"),
    ("duckstation-qt-x64-releaseltcg", "DuckStation"),
    ("retroarch", "RetroArch"),
    ("cemu", "Cemu"),
    ("ryujinx", "Ryujinx"),
    ("xenia", "Xenia"),
    ("mame", "MAME"),
];
const SHIPPING: &[&str] = &["-win64-shipping", "-wingdk-shipping", "-win32-shipping"];

/// For programs outside the usual folders. `windows_games` are the programs that Windows
/// itself lists as games, and `beside` are the names of the files in the program's folder.
/// `alone` is whether it has the whole screen for itself in 3D, which hardly anything else does.
pub fn recognize_game(
    exe: &Path,
    windows_games: &[String],
    beside: &[String],
    alone: bool,
) -> Option<GameId> {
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
    let folder = store_folder(&path);
    if folder.is_some_and(|f| !is_game_folder(&f.to_lowercase())) {
        return None;
    }
    let unreal = || {
        let place = &path[..path.len() - 1];
        UNREAL
            .iter()
            .any(|u| place.len() > u.len() && place.iter().rev().zip(u.iter().rev()).all(|(a, b)| same(a, b)))
    };
    // Programs of every kind run on Java, but only Minecraft brings one in such a folder.
    let java = low.starts_with("java");
    let minecraft = java && path.iter().any(|p| p.to_lowercase().starts_with("java-runtime-"));
    let named = minecraft || (!java && known(&low).is_some());
    if folder.is_none() && !alone && !named && !listed() && !unreal() && !has_game_files(&low, beside) {
        return None;
    }
    let name = known(&low).or_else(|| folder.cloned()).unwrap_or_else(|| {
        let end = SHIPPING.iter().find(|s| low.ends_with(*s)).map_or(0, |s| s.len());
        // Lowercase letters can have another length, so the cut is checked.
        stem.get(..stem.len() - end).unwrap_or(stem).to_string()
    });
    Some(GameId { id: name.to_lowercase(), name })
}

/// Files that game engines, game stores and anti-cheats leave beside a game's program.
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
        "easyanticheat",
        "battleye",
        "eossdk-win64-shipping.dll",
        ".egstore",
        ".build.info",
        "fmod.dll",
        "fmodex.dll",
        "fmodex64.dll",
        "fmodstudio.dll",
        "bink2w64.dll",
        "bink2w32.dll",
        "binkw32.dll",
        "binkw64.dll",
        "physx3_x64.dll",
        "physx3_x86.dll",
        "rgss301.dll",
        "renpy",
        "game.dmanifest",
    ];
    /// How engines and older games call the files that hold their worlds.
    const WORLDS: &[&str] = &[".vpk", ".rpf", ".forge", ".wad", ".bsa", ".pk3", ".pk4", ".gcf"];
    let own = [format!("{stem}_data"), format!("{stem}.pck")];
    SHIPPING.iter().any(|s| stem.ends_with(s))
        || beside
            .iter()
            .map(|f| f.to_lowercase())
            .any(|f| SIGNS.contains(&f.as_str()) || own.contains(&f) || WORLDS.iter().any(|w| f.ends_with(w)))
}

/// Reads the folders listed in Steam's `libraryfolders.vdf`.
pub fn steam_libraries(text: &str) -> Vec<PathBuf> {
    let strings = quoted(text);
    strings.windows(2).filter(|w| w[0] == "path").map(|w| PathBuf::from(&w[1])).collect()
}

/// The folder and the name of a game, from Steam's `appmanifest` file about it.
pub fn steam_game(text: &str) -> Option<(String, String)> {
    let strings = quoted(text);
    let value = |key: &str| strings.windows(2).find(|w| w[0] == key).map(|w| w[1].clone());
    Some((value("installdir")?, value("name")?))
}

/// A game's name without the marks of its owner.
pub fn plain_name(name: &str) -> String {
    let words = name.replace(['™', '®', '©'], " ");
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn quoted(text: &str) -> Vec<String> {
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
    strings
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
            recognize_game(Path::new(exe), &listed, &beside, false).map(|g| g.name)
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
    fn recognizes_store_games_in_any_folder() {
        let name = |exe: &str| recognize_game(Path::new(exe), &[], &[], false).map(|g| g.name);
        let some = |n: &str| Some(n.to_string());
        let rocket = r"C:\Users\x\Epic Games\rocketleague\Binaries\Win64\RocketLeague.exe";
        assert_eq!(name(rocket), some("Rocket League"));
        assert_eq!(name(r"F:\mine\Epic Games\Control\Control_DX12.exe"), some("Control"));
        assert_eq!(name(r"E:\old\steamapps\common\Dota 2\game\dota2.exe"), some("Dota 2"));
        assert_eq!(name(r"E:\old\GOG Games\Gwent\Gwent.exe"), some("Gwent"));
        // Unreal Engine games keep their program in such a folder, wherever they are.
        assert_eq!(name(r"D:\x\Pal\Binaries\Win64\Pal.exe"), some("Pal"));
        for no in [
            r"C:\Users\x\AppData\Local\Epic Games\Launcher\EpicGamesLauncher.exe",
            r"C:\x\Epic Games\Launcher\Engine\Binaries\Win64\EpicWebHelper.exe",
            r"C:\x\Epic Games\Epic Online Services\EpicOnlineServicesUserHelper.exe",
            r"C:\x\Epic Games\UE_5.6\Engine\Binaries\Win64\Tool.exe",
            r"C:\x\UE\Engine\Binaries\Win64\UnrealEditor.exe",
            r"D:\x\Pal\Engine\Binaries\Win64\CrashReportClient.exe",
            r"C:\x\Epic Games\loose.exe",
            r"C:\x\steamapps\other\Game\game.exe",
        ] {
            assert_eq!(name(no), None, "{no}");
        }
    }

    #[test]
    fn recognizes_games_by_their_store_and_anticheat() {
        let found =
            |beside: &str| recognize_game(Path::new(r"D:\x\Ark.exe"), &[], &[beside.into()], false).is_some();
        for sign in ["EasyAntiCheat", "BattlEye", "EOSSDK-Win64-Shipping.dll", ".egstore", ".build.info"] {
            assert!(found(sign), "{sign}");
        }
        assert!(!found("config.ini"));
    }

    #[test]
    fn recognizes_games_that_take_the_whole_screen() {
        let name = |exe: &str| recognize_game(Path::new(exe), &[], &[], true).map(|g| g.name);
        assert_eq!(name(r"D:\old\quake.exe").as_deref(), Some("quake"));
        assert_eq!(name(r"D:\x\vlc.exe"), None);
        assert_eq!(name(r"C:\x\Epic Games\Launcher\x.exe"), None);
    }

    #[test]
    fn recognizes_known_games_and_minecraft() {
        let name = |exe: &str| recognize_game(Path::new(exe), &[], &[], false).map(|g| g.name);
        let some = |n: &str| Some(n.to_string());
        assert_eq!(name(r"C:\x\Roblox\Versions\version-1\RobloxPlayerBeta.exe"), some("Roblox"));
        assert_eq!(name(r"D:\x\rpcs3.exe"), some("RPCS3"));
        assert_eq!(name(r"C:\x\runtime\java-runtime-delta\windows-x64\bin\javaw.exe"), some("Minecraft"));
        assert_eq!(name(r"C:\Program Files\Java\bin\javaw.exe"), None);
        let old = recognize_game(Path::new(r"D:\x\hl.exe"), &[], &["Gordon.WAD".into()], false);
        assert_eq!(old.unwrap().name, "hl");
    }

    #[test]
    fn reads_the_real_name_of_a_steam_game() {
        let text = "\"AppState\"\n{\n\t\"appid\"\t\"960090\"\n\t\"name\"\t\t\"Bloons TD 6\"\n\t\"installdir\"\t\"BloonsTD6\"\n}";
        assert_eq!(steam_game(text), Some(("BloonsTD6".into(), "Bloons TD 6".into())));
        assert_eq!(steam_game("\"name\" \"x\""), None);
        assert_eq!(plain_name("Rocket League®  Sideswipe™"), "Rocket League Sideswipe");
    }

    #[test]
    fn known_games_have_their_real_name_in_a_library_too() {
        let all = [PathBuf::from(r"C:\Epic Games"), PathBuf::from(r"D:\steamapps\common")];
        let name = |exe: &str| identify_game(Path::new(exe), &all, &[]).unwrap().name;
        assert_eq!(name(r"C:\Epic Games\rocketleague\Binaries\Win64\RocketLeague.exe"), "Rocket League");
        assert_eq!(
            name(r"D:\steamapps\common\Counter-Strike Global Offensive\game\cs2.exe"),
            "Counter-Strike 2"
        );
        assert_eq!(name(r"D:\steamapps\common\Mod Tool\javaw.exe"), "Mod Tool");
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
