// What Rune doesn't expose: text drawn into our own bitmap for the menu bar, the system's symbols and
// icons, square windows, and mouse clicks that land outside the popover.
#import <AppKit/AppKit.h>
#import <IOKit/ps/IOPowerSources.h>
#import <IOKit/ps/IOPSKeys.h>
#include <libproc.h>
#include <sys/sysctl.h>
#include "mac.h"

static CTLineRef make_line(const char *text, double size, int bold, int face) {
    NSString *string = [NSString stringWithUTF8String:text];
    if (string == nil) return NULL;
    NSFontWeight weight = bold ? NSFontWeightSemibold : NSFontWeightMedium;
    NSFont *font = nil;
    if (face == SPO2_GENEVA) font = [NSFont fontWithName:@"Geneva" size:size];
    if (face == SPO2_LUCIDA_GRANDE) font = [NSFont fontWithName:bold ? @"LucidaGrande-Bold" : @"LucidaGrande" size:size];
    if (font == nil) font = [NSFont monospacedDigitSystemFontOfSize:size weight:weight];
    NSDictionary *attributes = @{
        (__bridge id)kCTFontAttributeName : font,
        (__bridge id)kCTForegroundColorFromContextAttributeName : @YES,
    };
    NSAttributedString *line = [[NSAttributedString alloc] initWithString:string attributes:attributes];
    return CTLineCreateWithAttributedString((__bridge CFAttributedStringRef)line);
}

double spo2_text_width(const char *text, double size, int bold, int face) {
    @autoreleasepool {
        CTLineRef line = make_line(text, size, bold, face);
        if (line == NULL) return 0;
        double width = CTLineGetTypographicBounds(line, NULL, NULL, NULL);
        CFRelease(line);
        return width;
    }
}

// Adds text to a one-byte-per-pixel coverage buffer. `x` and `baseline` are points from the top left.
void spo2_text_draw(uint8_t *alpha, int width, int height, double scale, double x, double baseline,
                    const char *text, double size, int bold, int face, double opacity) {
    @autoreleasepool {
        CGContextRef context = CGBitmapContextCreate(alpha, width, height, 8, width, NULL,
                                                     (CGBitmapInfo)kCGImageAlphaOnly);
        if (context == NULL) return;
        CTLineRef line = make_line(text, size, bold, face);
        if (line != NULL) {
            CGContextScaleCTM(context, scale, scale);
            CGContextSetAlpha(context, opacity);
            CGContextSetTextPosition(context, x, height / scale - baseline);
            CTLineDraw(line, context);
            CFRelease(line);
        }
        CGContextRelease(context);
    }
}

void spo2_short_time(double unix_secs, char *out, size_t size) {
    @autoreleasepool {
        NSDate *date = [NSDate dateWithTimeIntervalSince1970:unix_secs];
        NSDateFormatter *formatter = [NSDateFormatter new];
        formatter.timeStyle = NSDateFormatterShortStyle;
        if (![NSCalendar.currentCalendar isDateInToday:date]) {
            formatter.dateStyle = NSDateFormatterShortStyle;
            formatter.doesRelativeDateFormatting = YES;
        }
        NSString *time = [formatter stringFromDate:date];
        strlcpy(out, time.UTF8String ?: "", size);
    }
}

void spo2_on_outside_click(void (*clicked)(void)) {
    dispatch_async(dispatch_get_main_queue(), ^{
        NSEventMask mask = NSEventMaskLeftMouseDown | NSEventMaskRightMouseDown;
        [NSEvent addGlobalMonitorForEventsMatchingMask:mask handler:^(NSEvent *event) {
            (void)event;
            clicked();
        }];
        // Inside this app only the main window counts as outside. The popover is a panel, and the
        // status item toggles the popover itself.
        [NSEvent addLocalMonitorForEventsMatchingMask:mask handler:^NSEvent *(NSEvent *event) {
            if (event.window.canBecomeMainWindow && ![event.window isKindOfClass:[NSPanel class]]) clicked();
            return event;
        }];
    });
}

bool spo2_status_item_place(double place[5]) {
    // With several displays there can be one of these windows per menu bar. The one just clicked wins.
    NSWindow *window = nil;
    for (NSWindow *candidate in NSApp.windows) {
        if (![candidate isKindOfClass:NSClassFromString(@"NSStatusBarWindow")] || candidate.screen == nil) continue;
        if (window == nil || NSPointInRect(NSEvent.mouseLocation, candidate.frame)) window = candidate;
    }
    if (window == nil) return false;
    // AppKit measures up from the bottom of the first screen; everything else here measures down.
    double height = NSMaxY(NSScreen.screens.firstObject.frame);
    NSRect item = window.frame, screen = window.screen.visibleFrame;
    place[0] = NSMinX(item);
    place[1] = NSMaxX(item);
    place[2] = height - NSMinY(item);
    place[3] = NSMinX(screen);
    place[4] = NSMaxX(screen);
    return true;
}

// A bitmap to draw AppKit images into, which becomes the current one.
static CGContextRef begin_image(uint8_t *rgba, int width, int height) {
    CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef context = CGBitmapContextCreate(rgba, width, height, 8, width * 4, space,
                                                 (CGBitmapInfo)kCGImageAlphaPremultipliedLast);
    CGColorSpaceRelease(space);
    NSGraphicsContext.currentContext = [NSGraphicsContext graphicsContextWithCGContext:context flipped:NO];
    return context;
}

static void end_image(CGContextRef context) {
    NSGraphicsContext.currentContext = nil;
    CGContextRelease(context);
}

void spo2_symbol_draw(uint8_t *rgba, int width, int height, double scale, const char *name, double size) {
    @autoreleasepool {
        NSImage *symbol = [NSImage imageWithSystemSymbolName:@(name) accessibilityDescription:nil];
        symbol = [symbol imageWithSymbolConfiguration:
            [NSImageSymbolConfiguration configurationWithPointSize:size weight:NSFontWeightRegular]];
        CGContextRef context = begin_image(rgba, width, height);
        CGContextScaleCTM(context, scale, scale);
        NSSize is = symbol.size;
        [symbol drawInRect:NSMakeRect((width / scale - is.width) / 2, (height / scale - is.height) / 2, is.width, is.height)];
        end_image(context);
    }
}

static void unmultiply(uint8_t *rgba, int side) {
    for (uint8_t *p = rgba; p < rgba + side * side * 4; p += 4)
        for (int i = 0; i < 3 && p[3] != 0; i++) p[i] = (uint8_t)MIN(255, p[i] * 255 / p[3]);
}

bool spo2_picture_draw(const char *path, uint8_t *rgba, int side) {
    @autoreleasepool {
        NSImage *picture = [[NSImage alloc] initWithContentsOfFile:@(path)];
        if (picture == nil) return false;
        CGContextRef context = begin_image(rgba, side, side);
        [picture drawInRect:NSMakeRect(0, 0, side, side)];
        end_image(context);
        unmultiply(rgba, side);
        return true;
    }
}

void spo2_file_icon(const char *path, uint8_t *rgba, int side) {
    @autoreleasepool {
        CGContextRef context = begin_image(rgba, side, side);
        [[NSWorkspace.sharedWorkspace iconForFile:@(path)] drawInRect:NSMakeRect(0, 0, side, side)];
        end_image(context);
        unmultiply(rgba, side);
    }
}

bool spo2_process_icon(int32_t pid, bool app_only, uint8_t *rgba, int side) {
    char path[PROC_PIDPATHINFO_MAXSIZE];
    if (proc_pidpath(pid, path, sizeof path) <= 0) return false;
    char *bundle = strstr(path, ".app/");
    if (bundle != NULL) bundle[4] = 0;
    else if (app_only) return false;
    spo2_file_icon(path, rgba, side);
    return true;
}

static bool square_window;

static void shape_window(NSWindow *window) {
    if ([window isKindOfClass:NSPanel.class] || !window.canBecomeMainWindow) return;
    NSWindowStyleMask mask = window.styleMask;
    if (mask & NSWindowStyleMaskFullScreen) return;
    // Only a titled window has round corners.
    mask = square_window ? mask & ~NSWindowStyleMaskTitled : mask | NSWindowStyleMaskTitled;
    if (mask != window.styleMask) window.styleMask = mask;
}

void spo2_square_window(bool square) {
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        for (NSNotificationName name in @[ NSWindowDidBecomeMainNotification, NSWindowDidChangeOcclusionStateNotification ])
            [NSNotificationCenter.defaultCenter addObserverForName:name object:nil queue:nil usingBlock:^(NSNotification *note) {
                shape_window(note.object);
            }];
    });
    square_window = square;
    for (NSWindow *window in NSApp.windows) shape_window(window);
}

void spo2_dark_popover(bool dark) {
    NSAppearance *appearance = dark ? [NSAppearance appearanceNamed:NSAppearanceNameDarkAqua] : nil;
    for (NSWindow *window in NSApp.windows)
        if ([window isKindOfClass:NSPanel.class]) window.appearance = appearance;
}

double spo2_utc_offset(double unix_secs) {
    return [NSTimeZone.localTimeZone secondsFromGMTForDate:[NSDate dateWithTimeIntervalSince1970:unix_secs]];
}

void spo2_tick_name(double unix_secs, bool day, char *out, size_t size) {
    @autoreleasepool {
        NSDateFormatter *formatter = [NSDateFormatter new];
        [formatter setLocalizedDateFormatFromTemplate:day ? @"EEE" : @"j"];
        strlcpy(out, [formatter stringFromDate:[NSDate dateWithTimeIntervalSince1970:unix_secs]].UTF8String ?: "", size);
    }
}

void spo2_chip(char *out, size_t size) {
    sysctlbyname("machdep.cpu.brand_string", out, &size, NULL, 0);
}

bool spo2_has_battery(void) {
    CFTypeRef info = IOPSCopyPowerSourcesInfo();
    NSArray *sources = CFBridgingRelease(IOPSCopyPowerSourcesList(info));
    bool found = false;
    for (id source in sources) {
        NSDictionary *about = (__bridge NSDictionary *)IOPSGetPowerSourceDescription(info, (__bridge CFTypeRef)source);
        found |= [about[@kIOPSTypeKey] isEqual:@kIOPSInternalBatteryType];
    }
    if (info != NULL) CFRelease(info);
    return found;
}
