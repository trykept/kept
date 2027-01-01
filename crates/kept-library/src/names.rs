//! Words and numbers as the user reads them.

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
        _ => format!("{:.1} GB", mb / 1024.0),
    }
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn lengths_and_sizes() {
        let l = [0, 400_000, 29_600_000, 60_000_000, 3_725_000_000, -5].map(length);
        assert_eq!(l, ["0:00", "0:00", "0:30", "1:00", "1:02:05", "0:00"]);
        let s = [0, 900, 300 << 10, 77 << 20, (3 << 20) + (1 << 19), (5 << 30) / 2].map(size);
        assert_eq!(s, ["1 KB", "1 KB", "300 KB", "77 MB", "3.5 MB", "2.5 GB"]);
    }
}
