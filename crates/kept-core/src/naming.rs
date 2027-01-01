//! File names for clips.

const MAX_CHARS: usize = 120;

/// Builds a name that is legal on every system. `taken` reports names already in use.
pub fn clip_file_name(game: &str, local_time: &str, taken: impl Fn(&str) -> bool) -> String {
    file_name(game, local_time, "mp4", taken)
}

pub fn file_name(game: &str, local_time: &str, kind: &str, taken: impl Fn(&str) -> bool) -> String {
    let cleaned: String =
        game.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { ' ' } else { c }).collect();
    let mut words = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    // Room for " <time> (999).mp4".
    let room = MAX_CHARS.saturating_sub(local_time.chars().count() + 11);
    if let Some((cut, _)) = words.char_indices().nth(room) {
        words.truncate(cut);
    }
    let mut name = words.trim_matches([' ', '.']);
    if name.is_empty() {
        name = "Clip";
    }
    let first = format!("{name} {local_time}.{kind}");
    if !taken(&first) {
        return first;
    }
    (2u32..).map(|n| format!("{name} {local_time} ({n}).{kind}")).find(|n| !taken(n)).unwrap_or(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: &str = "2027-01-01 21-30-05";

    #[test]
    fn plain_name() {
        assert_eq!(clip_file_name("Dota 2", T, |_| false), "Dota 2 2027-01-01 21-30-05.mp4");
    }

    #[test]
    fn safe_names() {
        let long = "x".repeat(300);
        for game in ["Tom: \"A/B\"?", "CON", "", "Ends with dot.", "a\u{0}b\nc", "..\\..\\x", &long] {
            let n = clip_file_name(game, T, |_| false);
            assert!(n.chars().count() <= 120, "{n}");
            assert!(!n.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*']), "{n}");
            assert!(!n.chars().any(char::is_control), "{n:?}");
            assert!(n.ends_with(&format!("{T}.mp4")), "{n}");
            assert!(!n.starts_with([' ', '.']), "{n}");
        }
        assert!(clip_file_name("", T, |_| false).starts_with("Clip "));
        assert!(clip_file_name("원신 Ünïcode", T, |_| false).starts_with("원신 Ünïcode "));
    }

    #[test]
    fn name_collision_adds_number() {
        let first = clip_file_name("Dota 2", T, |_| false);
        let second = clip_file_name("Dota 2", T, |n| n == first);
        assert_eq!(second, "Dota 2 2027-01-01 21-30-05 (2).mp4");
        let third = clip_file_name("Dota 2", T, |n| n == first || n == second);
        assert_eq!(third, "Dota 2 2027-01-01 21-30-05 (3).mp4");
    }
}
