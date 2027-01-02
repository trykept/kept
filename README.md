<img src="docs/images/banner.png" alt="Kept: like Medal, without the bloat">

**[Website](https://trykept.github.io/)** · **[Privacy](https://trykept.github.io/privacy/)** · **[Report a problem](https://github.com/trykept/kept/issues/new/choose)** · **[En español](https://trykept.github.io/es/)**

**[Download Kept for Windows](https://github.com/trykept/kept/releases/latest/download/Kept-Setup.exe)**. The installer isn't signed, so Windows may warn you. Choose "More info", then "Run anyway".

Game clips where you choose what's heard. Kept runs in the tray, keeps the last moments of your game, and saves them when you press a key. Every app gets its own sound track, so you can mute Spotify or keep only the game and Discord after the clip is saved.

It is free and open source, and made to use as little of your PC as possible. It is made for Windows, where the games are, and it is in early development.

![The library, with Bloons TD 6 clips by day, the space they use, and a button to copy each for Discord](docs/images/library.png)

![A clip open, with a separate volume for the game and for Media Player, ready to share on Discord](docs/images/editor.png)

## What works

- Finds games from Steam, Epic, Riot, GOG, EA, Ubisoft and Xbox, games Windows already knows, and most others. You can add or turn off any game.
- F8 saves the last 30 seconds. Keys and lengths can be changed, from 15 seconds to 20 minutes.
- Long recordings of a whole game (Ctrl+F8), desktop recordings (Alt+F8) and screenshots (Shift+F8).
- A separate track for each app with sound, up to 16, plus the microphone.
- **Voice isolation.** Keyboard, fans and other noise are taken out of your microphone just after a clip is saved. It all happens on your PC. Someone else talking near you is still heard.
- **Copy for Discord.** One click makes a copy that always fits the free 20 MB limit, ready to paste or drag into a chat. If a clip is too long for that, Kept says so.
- **Upright for TikTok.** Cropped to fill a phone, or whole with a blurred background.
- **A link for a clip.** With Catbox, Litterbox, e-z.host, nest.rip, or any place that has a file for ShareX. Nothing is uploaded until you press the button.
- A library by day and game, which shows how much space your clips use and how much is left.
- Trimming, a volume for each app, saving a part as a new clip, and pictures from any moment.
- Favorites, names and search.
- Four quality presets. Clips are H.264 in MP4, so they play everywhere. The graphics chip does the encoding.
- **Updates itself.** Once a day it looks on GitHub for a newer version, and installs it when you aren't playing. You can turn this off.
- English, Spanish, French, German, Brazilian Portuguese, Italian, Polish and Turkish. Each is one file in `lang`, easy to improve.

<img src="docs/images/ghost/look.svg" width="120" align="right" alt="">

## Not yet

- Automatic clips of funny and epic moments, and cloud storage.

| Pick a quality by name | Change every key |
|---|---|
| ![The four quality presets](docs/images/quality.png) | ![The keys for clips, long recordings, the desktop and screenshots](docs/images/keys.png) |

Discord sends everyone in a call as one sound, so Kept can't separate the people in it.

## What is where

- `crates/kept-core`: everything that needs nothing from Windows, such as the clip files, the buffer and the settings.
- `crates/kept-voice`: takes noise out of the microphone, with the [DPDFNet](https://github.com/ceva-ip/DPDFNet) models by Ceva (Apache License 2.0).
- `crates/kept-platform`: recording, sound and encoding with what Windows brings.
- `crates/kept-recorder`: the program in the tray.
- `crates/kept-library`: the window.
- `crates/kept-setup`: installs Kept, suggests settings that suit the PC, updates it and removes it.

The [website](https://trykept.github.io/) is in [its own repository](https://github.com/trykept/trykept.github.io).

## Build on Windows

1. Install Rust.
2. With the GNU toolchain, run `powershell -ExecutionPolicy Bypass -File scripts/setup-toolchain.ps1` once. The MSVC toolchain does not need it.
3. Run `cargo build --release`.

Start `target/release/kept.exe` to record and `target/release/kept-library.exe` to see your clips. They are saved in `Videos\Kept`.

`powershell -ExecutionPolicy Bypass -File scripts/build-installer.ps1` puts it all in one installer, `target/Kept-Setup.exe`. It isn't signed, so Windows may warn about it.

Tests need FFmpeg on the path. The ones that record the real screen and sound are off by default: `cargo test -p kept-platform -- --ignored --test-threads=1`.

[Measurements](docs/measurements.md) has the memory and processor use, and [How Kept looks](docs/design.md) has the colours and pieces of the window.

<img src="docs/images/ghost/wave.svg" width="120" align="right" alt="">

## Help out

Problems and ideas are welcome in [issues](https://github.com/trykept/kept/issues/new/choose), in English or Spanish. For a big change, open an issue first so we can agree on it.

## License

Copyright (C) 2026-2027 Kept contributors

[GPL-3.0-or-later](LICENSE). You can use, change and share Kept. If you share a changed version, its source must be public under the same license and keep this copyright notice.

The license covers the code, not the name "Kept" or its logo. Please give your own version another name and logo.

The letters are our own: Kept Sans, in `fonts`. The window is made with [Slint](https://slint.dev). Games shown in the pictures belong to their owners and have nothing to do with Kept. Neither does Medal, which is a trademark of its owner.
