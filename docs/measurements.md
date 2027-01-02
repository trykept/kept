# Measurements

Ryzen AI 7 350 laptop with an RTX 5060 Laptop GPU, Windows 11, 2027-01-01. Recording at 1080p60 H.264, 20 Mbps, on the NVIDIA chip. Memory is private memory. CPU is the share of the whole processor.

| State | CPU | Memory | Target | Met |
|---|---|---|---|---|
| In the tray, before any game | 0.01% | 2 MB | about 0%, under 20 MB | yes |
| In the tray, after a game closed and its footage was dropped | 0.00% | 17 MB, up to 50 MB in the first seconds | about 0%, under 20 MB | yes |
| Recording, 30 s buffer, one app with sound | not recorded | 228 MB | under 1%, under 150 MB | memory no |
| Recording, 30 s buffer, five apps with sound | 0.6 to 0.7% | 284 MB | under 1%, under 150 MB | memory no |
| Recording, 120 s buffer, five apps with sound | 0.8% | 300 MB, plus 192 MB on disk | under 1%, under 150 MB | memory no |
| Recording Portal with RTX, 30 s buffer, before the last fixes | 0.3% | 237 to 250 MB | under 1%, under 150 MB | memory no |

The window is a separate program, so it only uses memory while it is open: 22 MB showing the library, 173 MB with a clip open and paused, and 31 MB a few seconds after going back. They used 0 to 1% of one processor core when nothing was playing.

A 30 second clip of 81 MB at 1080p60 becomes a 19 MB copy for Discord, still at 1080p60, in about 8 seconds.

The video encoder was 8 to 13% busy on average.

## Where the memory goes

- About 145 MB: the NVIDIA driver, as soon as recording starts. A Direct3D flag that turns off its helper threads made no difference.
- Up to 100 MB: the buffer. It moves to disk above that. A 30 second buffer at 20 Mbps needs about 90 MB, because a little more than 30 seconds is kept.
- About 9 MB for each app that is making sound: Windows' AAC encoder. It is closed after 10 silent seconds.

A lower bitrate or shorter clips reduce the buffer. Keeping less of it in memory would mean writing to the disk all the time.

After a game closes, the footage stays available for about one clip length. In a 15 second test that took 101 MB, then 15 MB once it was dropped.

## Long recordings

Over the first 69 minutes of a long recording of a test window, memory stayed between 151 and 158 MB, growing at most 6.4 MB after the first minute (limit: 10 MB). Sound and picture at the end of a two-hour recording are not checked yet. In a one-minute recording they were within 17.2 ms (limit: 40 ms).

## Voice isolation

On a Ryzen AI 7 350 with 16 threads, January 2027.

- After a clip is saved, a separate program at the lowest priority cleans it. A 28-second clip took 18 seconds, 16.5 seconds of one core and 77 MB, all given back at the end. Nothing is used while playing.
- A long recording is cleaned while it is made, with the smaller model: about 14% of one core, or 0.9% of this processor.
- With a keyboard over a voice, the voice was 3.8 dB above everything else before and 23 dB after, and did not move by a single sample.

## Not measured yet

- Two hours in one piece, with sound and picture compared at the end.
- The picture and sound of a clip from a real game.
- Effect on a real game's frame rate.
- Medal, measured the same way.
- Recording on the AMD chip alone.

Measure it yourself: `scripts/measure.ps1 -ProcessName kept -Seconds 60`
