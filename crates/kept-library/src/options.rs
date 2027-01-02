//! The choices in the lists of the settings page.

/// The usual values, plus the present one if it was set by hand to something else.
pub fn with_present(usual: &[u32], now: u32) -> (Vec<u32>, usize) {
    let mut all = usual.to_vec();
    if !all.contains(&now) {
        all.push(now);
        all.sort_unstable();
    }
    let at = all.iter().position(|v| *v == now).unwrap_or(0);
    (all, at)
}

/// "30 s", "2 min" or "1 min 30 s".
pub fn seconds(s: u32) -> String {
    match (s / 60, s % 60) {
        (0, s) => format!("{s} s"),
        (m, 0) => format!("{m} min"),
        (m, s) => format!("{m} min {s} s"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_hold_the_present_value() {
        assert_eq!(with_present(&[15, 30, 60], 30), (vec![15, 30, 60], 1));
        assert_eq!(with_present(&[15, 30, 60], 45), (vec![15, 30, 45, 60], 2));
        assert_eq!(with_present(&[15], 99), (vec![15, 99], 1));
        assert_eq!([15, 60, 90, 1200].map(seconds), ["15 s", "1 min", "1 min 30 s", "20 min"]);
    }
}
