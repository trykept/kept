//! Words and numbers as the user reads them.

use kept_core::tr;

/// A readable name for a program such as "Microsoft.Media.Player".
pub fn app(name: &str) -> String {
    let short = name.strip_prefix("Microsoft.").filter(|n| !n.is_empty()).unwrap_or(name);
    let text = short.replace(['.', '_', '-'], " ");
    let mut c = text.chars();
    c.next().map_or(String::new(), |first| first.to_uppercase().chain(c).collect())
}

/// "0:30" or "1:02:05".
pub fn length(micros: i64) -> String {
    let s = (micros.max(0) + 500_000) / 1_000_000;
    match s / 3_600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

/// "77 MB". Uses the same units as Windows, so 1 MB is 1024 × 1024 bytes.
pub fn size(bytes: u64) -> String {
    let mb = bytes as f64 / f64::from(1 << 20);
    match mb {
        ..1.0 => format!("{} KB", (bytes >> 10).max(1)),
        ..10.0 => format!("{mb:.1} MB"),
        ..1000.0 => format!("{mb:.0} MB"),
        ..102_400.0 => format!("{:.1} GB", mb / 1024.0),
        _ => format!("{:.0} GB", mb / 1024.0),
    }
}

/// A name for a clip made from another one, such as "Dota 2 2027-01-01 21-30-05 (2).mp4".
pub fn beside(file: &str, taken: impl Fn(&str) -> bool) -> String {
    let stem = file.strip_suffix(".mp4").unwrap_or(file);
    let base = match stem.rsplit_once(" (") {
        Some((a, n)) if n.strip_suffix(')').is_some_and(|n| n.parse::<u32>().is_ok()) => a,
        _ => stem,
    };
    (2..).map(|n| format!("{base} ({n}).mp4")).find(|n| !taken(n)).unwrap_or_default()
}

/// A name for an exported file that is legal everywhere and not in use.
pub fn export(title: &str, taken: impl Fn(&str) -> bool) -> String {
    let legal = |c: char| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { ' ' } else { c };
    let words: String = title.chars().map(legal).take(120).collect();
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = match words.trim_matches([' ', '.']) {
        "" => "Clip",
        n => n,
    };
    (1..)
        .map(|n| if n == 1 { format!("{name}.mp4") } else { format!("{name} ({n}).mp4") })
        .find(|n| !taken(n))
        .unwrap_or_default()
}

/// The day of a "2027-01-01 21:30:05", as the heading above its clips. `today` has the same shape.
pub fn day(time: &str, today: &str) -> String {
    let parts = |t: &str| -> Option<(i32, usize, i32)> {
        Some((t.get(..4)?.parse().ok()?, t.get(5..7)?.parse().ok()?, t.get(8..10)?.parse().ok()?))
    };
    let (Some(a), Some(b)) = (parts(time), parts(today)) else { return String::new() };
    // Counts days so that the day before the first of a month is the last of the one before.
    let count = |(y, m, d): (i32, usize, i32)| {
        let (y, m) = if m < 3 { (y - 1, m as i32 + 9) } else { (y, m as i32 - 3) };
        y * 365 + y / 4 - y / 100 + y / 400 + (m * 306 + 5) / 10 + d
    };
    match count(b) - count(a) {
        0 => return tr!("Today", "Hoy"),
        1 => return tr!("Yesterday", "Ayer"),
        _ => {}
    }
    const MONTHS: [(&str, &str); 12] = [
        ("January", "enero"),
        ("February", "febrero"),
        ("March", "marzo"),
        ("April", "abril"),
        ("May", "mayo"),
        ("June", "junio"),
        ("July", "julio"),
        ("August", "agosto"),
        ("September", "septiembre"),
        ("October", "octubre"),
        ("November", "noviembre"),
        ("December", "diciembre"),
    ];
    let Some((en, es)) = MONTHS.get(a.1.wrapping_sub(1)) else { return String::new() };
    let (year, day) = (a.0, a.2);
    if year == b.0 {
        tr!("{en} {day}", "{day} de {es}")
    } else {
        tr!("{en} {day}, {year}", "{day} de {es} de {year}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_are_named_from_today() {
        let d = |t| day(t, "2027-01-01 10:00:00");
        assert_eq!(d("2027-01-01 21:30:05"), "Today");
        assert_eq!(d("2026-12-31 23:59:59"), "Yesterday");
        assert_eq!(d("2026-12-30 00:00:00"), "December 30, 2026");
        assert_eq!(day("2027-03-05 00:00:00", "2027-08-01"), "March 5");
        assert_eq!(day("2028-02-29 00:00:00", "2028-03-01"), "Yesterday");
        // A clock that was set back.
        assert_eq!(d("2027-01-02 00:00:00"), "January 2");
        assert_eq!([d(""), d("nonsense ñ"), d("2027-13-40 00:00:00")], ["", "", ""]);
    }

    #[test]
    fn programs_get_readable_names() {
        for (from, to) in [
            ("Microsoft.Media.Player", "Media Player"),
            ("Discord", "Discord"),
            ("spotify", "Spotify"),
            ("chrome", "Chrome"),
            ("BloonsTD6", "BloonsTD6"),
            ("Dota 2", "Dota 2"),
            ("obs-studio_x", "Obs studio x"),
            ("Microsoft.", "Microsoft "),
            ("ñandú", "Ñandú"),
            ("", ""),
        ] {
            assert_eq!(app(from), to);
        }
    }

    #[test]
    fn exported_names_are_legal_and_new() {
        assert_eq!(export("My best: run?", |_| false), "My best run.mp4");
        assert_eq!(export(" ... ", |_| false), "Clip.mp4");
        assert_eq!(export("a", |n| n != "a (3).mp4"), "a (3).mp4");
        assert!(export(&"ñ".repeat(500), |_| false).chars().count() < 130);
    }

    #[test]
    fn a_new_clip_keeps_the_game_and_day() {
        let none = |_: &str| false;
        assert_eq!(beside("Dota 2 2027-01-01 21-30-05.mp4", none), "Dota 2 2027-01-01 21-30-05 (2).mp4");
        assert_eq!(beside("a (2).mp4", |n| n == "a (2).mp4"), "a (3).mp4");
        assert_eq!(beside("a (b).mp4", none), "a (b) (2).mp4");
    }

    #[test]
    fn lengths_and_sizes() {
        let l = [0, 400_000, 29_600_000, 60_000_000, 3_725_000_000, -5].map(length);
        assert_eq!(l, ["0:00", "0:00", "0:30", "1:00", "1:02:05", "0:00"]);
        let s = [0, 900, 300 << 10, 77 << 20, (3 << 20) + (1 << 19), (5 << 30) / 2, 212 << 30].map(size);
        assert_eq!(s, ["1 KB", "1 KB", "300 KB", "77 MB", "3.5 MB", "2.5 GB", "212 GB"]);
    }
}
