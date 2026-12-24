//! Safe calls into `native/mac.m`.

use std::ffi::{CStr, CString, c_char, c_int};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

unsafe extern "C" {
    fn spo2_text_width(text: *const c_char, size: f64, bold: c_int, face: c_int) -> f64;
    fn spo2_text_draw(
        alpha: *mut u8, width: c_int, height: c_int, scale: f64, x: f64, baseline: f64,
        text: *const c_char, size: f64, bold: c_int, face: c_int, opacity: f64,
    );
    fn spo2_short_time(unix_secs: f64, out: *mut c_char, size: usize);
    fn spo2_status_item_place(place: *mut f64) -> bool;
    fn spo2_on_outside_click(clicked: extern "C" fn());
    fn spo2_symbol_draw(rgba: *mut u8, width: c_int, height: c_int, scale: f64, name: *const c_char, size: f64);
    #[cfg(not(feature = "snapshots"))]
    fn spo2_process_icon(pid: i32, app_only: bool, rgba: *mut u8, side: c_int) -> bool;
    #[cfg(feature = "snapshots")]
    fn spo2_file_icon(path: *const c_char, rgba: *mut u8, side: c_int);
    fn spo2_picture_draw(path: *const c_char, rgba: *mut u8, side: c_int) -> bool;
    fn spo2_square_window(square: bool);
    fn spo2_dark_popover(dark: bool);
    fn spo2_has_battery() -> bool;
    fn spo2_chip(out: *mut c_char, size: usize);
    fn spo2_utc_offset(unix_secs: f64) -> f64;
    fn spo2_tick_name(unix_secs: f64, day: bool, out: *mut c_char, size: usize);
}

/// The numbers match the enum in `native/mac.h`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Face {
    System = 0,
    Geneva = 1,
    LucidaGrande = 2,
}

#[derive(Clone, Copy)]
pub struct Font {
    pub size: f32,
    pub bold: bool,
    pub face: Face,
}

fn c_text(text: &str) -> CString {
    CString::new(text).unwrap_or_default()
}

impl Font {
    /// The width of `text` in points.
    pub fn width(self, text: &str) -> f32 {
        let text = c_text(text);
        // SAFETY: `text` is NUL-terminated and outlives the call.
        unsafe { spo2_text_width(text.as_ptr(), self.size.into(), self.bold.into(), self.face as c_int) as f32 }
    }

    /// Adds `text` to `coverage`, one byte per pixel in rows of `width`.
    pub fn draw(self, coverage: &mut [u8], width: usize, scale: f32, at: [f32; 2], text: &str, opacity: f32) {
        if width == 0 {
            return;
        }
        let text = c_text(text);
        // SAFETY: `coverage` holds `width * height` bytes, and `text` is NUL-terminated.
        unsafe {
            spo2_text_draw(
                coverage.as_mut_ptr(), width as c_int, (coverage.len() / width) as c_int, scale.into(),
                at[0].into(), at[1].into(), text.as_ptr(), self.size.into(), self.bold.into(),
                self.face as c_int, opacity.into(),
            );
        }
    }
}

/// The time of day at `at`, as short as the user's settings write it: "21:41", or "9:41 PM".
/// Another day is named too: "Yesterday, 9:41 PM".
pub fn short_time(at: SystemTime) -> String {
    let secs = at.duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
    let mut out = [0; 64];
    // SAFETY: the function writes at most `size` bytes, the last of them a NUL.
    unsafe { spo2_short_time(secs, out.as_mut_ptr(), out.len()) };
    read(&out)
}

/// What a formatter wrote. `out` was zeroed, so there is a NUL even if nothing was written.
fn read(out: &[c_char; 64]) -> String {
    // SAFETY: the formatters end what they write with a NUL.
    // macOS puts a narrow no-break space before "PM", which Geneva has no glyph for.
    unsafe { CStr::from_ptr(out.as_ptr()) }.to_string_lossy().replace('\u{202f}', " ")
}

/// The name of an hour, "4 PM" or "16", or of a weekday, for the foot of a graph.
pub fn tick_name(unix_secs: u64, day: bool) -> String {
    let mut out = [0; 64];
    // SAFETY: the function writes at most `size` bytes, the last of them a NUL.
    unsafe { spo2_tick_name(unix_secs as f64, day, out.as_mut_ptr(), out.len()) };
    read(&out)
}

/// Whether this is a laptop.
pub fn has_battery() -> bool {
    // SAFETY: takes nothing and returns a flag.
    unsafe { spo2_has_battery() }
}

/// The chip's name, such as "Apple M6".
pub fn chip() -> String {
    static CHIP: OnceLock<String> = OnceLock::new();
    CHIP.get_or_init(|| {
        let mut out = [0; 64];
        // SAFETY: the function writes at most `size` bytes, the last of them a NUL.
        unsafe { spo2_chip(out.as_mut_ptr(), out.len()) };
        read(&out)
    })
    .clone()
}

/// Seconds to add to `unix_secs` for the time on the wall.
pub fn utc_offset(unix_secs: u64) -> i64 {
    // SAFETY: takes and returns a number.
    unsafe { spo2_utc_offset(unix_secs as f64) as i64 }
}

/// An SF Symbol of `size` points as RGBA, in the middle of `width` by `height` pixels.
pub fn symbol(name: &str, size: f32, [width, height]: [usize; 2], scale: f32) -> Vec<u8> {
    let (name, mut rgba) = (c_text(name), vec![0; width * height * 4]);
    // SAFETY: `rgba` holds `width * height` pixels, and `name` is NUL-terminated.
    unsafe { spo2_symbol_draw(rgba.as_mut_ptr(), width as c_int, height as c_int, scale.into(), name.as_ptr(), size.into()) };
    rgba
}

/// The picture in a file as RGBA, `side` pixels square. `None` when there isn't one.
pub fn picture(path: &str, side: usize) -> Option<Vec<u8>> {
    let (path, mut rgba) = (c_text(path), vec![0; side * side * 4]);
    // SAFETY: `rgba` holds `side * side` pixels, and `path` is NUL-terminated.
    unsafe { spo2_picture_draw(path.as_ptr(), rgba.as_mut_ptr(), side as c_int) }.then_some(rgba)
}

/// A process's icon as RGBA, `side` pixels square. `None` when the process has gone, or is no app
/// and `app_only` is set.
#[cfg(not(feature = "snapshots"))]
pub fn process_icon(pid: i32, _: &str, app_only: bool, side: usize) -> Option<Vec<u8>> {
    let mut rgba = vec![0; side * side * 4];
    // SAFETY: `rgba` holds `side * side` pixels.
    unsafe { spo2_process_icon(pid, app_only, rgba.as_mut_ptr(), side as c_int) }.then_some(rgba)
}

/// The made-up processes of a picture have the icons of the apps they are named after.
#[cfg(feature = "snapshots")]
pub fn process_icon(_: i32, name: &str, app_only: bool, side: usize) -> Option<Vec<u8>> {
    let homes = ["/System/Cryptexes/App/System/Applications", "/Applications", "/System/Applications", "/System/Applications/Utilities", "/System/Library/CoreServices"];
    let path = homes.iter().map(|home| format!("{home}/{name}.app")).find(|p| std::path::Path::new(p).exists());
    if path.is_none() && app_only {
        return None;
    }
    let (path, mut rgba) = (c_text(path.as_deref().unwrap_or("/bin/ls")), vec![0; side * side * 4]);
    // SAFETY: `rgba` holds `side * side` pixels, and `path` is NUL-terminated.
    unsafe { spo2_file_icon(path.as_ptr(), rgba.as_mut_ptr(), side as c_int) };
    Some(rgba)
}

/// Whether the app's window has square corners. Call it on the main thread.
pub fn square_window(square: bool) {
    // SAFETY: called on the main thread, as AppKit needs.
    unsafe { spo2_square_window(square) }
}

/// Whether macOS draws the popover's glass dark whatever the system's appearance. Call it on the
/// main thread.
pub fn dark_popover(dark: bool) {
    // SAFETY: called on the main thread, as AppKit needs.
    unsafe { spo2_dark_popover(dark) }
}

/// Calls `clicked` on the main thread for every mouse press outside the popover, for the life of
/// the app.
pub fn on_outside_click(clicked: extern "C" fn()) {
    // SAFETY: `clicked` is a plain function, valid forever.
    unsafe { spo2_on_outside_click(clicked) }
}

/// Points from the top left of the first screen.
pub struct Place {
    pub item: [f32; 2],
    pub item_bottom: f32,
    pub screen: [f32; 2],
}

/// Where the menu bar item is. Call it on the main thread.
pub fn status_item_place() -> Option<Place> {
    let mut place = [0.0; 5];
    // SAFETY: the function writes exactly five values.
    let found = unsafe { spo2_status_item_place(place.as_mut_ptr()) };
    let [left, right, item_bottom, screen_left, screen_right] = place.map(|v| v as f32);
    found.then_some(Place { item: [left, right], item_bottom, screen: [screen_left, screen_right] })
}
