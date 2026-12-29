//! What Rune doesn't expose: text drawn into our own bitmap for the menu bar, the system's symbols
//! and icons, square windows, and mouse clicks that land outside the popover.

use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Once, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use block2::{DynBlock, RcBlock};
use dispatch2::{_dispatch_source_type_signal, DispatchObject, DispatchQueue, DispatchSource};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, ClassType, MainThreadMarker, define_class, msg_send};
use objc2_app_kit::{
    NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication,
    NSApplicationDidChangeScreenParametersNotification, NSEvent, NSEventMask, NSFont, NSFontWeightMedium,
    NSFontWeightRegular, NSFontWeightSemibold, NSGraphicsContext, NSImage, NSImageSymbolConfiguration, NSPanel, NSScreen, NSWindow,
    NSWindowDidBecomeMainNotification, NSWindowDidChangeOcclusionStateNotification, NSWindowStyleMask, NSWorkspace,
    NSWorkspaceDidWakeNotification, NSWorkspaceWillSleepNotification,
};
use objc2_core_foundation::{CFAttributedString, CFDictionary, CFRetained, CFString, CFType, CGFloat};
use objc2_core_graphics::{CGBitmapContextCreate, CGColorSpace, CGContext, CGImageAlphaInfo, kCGColorSpaceSRGB};
use objc2_core_text::{CTLine, kCTFontAttributeName, kCTForegroundColorFromContextAttributeName};
use objc2_foundation::{
    NSArray, NSBundle, NSCalendar, NSData, NSDate, NSDateFormatter, NSDateFormatterStyle, NSDistributedNotificationCenter, NSError,
    NSNotification, NSNotificationCenter, NSNotificationName, NSNumber, NSPoint, NSRect, NSSize, NSString, NSTimeZone,
};
use objc2_io_kit::{IOPSCopyPowerSourcesInfo, IOPSCopyPowerSourcesList, IOPSGetPowerSourceDescription};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotification, UNNotificationDefaultActionIdentifier,
    UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse, UNNotificationSettings, UNNotificationSound,
    UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};

/// The system font, as the rest of the menu bar is written.
#[derive(Clone, Copy)]
pub struct Font {
    pub size: f32,
    pub bold: bool,
}

impl Font {
    fn line(self, text: &str) -> Option<CFRetained<CTLine>> {
        // SAFETY: AppKit's constants and Core Text's keys never change. An `NSFont` is a `CTFont` and
        // an `NSNumber` is a `CFNumber`, so both may be read as a `CFType`.
        unsafe {
            let weight = if self.bold { NSFontWeightSemibold } else { NSFontWeightMedium };
            let font = NSFont::monospacedDigitSystemFontOfSize_weight(self.size.into(), weight);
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

/// An SVG as RGBA, `side` pixels square.
pub fn glyph(svg: &str, side: usize) -> Vec<u8> {
    autoreleasepool(|_| match NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(svg.as_bytes())) {
        Some(image) => square(&image, side),
        None => vec![0; side * side * 4],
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
static ROLLED_UP: AtomicBool = AtomicBool::new(false);

fn shape(window: &NSWindow) {
    let now = window.styleMask();
    if !is_main_window(window) || now.contains(NSWindowStyleMask::FullScreen) {
        return;
    }
    // Only a titled window has round corners.
    let mut mask = now;
    mask.set(NSWindowStyleMask::Titled, !SQUARE.load(Ordering::Relaxed));
    mask.set(NSWindowStyleMask::Resizable, !ROLLED_UP.load(Ordering::Relaxed));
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

/// Whether the app's window is only its title bar. macOS then stops resizing it, as the corners it
/// would be pulled by lie over the title bar's boxes. Call it on the main thread.
pub fn roll_up_window(up: bool) {
    ROLLED_UP.store(up, Ordering::Relaxed);
    windows().iter().for_each(|window| shape(window));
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
    /// How far right of the item's middle the pointer is, if it is on the item.
    pub pointer: Option<f32>,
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
        pointer: under_mouse(item).then(|| (mouse.x - item.mid().x) as f32),
    })
}

static DARK_MENU_BAR: AtomicBool = AtomicBool::new(false);

/// Whether the menu bar was dark when [`check_menu_bar`] last looked.
pub fn dark_menu_bar() -> bool { DARK_MENU_BAR.load(Ordering::Relaxed) }

/// Calls `changed` if the menu bar has turned dark or light.
pub fn check_menu_bar(changed: fn()) {
    DispatchQueue::main().exec_async(move || {
        let Some(main) = MainThreadMarker::new() else { return };
        let item = AnyClass::get(c"NSStatusBarWindow").and_then(|class| windows().into_iter().find(|w| w.isKindOfClass(class)));
        let look = item.map_or_else(|| NSApplication::sharedApplication(main).effectiveAppearance(), |w| w.effectiveAppearance());
        // SAFETY: AppKit's constants never change.
        let (light, dark) = unsafe { (NSAppearanceNameAqua, NSAppearanceNameDarkAqua) };
        let best = look.bestMatchFromAppearancesWithNames(&NSArray::from_slice(&[light, dark]));
        let is_dark = best.is_some_and(|best| best.isEqualToString(dark));
        if DARK_MENU_BAR.swap(is_dark, Ordering::Relaxed) != is_dark {
            changed();
        }
    });
}

/// Calls these when the Mac goes to sleep, wakes and is unlocked, and when the menu bar turns dark or light.
pub fn watch_system(on_sleep: fn(), on_wake: fn(), on_unlock: fn(), on_menu_bar: fn()) {
    fn observe(center: &NSNotificationCenter, name: &NSNotificationName, then: impl Fn() + 'static) {
        let then = RcBlock::new(move |_: NonNull<NSNotification>| then());
        // SAFETY: the center keeps the block, and AppKit posts all of these on the main thread.
        unsafe { center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &then) };
    }
    check_menu_bar(on_menu_bar);
    observe(&NSDistributedNotificationCenter::defaultCenter(), &NSString::from_str("com.apple.screenIsUnlocked"), on_unlock);
    let (workspace, app) = (NSWorkspace::sharedWorkspace().notificationCenter(), NSNotificationCenter::defaultCenter());
    // SAFETY: AppKit's constants never change.
    unsafe {
        observe(&workspace, NSWorkspaceWillSleepNotification, on_sleep);
        observe(&workspace, NSWorkspaceDidWakeNotification, move || {
            on_wake();
            check_menu_bar(on_menu_bar);
        });
        for name in [NSApplicationDidChangeScreenParametersNotification, NSWindowDidChangeOcclusionStateNotification] {
            observe(&app, name, move || check_menu_bar(on_menu_bar));
        }
    }
}

/// Runs `then` on SIGTERM, which an update quits the app with.
pub fn catch_sigterm(then: fn()) {
    // Not `SIG_IGN`: every `ssh` started later would inherit that and could no longer be stopped.
    extern "C" fn caught(_: i32) {}
    let block = RcBlock::new(then);
    // SAFETY: the handler does nothing, a signal source takes a signal's number and no mask, and it
    // keeps the block.
    unsafe {
        libc::signal(libc::SIGTERM, caught as *const () as libc::sighandler_t);
        let kind = (&raw const _dispatch_source_type_signal).cast_mut();
        let source = DispatchSource::new(kind, libc::SIGTERM as usize, 0, Some(DispatchQueue::main()));
        source.set_event_handler_with_block(RcBlock::as_ptr(&block));
        source.activate();
        std::mem::forget(source);
    }
}

/// What macOS says about SpO2 posting notifications.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NotificationPermission {
    /// Not yet checked or not yet asked.
    #[default]
    Unknown,
    Allowed,
    Denied,
    /// Running outside an app bundle (such as `cargo run`), where `UNUserNotificationCenter` is unavailable.
    Unavailable,
}

static ON_NOTIFICATION_CLICK: OnceLock<fn()> = OnceLock::new();

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "SpO2NotificationDelegate"]
    struct NotificationDelegate;

    unsafe impl NSObjectProtocol for NotificationDelegate {}

    unsafe impl UNUserNotificationCenterDelegate for NotificationDelegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            completion: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            completion.call((
                UNNotificationPresentationOptions::Banner
                    | UNNotificationPresentationOptions::List
                    | UNNotificationPresentationOptions::Sound,
            ));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            completion: &DynBlock<dyn Fn()>,
        ) {
            // SAFETY: `UNNotificationDefaultActionIdentifier` is an immutable framework constant.
            let clicked = response.actionIdentifier().isEqualToString(unsafe { UNNotificationDefaultActionIdentifier });
            if clicked && let Some(&on_click) = ON_NOTIFICATION_CLICK.get() {
                DispatchQueue::main().exec_async(on_click);
            }
            completion.call(());
        }
    }
);

impl NotificationDelegate {
    fn new() -> Retained<Self> {
        let this = Self::alloc().set_ivars(());
        // SAFETY: `NSObject::init` initializes the superclass with empty ivars.
        unsafe { msg_send![super(this), init] }
    }
}

/// `UNUserNotificationCenter` raises an Objective-C exception outside a `.app` bundle.
fn notification_center() -> Option<Retained<UNUserNotificationCenter>> {
    let bundle = NSBundle::mainBundle();
    bundle.bundleIdentifier()?;
    bundle.bundlePath().to_string().ends_with(".app").then(UNUserNotificationCenter::currentNotificationCenter)
}

/// Installs the delegate that shows banners while SpO2 is active and runs `on_click` when one is clicked.
pub fn setup_notifications(on_click: fn()) {
    static INIT: Once = Once::new();
    let _ = ON_NOTIFICATION_CLICK.set(on_click);
    INIT.call_once(|| {
        let Some(center) = notification_center() else { return };
        let delegate = NotificationDelegate::new();
        center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        // `setDelegate` holds a weak reference; the delegate lives for the rest of the process.
        std::mem::forget(delegate);
    });
}

/// Reads macOS's current notification permission without prompting.
pub fn check_notifications(done: impl Fn(NotificationPermission) + 'static) {
    let Some(center) = notification_center() else { return };
    let block = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
        // SAFETY: macOS passes a valid `UNNotificationSettings` for the duration of the callback.
        let status = unsafe { settings.as_ref() }.authorizationStatus();
        let permission = match status {
            UNAuthorizationStatus::Authorized | UNAuthorizationStatus::Provisional | UNAuthorizationStatus::Ephemeral => {
                NotificationPermission::Allowed
            }
            UNAuthorizationStatus::Denied => NotificationPermission::Denied,
            _ => NotificationPermission::Unknown,
        };
        done(permission);
    });
    center.getNotificationSettingsWithCompletionHandler(&block);
}

/// Asks macOS for notification permission, then calls `done` with the answer.
pub fn request_notifications(done: impl Fn(NotificationPermission) + Send + 'static) {
    let Some(center) = notification_center() else {
        DispatchQueue::main().exec_async(move || done(NotificationPermission::Unavailable));
        return;
    };
    let options = UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound;
    let block = RcBlock::new(move |granted: Bool, error: *mut NSError| {
        if !error.is_null() {
            // SAFETY: macOS passes a valid `NSError` when non-null.
            let err = unsafe { &*error };
            eprintln!("spo2: notification permission failed: {err}");
        }
        done(if granted.as_bool() { NotificationPermission::Allowed } else { NotificationPermission::Denied });
    });
    center.requestAuthorizationWithOptions_completionHandler(options, &block);
}

/// Posts one local macOS notification. Does nothing outside an app bundle.
pub fn post_notification(id: &str, title: &str, body: Option<&str>) {
    autoreleasepool(|_| {
        let Some(center) = notification_center() else { return };
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(title));
        if let Some(body) = body.filter(|b| !b.is_empty()) {
            content.setBody(&NSString::from_str(body));
        }
        content.setSound(Some(&UNNotificationSound::defaultSound()));
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&NSString::from_str(id), &content, None);
        let done = RcBlock::new(|error: *mut NSError| {
            if !error.is_null() {
                // SAFETY: macOS passes a valid `NSError` when non-null.
                let err = unsafe { &*error };
                eprintln!("spo2: can't post notification: {err}");
            }
        });
        center.addNotificationRequest_withCompletionHandler(&request, Some(&done));
    });
}
