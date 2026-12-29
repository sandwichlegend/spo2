//! Times in words, as the user's settings write them.

use std::time::{SystemTime, UNIX_EPOCH};

use objc2::rc::{Retained, autoreleasepool};
use objc2_foundation::{NSCalendar, NSDate, NSDateFormatter, NSDateFormatterStyle, NSString, NSTimeZone};

fn date(unix_secs: f64) -> Retained<NSDate> {
    NSDate::dateWithTimeIntervalSince1970(unix_secs)
}

/// macOS puts a narrow no-break space before "PM", which Geneva has no glyph for.
fn plain(text: &NSString) -> String {
    text.to_string().replace('\u{202f}', " ")
}

/// The time of day at `at`, as short as the user's settings write it: "21:41", or "9:41 PM".
/// Another day is named too: "Yesterday, 9:41 PM".
pub fn short_time(at: SystemTime) -> String {
    autoreleasepool(|_| {
        let date = date(at.duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64()));
        let formatter = NSDateFormatter::new();
        formatter.setTimeStyle(NSDateFormatterStyle::ShortStyle);
        if !NSCalendar::currentCalendar().isDateInToday(&date) {
            formatter.setDateStyle(NSDateFormatterStyle::ShortStyle);
            formatter.setDoesRelativeDateFormatting(true);
        }
        plain(&formatter.stringFromDate(&date))
    })
}

/// Time of day only: "5:52 PM" or "5:52:00 PM" (respects 12/24-hour preference).
pub fn clock_time(at: SystemTime, seconds: bool) -> String {
    autoreleasepool(|_| {
        let date = date(at.duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64()));
        let formatter = NSDateFormatter::new();
        formatter.setTimeStyle(if seconds { NSDateFormatterStyle::MediumStyle } else { NSDateFormatterStyle::ShortStyle });
        plain(&formatter.stringFromDate(&date))
    })
}

/// Compact time for a graph axis without AM/PM: "5:48" or "5:48:02".
pub fn axis_time(at: SystemTime, seconds: bool) -> String {
    let full = clock_time(at, seconds);
    // Korean writes "오후 5:48", with the half of the day first.
    full.split_whitespace().find(|word| word.contains(char::is_numeric)).unwrap_or(&full).to_owned()
}

/// The name of an hour, "4 PM" or "16", or of a weekday, for the foot of a graph.
pub fn tick_name(unix_secs: u64, day: bool) -> String {
    autoreleasepool(|_| {
        let formatter = NSDateFormatter::new();
        formatter.setLocalizedDateFormatFromTemplate(&NSString::from_str(if day { "EEE" } else { "j" }));
        plain(&formatter.stringFromDate(&date(unix_secs as f64)))
    })
}

/// Seconds to add to `unix_secs` for the time on the wall.
pub fn utc_offset(unix_secs: u64) -> i64 {
    autoreleasepool(|_| NSTimeZone::localTimeZone().secondsFromGMTForDate(&date(unix_secs as f64)) as i64)
}
