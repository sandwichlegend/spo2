//! Stands in for the Mac app's `mac`: the same functions, for the system an iPhone has.

use std::cell::RefCell;
use std::ffi::c_void;
use std::time::{Duration, Instant};

use objc2::MainThreadMarker;
use objc2::rc::{Retained, autoreleasepool};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect};
use objc2_core_graphics::{CGBitmapContextCreate, CGColorSpace, CGContext, CGImageAlphaInfo, kCGColorSpaceSRGB};
use objc2_foundation::NSString;
use objc2_ui_kit::{UIGraphicsPopContext, UIGraphicsPushContext, UIImage, UIImageSymbolConfiguration, UIImageSymbolWeight, UIScreen, UISelectionFeedbackGenerator};

/// The menu bar's font. There is no menu bar.
#[derive(Clone, Copy)]
pub struct Font {
    pub size: f32,
    pub bold: bool,
}

impl Font {
    pub fn width(self, _: &str) -> f32 { 0.0 }

    pub fn draw(self, _: &mut [u8], _: usize, _: f32, _: [f32; 2], _: &str, _: f32) {}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationPermission {
    Unknown,
    Allowed,
    Denied,
    Unavailable,
}

pub fn square_window(_: bool) {}

pub fn roll_up_window(_: bool) {}

/// In points. The app is upright only, so it stays the same.
pub fn screen_width() -> f32 {
    let main = MainThreadMarker::new().expect("UIKit makes the app's state on the main thread");
    #[allow(deprecated, reason = "its replacement needs a window, and there is none yet")]
    let screen = UIScreen::mainScreen(main);
    screen.bounds().size.width as f32
}

/// The light tap of moving on to the next of many. Readings can pass faster than a finger can tell them apart.
pub fn tick() {
    const APART: Duration = Duration::from_millis(40);
    thread_local! {
        static LAST: RefCell<Option<(Retained<UISelectionFeedbackGenerator>, Instant)>> = const { RefCell::new(None) };
    }
    let Some(main) = MainThreadMarker::new() else { return };
    LAST.with_borrow_mut(|last| {
        let (tap, at) = last.get_or_insert_with(|| (UISelectionFeedbackGenerator::new(main), Instant::now() - APART));
        if at.elapsed() >= APART {
            tap.selectionChanged();
            *at = Instant::now();
        }
    });
}

/// An SF Symbol of `size` points as RGBA, in black in the middle of `width` by `height` pixels.
pub fn symbol(name: &str, size: f32, [width, height]: [usize; 2], scale: f32) -> Vec<u8> {
    let mut rgba = vec![0u8; width * height * 4];
    autoreleasepool(|_| {
        let look = UIImageSymbolConfiguration::configurationWithPointSize_weight(size.into(), UIImageSymbolWeight::Regular);
        let Some(symbol) = UIImage::systemImageNamed_withConfiguration(&NSString::from_str(name), Some(&look)) else { return };
        // SAFETY: `rgba` holds `width * height` pixels and outlives the context, which nothing keeps.
        let context = unsafe {
            let space = CGColorSpace::with_name(Some(kCGColorSpaceSRGB));
            CGBitmapContextCreate(rgba.as_mut_ptr().cast::<c_void>(), width, height, 8, width * 4, space.as_deref(), CGImageAlphaInfo::PremultipliedLast.0)
        };
        let Some(context) = context else { return };
        let to = Some(&*context);
        // UIKit measures down from the top left.
        CGContext::translate_ctm(to, 0.0, height as CGFloat);
        CGContext::scale_ctm(to, scale.into(), -CGFloat::from(scale));
        // SAFETY: the image is alive, and this runs where the view is drawn, on the main thread.
        let is = unsafe { symbol.size() };
        let [wide, tall] = [width, height].map(|side| side as CGFloat / CGFloat::from(scale));
        // SAFETY: the context is alive until after it is popped again.
        unsafe { UIGraphicsPushContext(&context) };
        symbol.drawInRect(CGRect::new(CGPoint::new((wide - is.width) / 2.0, (tall - is.height) / 2.0), is));
        // SAFETY: it was pushed above.
        unsafe { UIGraphicsPopContext() };
    });
    rgba
}

/// Our own SVGs, which only the Mac app's pages about itself show.
pub fn glyph(_: &str, side: usize) -> Vec<u8> { vec![0; side * side * 4] }

/// The pictures macOS keeps. An iPhone has none of them.
pub fn picture(_: &str, _: usize) -> Option<Vec<u8>> { None }

/// Nobody but its own computer can say what a process looks like.
pub fn process_icon(_: i32, _: &str, _: bool, _: usize) -> Option<Vec<u8>> { None }
