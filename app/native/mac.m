// The two things Rune doesn't expose: text drawn into our own bitmap for the menu bar, and mouse
// clicks that land outside the popover.
#import <AppKit/AppKit.h>
#include "mac.h"

static CTLineRef make_line(const char *text, double size, int bold, int face) {
    NSString *string = [NSString stringWithUTF8String:text];
    if (string == nil) return NULL;
    NSFontWeight weight = bold ? NSFontWeightSemibold : NSFontWeightMedium;
    NSFont *font = nil;
    if (face == SPO2_OPENMONO) font = [NSFont fontWithName:bold ? @"OpenMono-SemiBold" : @"OpenMono-Regular" size:size];
    if (face == SPO2_GENEVA) font = [NSFont fontWithName:@"Geneva" size:size];
    if (font == nil) font = [NSFont monospacedDigitSystemFontOfSize:size weight:weight];
    NSDictionary *attributes = @{
        (__bridge id)kCTFontAttributeName : font,
        (__bridge id)kCTForegroundColorFromContextAttributeName : @YES,
    };
    NSAttributedString *line = [[NSAttributedString alloc] initWithString:string attributes:attributes];
    return CTLineCreateWithAttributedString((__bridge CFAttributedStringRef)line);
}

void spo2_font_add(const uint8_t *bytes, size_t count) {
    CGDataProviderRef data = CGDataProviderCreateWithData(NULL, bytes, count, NULL);
    CGFontRef font = CGFontCreateWithDataProvider(data);
    // Deprecated, but its replacements can't make a font in memory findable by name.
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
    if (font != NULL) CTFontManagerRegisterGraphicsFont(font, NULL);
#pragma clang diagnostic pop
    CGFontRelease(font);
    CGDataProviderRelease(data);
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

bool spo2_status_item_place(double place[6]) {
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
    place[5] = height - NSMinY(screen);
    return true;
}
