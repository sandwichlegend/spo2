//! Safe calls into `native/mac.m`.

use std::ffi::{CStr, CString, c_char, c_int};
use std::time::{SystemTime, UNIX_EPOCH};

unsafe extern "C" {
    fn spo2_font_add(bytes: *const u8, count: usize);
    fn spo2_text_width(text: *const c_char, size: f64, bold: c_int, face: c_int) -> f64;
    fn spo2_text_draw(
        alpha: *mut u8, width: c_int, height: c_int, scale: f64, x: f64, baseline: f64,
        text: *const c_char, size: f64, bold: c_int, face: c_int, opacity: f64,
    );
    fn spo2_short_time(unix_secs: f64, out: *mut c_char, size: usize);
    fn spo2_status_item_place(place: *mut f64) -> bool;
    fn spo2_on_outside_click(clicked: extern "C" fn());
}

/// The numbers match the enum in `native/mac.h`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Face {
    System = 0,
    OpenMono = 1,
    Geneva = 2,
}

/// Makes a font file built into the app available to [`Font`].
pub fn add_font(file: &'static [u8]) {
    // SAFETY: the bytes live as long as the program, and the function only reads them.
    unsafe { spo2_font_add(file.as_ptr(), file.len()) }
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
    // SAFETY: zeroed above, so there is a NUL even if nothing was written.
    // macOS puts a narrow no-break space before "PM", which Geneva has no glyph for.
    unsafe { CStr::from_ptr(out.as_ptr()) }.to_string_lossy().replace('\u{202f}', " ")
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
    pub screen_bottom: f32,
}

/// Where the menu bar item is. Call it on the main thread.
pub fn status_item_place() -> Option<Place> {
    let mut place = [0.0; 6];
    // SAFETY: the function writes exactly six values.
    let found = unsafe { spo2_status_item_place(place.as_mut_ptr()) };
    let [left, right, item_bottom, screen_left, screen_right, screen_bottom] = place.map(|v| v as f32);
    found.then_some(Place { item: [left, right], item_bottom, screen: [screen_left, screen_right], screen_bottom })
}
