//! What Rune doesn't expose: text drawn into our own bitmap for the menu bar, the system's symbols
//! and icons, square windows, and mouse clicks that land outside the popover.

use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Once, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, NSObjectProtocol};
use objc2::{AnyThread, ClassType, MainThreadMarker};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameDarkAqua, NSApplication, NSEvent, NSEventMask, NSFont, NSFontWeightMedium,
    NSFontWeightRegular, NSFontWeightSemibold, NSGraphicsContext, NSImage, NSImageSymbolConfiguration, NSPanel, NSScreen, NSWindow,
    NSWindowDidBecomeMainNotification, NSWindowDidChangeOcclusionStateNotification, NSWindowStyleMask, NSWorkspace,
};
use objc2_core_foundation::{CFAttributedString, CFDictionary, CFRetained, CFString, CFType, CGFloat};
use objc2_core_graphics::{CGBitmapContextCreate, CGColorSpace, CGContext, CGImageAlphaInfo, kCGColorSpaceSRGB};
use objc2_core_text::{CTLine, kCTFontAttributeName, kCTForegroundColorFromContextAttributeName};
use objc2_foundation::{
    NSCalendar, NSDate, NSDateFormatter, NSDateFormatterStyle, NSNotification, NSNotificationCenter, NSNumber, NSPoint, NSRect, NSSize,
    NSString, NSTimeZone,
};
use objc2_io_kit::{IOPSCopyPowerSourcesInfo, IOPSCopyPowerSourcesList, IOPSGetPowerSourceDescription};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Face {
    System,
    Geneva,
    LucidaGrande,
}

#[derive(Clone, Copy)]
pub struct Font {
    pub size: f32,
    pub bold: bool,
    pub face: Face,
}

impl Font {
    fn line(self, text: &str) -> Option<CFRetained<CTLine>> {
        let size = self.size.into();
        let named = |name| NSFont::fontWithName_size(&NSString::from_str(name), size);
        let font = match self.face {
            Face::System => None,
            Face::Geneva => named("Geneva"),
            Face::LucidaGrande => named(if self.bold { "LucidaGrande-Bold" } else { "LucidaGrande" }),
        };
        // SAFETY: AppKit's constants and Core Text's keys never change. An `NSFont` is a `CTFont` and
        // an `NSNumber` is a `CFNumber`, so both may be read as a `CFType`.
        unsafe {
            let weight = if self.bold { NSFontWeightSemibold } else { NSFontWeightMedium };
            let font = font.unwrap_or_else(|| NSFont::monospacedDigitSystemFontOfSize_weight(size, weight));
            let yes = NSNumber::new_bool(true);
            let attributes = CFDictionary::<CFString, CFType>::from_slices(
                &[kCTFontAttributeName, kCTForegroundColorFromContextAttributeName],
                &[&*Retained::as_ptr(&font).cast(), &*Retained::as_ptr(&yes).cast()],
            );
            let text = CFAttributedString::new(None, Some(&CFString::from_str(text)), Some(attributes.as_opaque()))?;
            Some(CTLine::with_attributed_string(&text))
        }
    }

    /// The width of `text` in points.
    pub fn width(self, text: &str) -> f32 {
        // SAFETY: the bounds that aren't wanted may be null.
        autoreleasepool(|_| self.line(text).map_or(0.0, |line| unsafe { line.typographic_bounds(ptr::null_mut(), ptr::null_mut(), ptr::null_mut()) as f32 }))
    }

    /// Adds `text` to `coverage`, one byte per pixel in rows of `width`. `at` is where its baseline
    /// starts, in points from the top left.
    pub fn draw(self, coverage: &mut [u8], width: usize, scale: f32, at: [f32; 2], text: &str, opacity: f32) {
        if width == 0 {
            return;
        }
        let height = coverage.len() / width;
        autoreleasepool(|_| {
            // SAFETY: `coverage` holds `width * height` bytes and outlives the context.
            let context = unsafe { CGBitmapContextCreate(coverage.as_mut_ptr().cast(), width, height, 8, width, None, CGImageAlphaInfo::Only.0) };
            let (Some(context), Some(line)) = (context, self.line(text)) else { return };
            let to = Some(&*context);
            let scale = CGFloat::from(scale);
            CGContext::scale_ctm(to, scale, scale);
            CGContext::set_alpha(to, opacity.into());
            CGContext::set_text_position(to, at[0].into(), height as CGFloat / scale - CGFloat::from(at[1]));
            // SAFETY: both are alive.
            unsafe { line.draw(&context) };
        });
    }
}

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

/// Whether this is a laptop.
pub fn has_battery() -> bool {
    let Some(info) = IOPSCopyPowerSourcesInfo() else { return false };
    let (kind, battery) = (CFString::from_static_str("Type"), CFString::from_static_str("InternalBattery"));
    // SAFETY: the list holds power sources of `info`, and each one's description is a dictionary
    // with string keys that lives as long as `info`.
    unsafe {
        let Some(sources) = IOPSCopyPowerSourcesList(Some(&info)) else { return false };
        sources.cast_unchecked::<CFType>().iter().any(|source| {
            let about = IOPSGetPowerSourceDescription(Some(&info), Some(&source));
            about.is_some_and(|about| about.cast_unchecked::<CFString, CFType>().get(&kind).is_some_and(|v| *v == **battery))
        })
    }
}

/// The chip's name, such as "Apple M6".
pub fn chip() -> String {
    static CHIP: OnceLock<String> = OnceLock::new();
    CHIP.get_or_init(|| {
        let mut out = [0u8; 64];
        let mut size = out.len();
        // SAFETY: the call writes at most `size` bytes and sets it to how many it wrote.
        let failed = unsafe { libc::sysctlbyname(c"machdep.cpu.brand_string".as_ptr(), out.as_mut_ptr().cast(), &mut size, ptr::null_mut(), 0) } != 0;
        if failed { String::new() } else { String::from_utf8_lossy(&out[..size]).trim_end_matches('\0').to_owned() }
    })
    .clone()
}

/// What `draw` paints with AppKit, as premultiplied RGBA. `draw` measures up from the bottom left.
fn paint([width, height]: [usize; 2], draw: impl FnOnce(&CGContext)) -> Vec<u8> {
    let mut rgba = vec![0u8; width * height * 4];
    // SAFETY: `rgba` holds `width * height` pixels and outlives the context, which nothing keeps.
    let context = unsafe {
        let space = CGColorSpace::with_name(Some(kCGColorSpaceSRGB));
        CGBitmapContextCreate(rgba.as_mut_ptr().cast::<c_void>(), width, height, 8, width * 4, space.as_deref(), CGImageAlphaInfo::PremultipliedLast.0)
    };
    if let Some(context) = context {
        NSGraphicsContext::setCurrentContext(Some(&NSGraphicsContext::graphicsContextWithCGContext_flipped(&context, false)));
        draw(&context);
        NSGraphicsContext::setCurrentContext(None);
    }
    rgba
}

/// An image as RGBA that isn't premultiplied, `side` pixels square.
fn square(image: &NSImage, side: usize) -> Vec<u8> {
    let whole = NSRect::new(NSPoint::ZERO, NSSize::new(side as CGFloat, side as CGFloat));
    let mut rgba = paint([side, side], |_| image.drawInRect(whole));
    for [color @ .., alpha] in rgba.as_chunks_mut::<4>().0 {
        if *alpha != 0 {
            color.iter_mut().for_each(|c| *c = (u32::from(*c) * 255 / u32::from(*alpha)).min(255) as u8);
        }
    }
    rgba
}

/// An SF Symbol of `size` points as RGBA, in black in the middle of `width` by `height` pixels.
pub fn symbol(name: &str, size: f32, pixels: [usize; 2], scale: f32) -> Vec<u8> {
    autoreleasepool(|_| {
        // SAFETY: the weight is a constant of AppKit's.
        let look = unsafe { NSImageSymbolConfiguration::configurationWithPointSize_weight(size.into(), NSFontWeightRegular) };
        let symbol = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None);
        let symbol = symbol.and_then(|s| s.imageWithSymbolConfiguration(&look));
        paint(pixels, |context| {
            let Some(symbol) = symbol else { return };
            let (is, scale) = (symbol.size(), CGFloat::from(scale));
            let [width, height] = pixels.map(|side| side as CGFloat / scale);
            CGContext::scale_ctm(Some(context), scale, scale);
            symbol.drawInRect(NSRect::new(NSPoint::new((width - is.width) / 2.0, (height - is.height) / 2.0), is));
        })
    })
}

/// The picture in a file as RGBA, `side` pixels square. `None` when there isn't one.
pub fn picture(path: &str, side: usize) -> Option<Vec<u8>> {
    autoreleasepool(|_| Some(square(&*NSImage::initWithContentsOfFile(NSImage::alloc(), &NSString::from_str(path))?, side)))
}

fn file_icon(path: &str, side: usize) -> Vec<u8> {
    autoreleasepool(|_| square(&NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(path)), side))
}

/// A process's icon as RGBA, `side` pixels square, which is that of the app it is part of. `None`
/// when the process has gone, or is no app and `app_only` is set.
#[cfg(not(feature = "snapshots"))]
pub fn process_icon(pid: i32, _: &str, app_only: bool, side: usize) -> Option<Vec<u8>> {
    let mut path = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: the call writes at most as many bytes as `path` holds.
    let len = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) };
    let path = String::from_utf8_lossy(&path[..usize::try_from(len).ok().filter(|len| *len > 0)?]);
    match path.find(".app/") {
        Some(at) => Some(file_icon(&path[..at + 4], side)),
        None if app_only => None,
        None => Some(file_icon(&path, side)),
    }
}

/// The made-up processes of a picture have the icons of the apps they are named after.
#[cfg(feature = "snapshots")]
pub fn process_icon(_: i32, name: &str, app_only: bool, side: usize) -> Option<Vec<u8>> {
    let homes = ["/System/Cryptexes/App/System/Applications", "/Applications", "/System/Applications", "/System/Applications/Utilities", "/System/Library/CoreServices"];
    let path = homes.iter().map(|home| format!("{home}/{name}.app")).find(|p| std::path::Path::new(p).exists());
    if path.is_none() && app_only {
        return None;
    }
    Some(file_icon(path.as_deref().unwrap_or("/bin/ls"), side))
}

fn windows() -> Vec<Retained<NSWindow>> {
    MainThreadMarker::new().map(|main| NSApplication::sharedApplication(main).windows().to_vec()).unwrap_or_default()
}

/// The popover is a panel, and the menu bar item's window can't become the main one.
fn is_main_window(window: &NSWindow) -> bool {
    window.canBecomeMainWindow() && !window.isKindOfClass(NSPanel::class())
}

static SQUARE: AtomicBool = AtomicBool::new(false);

fn shape(window: &NSWindow) {
    let now = window.styleMask();
    if !is_main_window(window) || now.contains(NSWindowStyleMask::FullScreen) {
        return;
    }
    // Only a titled window has round corners.
    let mut mask = now;
    mask.set(NSWindowStyleMask::Titled, !SQUARE.load(Ordering::Relaxed));
    if mask != now {
        window.setStyleMask(mask);
    }
}

/// Whether the app's window has square corners, now and whenever it opens. Call it on the main
/// thread.
pub fn square_window(square: bool) {
    static WATCH: Once = Once::new();
    WATCH.call_once(|| {
        let changed = RcBlock::new(|note: NonNull<NSNotification>| {
            // SAFETY: the notification is alive for the call.
            let window = unsafe { note.as_ref() }.object().and_then(|o| o.downcast::<NSWindow>().ok());
            window.iter().for_each(|window| shape(window));
        });
        // SAFETY: AppKit posts both on the main thread, and the block captures nothing.
        unsafe {
            for name in [NSWindowDidBecomeMainNotification, NSWindowDidChangeOcclusionStateNotification] {
                NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(Some(name), None, None, &changed);
            }
        }
    });
    SQUARE.store(square, Ordering::Relaxed);
    windows().iter().for_each(|window| shape(window));
}

/// Whether macOS draws the popover's glass dark whatever the system's appearance. Call it on the
/// main thread.
pub fn dark_popover(dark: bool) {
    // SAFETY: the name is a constant of AppKit's.
    let appearance = if dark { NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua }) } else { None };
    for window in windows().iter().filter(|w| w.isKindOfClass(NSPanel::class())) {
        window.setAppearance(appearance.as_deref());
    }
}

/// Calls `clicked` on the main thread for every mouse press outside the popover, for the life of
/// the app.
pub fn on_outside_click(clicked: fn()) {
    DispatchQueue::main().exec_async(move || {
        let mask = NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown;
        NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask, &RcBlock::new(move |_: NonNull<NSEvent>| clicked()));
        // Inside this app only the main window counts as outside. The status item toggles the
        // popover itself.
        let inside = RcBlock::new(move |event: NonNull<NSEvent>| {
            // SAFETY: the event is alive for the call.
            let window = MainThreadMarker::new().and_then(|main| unsafe { event.as_ref() }.window(main));
            if window.is_some_and(|w| is_main_window(&w)) {
                clicked();
            }
            event.as_ptr()
        });
        // SAFETY: the block returns the event it was given.
        unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &inside) };
    });
}

/// Points from the top left of the first screen.
pub struct Place {
    pub item: [f32; 2],
    pub item_bottom: f32,
    pub screen: [f32; 2],
}

/// Where the menu bar item is, and the left and right of the usable part of its screen. Call it on
/// the main thread.
pub fn status_item_place() -> Option<Place> {
    let main = MainThreadMarker::new()?;
    let class = AnyClass::get(c"NSStatusBarWindow")?;
    let mouse = NSEvent::mouseLocation();
    let under_mouse = |frame: NSRect| {
        let (low, high) = (frame.min(), frame.max());
        (low.x..high.x).contains(&mouse.x) && (low.y..high.y).contains(&mouse.y)
    };
    // With several displays there can be one of these windows per menu bar. The one just clicked wins.
    let mut items = windows();
    items.retain(|w| w.isKindOfClass(class) && w.screen().is_some());
    let window = items.iter().rfind(|w| under_mouse(w.frame())).or(items.first())?;
    // AppKit measures up from the bottom of the first screen; everything else here measures down.
    let height = NSScreen::screens(main).firstObject()?.frame().max().y;
    let (item, screen) = (window.frame(), window.screen()?.visibleFrame());
    Some(Place {
        item: [item.min().x as f32, item.max().x as f32],
        item_bottom: (height - item.min().y) as f32,
        screen: [screen.min().x as f32, screen.max().x as f32],
    })
}
