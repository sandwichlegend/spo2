//! How values read in text. Same wording as `app/src/frame.rs`.

pub const MISSING: &str = "–";

fn or_missing(v: f32, words: impl FnOnce(f32) -> String) -> String {
    if v.is_finite() { words(v) } else { MISSING.to_owned() }
}

pub fn percent(v: f32) -> String { or_missing(v, |v| format!("{v:.0}%")) }
pub fn degrees(v: f32) -> String { or_missing(v, |v| format!("{v:.0}°")) }
pub fn watts(v: f32) -> String {
    or_missing(v, |v| if v > 0.0 && v < 9.95 { format!("{v:.1} W") } else { format!("{v:.0} W") })
}

/// Memory, in the 1024-based units macOS uses for it.
pub fn memory(bytes: u64) -> String { scaled(bytes as f64, 1024.0) }

/// Storage, in decimal units.
pub fn storage(bytes: u64) -> String { scaled(bytes as f64, 1000.0) }

fn scaled(bytes: f64, step: f64) -> String {
    let units = ["KB", "MB", "GB", "TB"];
    let mut v = bytes / step;
    let mut unit = 0;
    // 999.5 would print as 1000.
    while v >= 999.5 && unit + 1 < units.len() {
        v /= step;
        unit += 1;
    }
    if unit > 0 && v < 9.95 { format!("{v:.1} {}", units[unit]) } else { format!("{v:.0} {}", units[unit]) }
}

/// A length of time with its seconds.
pub fn duration(secs: f64) -> String {
    let secs = secs.round() as u64;
    match (secs / 3600, secs / 60 % 60, secs % 60) {
        (0, 0, s) => format!("{s}s"),
        (0, m, s) => format!("{m}m {s:02}s"),
        (h, m, _) => format!("{h}h {m:02}m"),
    }
}

/// What a command cost in time.
pub fn seconds(v: f64) -> String { if v < 100.0 { format!("{v:.2} s") } else { format!("{v:.0} s") } }

/// How to refer to the computer.
pub const COMPUTER: &str = if cfg!(target_os = "macos") { "Mac" } else { "computer" };

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_change_unit_before_they_print_four_digits() {
        assert_eq!(storage(999_400), "999 KB");
        assert_eq!(storage(999_600), "1.0 MB");
        assert_eq!(storage(0), "0 KB");
        assert_eq!(memory(32 << 30), "32 GB");
        assert_eq!(memory(1 << 30), "1.0 GB");
        assert_eq!(duration(3725.0), "1h 02m");
    }

    #[test]
    fn a_missing_reading_is_never_a_zero() {
        assert_eq!(percent(f32::NAN), "–");
        assert_eq!(watts(f32::NAN), "–");
    }
}
