// Raw counters from the Apple frameworks that answer in CoreFoundation objects or Mach out-of-line
// memory. No rates, averages or units are worked out here: engine/*.blood does that.
//
// IOReport and the SMC selector are undocumented. Every call degrades to "no reading" when a
// macOS release or chip doesn't answer it.
#include <CoreFoundation/CoreFoundation.h>
#include <IOKit/IOKitLib.h>
#include <mach/mach.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <time.h>

enum { MAX_CPU = 64, STATES = 32, CLOCK_ROWS = 3 };

typedef struct IOReportSubscription *IOReportSubscriptionRef;
extern CFDictionaryRef IOReportCopyChannelsInGroup(CFStringRef, CFStringRef, uint64_t, uint64_t, uint64_t);
extern void IOReportMergeChannels(CFDictionaryRef, CFDictionaryRef, CFTypeRef);
extern IOReportSubscriptionRef IOReportCreateSubscription(void *, CFMutableDictionaryRef, CFMutableDictionaryRef *, uint64_t, CFTypeRef);
extern CFDictionaryRef IOReportCreateSamples(IOReportSubscriptionRef, CFMutableDictionaryRef, CFTypeRef);
extern CFDictionaryRef IOReportCreateSamplesDelta(CFDictionaryRef, CFDictionaryRef, CFTypeRef);
extern CFStringRef IOReportChannelGetGroup(CFDictionaryRef);
extern CFStringRef IOReportChannelGetChannelName(CFDictionaryRef);
extern CFStringRef IOReportChannelGetUnitLabel(CFDictionaryRef);
extern int64_t IOReportSimpleGetIntegerValue(CFDictionaryRef, int32_t);
extern int32_t IOReportStateGetCount(CFDictionaryRef);
extern CFStringRef IOReportStateGetNameForIndex(CFDictionaryRef, int32_t);
extern int64_t IOReportStateGetResidency(CFDictionaryRef, int32_t);

static struct {
    bool opened;
    int32_t cpus;
    uint8_t kinds[MAX_CPU];
    IOReportSubscriptionRef subscription;
    CFMutableDictionaryRef channels;
    CFDictionaryRef last;
    io_connect_t smc;
} g;

static void text(CFStringRef s, char *out, size_t n) {
    out[0] = 0;
    if (s && !CFStringGetCString(s, out, (CFIndex)n, kCFStringEncodingUTF8)) out[0] = 0;
}

static bool number(CFDictionaryRef d, CFStringRef key, int64_t *out) {
    CFTypeRef v = d ? CFDictionaryGetValue(d, key) : NULL;
    if (!v) return false;
    if (CFGetTypeID(v) == CFBooleanGetTypeID()) {
        *out = CFBooleanGetValue(v);
        return true;
    }
    return CFGetTypeID(v) == CFNumberGetTypeID() && CFNumberGetValue(v, kCFNumberSInt64Type, out);
}

static CFMutableDictionaryRef properties(io_registry_entry_t e) {
    CFMutableDictionaryRef d = NULL;
    return IORegistryEntryCreateCFProperties(e, &d, kCFAllocatorDefault, 0) == KERN_SUCCESS ? d : NULL;
}

// Core kinds by logical CPU id, from the device tree's `cluster-type`.
static void read_topology(void) {
    natural_t n = 0;
    processor_info_array_t info = NULL;
    mach_msg_type_number_t count = 0;
    if (host_processor_info(mach_host_self(), PROCESSOR_CPU_LOAD_INFO, &n, &info, &count) == KERN_SUCCESS)
        vm_deallocate(mach_task_self(), (vm_address_t)info, count * sizeof(integer_t));
    g.cpus = n > MAX_CPU ? MAX_CPU : (int32_t)n;
    memset(g.kinds, 'P', sizeof g.kinds);
    io_registry_entry_t cpus = IORegistryEntryFromPath(kIOMainPortDefault, "IODeviceTree:/cpus");
    if (!cpus) return;
    io_iterator_t it = 0;
    if (IORegistryEntryGetChildIterator(cpus, "IODeviceTree", &it) == KERN_SUCCESS) {
        for (io_registry_entry_t c; (c = IOIteratorNext(it)); IOObjectRelease(c)) {
            CFMutableDictionaryRef d = properties(c);
            int64_t id = -1;
            CFTypeRef kind = d ? CFDictionaryGetValue(d, CFSTR("cluster-type")) : NULL;
            if (number(d, CFSTR("logical-cpu-id"), &id) && id >= 0 && id < g.cpus && kind &&
                CFGetTypeID(kind) == CFDataGetTypeID() && CFDataGetLength(kind) > 0)
                g.kinds[id] = CFDataGetBytePtr(kind)[0];
            if (d) CFRelease(d);
        }
        IOObjectRelease(it);
    }
    IOObjectRelease(cpus);
}

static void open_reports(void) {
    CFDictionaryRef groups[3] = {
        IOReportCopyChannelsInGroup(CFSTR("Energy Model"), NULL, 0, 0, 0),
        IOReportCopyChannelsInGroup(CFSTR("CPU Stats"), CFSTR("CPU Core Performance States"), 0, 0, 0),
        IOReportCopyChannelsInGroup(CFSTR("GPU Stats"), CFSTR("GPU Performance States"), 0, 0, 0),
    };
    CFMutableDictionaryRef all = NULL;
    for (int i = 0; i < 3; i++) {
        if (!groups[i]) continue;
        if (!all) all = CFDictionaryCreateMutableCopy(NULL, 0, groups[i]);
        else IOReportMergeChannels(all, groups[i], NULL);
        CFRelease(groups[i]);
    }
    if (!all) return;
    CFMutableDictionaryRef subscribed = NULL;
    g.subscription = IOReportCreateSubscription(NULL, all, &subscribed, 0, NULL);
    if (subscribed) CFRelease(subscribed);
    g.channels = all;
    if (g.subscription) g.last = IOReportCreateSamples(g.subscription, g.channels, NULL);
}

// Fills one kind letter ('E', 'P', 'M', ...) per logical CPU and returns how many there are.
int32_t spo2_shim_open(uint8_t *kinds, size_t n) {
    if (!g.opened) {
        g.opened = true;
        read_topology();
        open_reports();
        io_service_t s = IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching("AppleSMC"));
        if (s) {
            if (IOServiceOpen(s, mach_task_self(), 0, &g.smc) != KERN_SUCCESS) g.smc = 0;
            IOObjectRelease(s);
        }
    }
    for (size_t i = 0; i < n && i < (size_t)g.cpus; i++) kinds[i] = g.kinds[i];
    return g.cpus;
}

uint32_t spo2_shim_host(void) { return mach_host_self(); }

uint64_t spo2_shim_now(void) { return clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW); }

// user, system, idle, nice ticks for each logical CPU.
int32_t spo2_shim_ticks(uint32_t *out, size_t n, uint32_t host) {
    natural_t cpus = 0;
    processor_info_array_t info = NULL;
    mach_msg_type_number_t count = 0;
    if (host_processor_info(host, PROCESSOR_CPU_LOAD_INFO, &cpus, &info, &count) != KERN_SUCCESS) return 0;
    size_t want = count < n ? count : n;
    for (size_t i = 0; i < want; i++) out[i] = (uint32_t)info[i];
    vm_deallocate(mach_task_self(), (vm_address_t)info, count * sizeof(integer_t));
    return (int32_t)(want / 4);
}

// Row 0: efficiency cores, row 1: performance cores, row 2: GPU. Values are as the device tree
// stores them (Hz on older chips, kHz for newer CPU tables); 0 ends a row.
int32_t spo2_shim_clocks(uint32_t *out, size_t n) {
    static const CFStringRef names[CLOCK_ROWS] = {
        CFSTR("voltage-states1-sram"), CFSTR("voltage-states5-sram"), CFSTR("voltage-states9-sram")};
    if (n < CLOCK_ROWS * STATES) return 0;
    // The tables sit on the power manager node, or on its `pmgr-child` from the M6.
    static const char *const nodes[] = {"IODeviceTree:/arm-io/pmgr", "IODeviceTree:/arm-io/pmgr-child"};
    int32_t rows = 0;
    for (size_t p = 0; p < sizeof nodes / sizeof *nodes; p++) {
        io_registry_entry_t node = IORegistryEntryFromPath(kIOMainPortDefault, nodes[p]);
        if (!node) continue;
        for (int r = 0; r < CLOCK_ROWS; r++) {
            CFTypeRef d = out[r * STATES] ? NULL : IORegistryEntryCreateCFProperty(node, names[r], NULL, 0);
            if (!d) continue;
            if (CFGetTypeID(d) == CFDataGetTypeID()) {
                const uint8_t *b = CFDataGetBytePtr(d);
                int k = 0;
                for (CFIndex i = 0; i + 8 <= CFDataGetLength(d) && k < STATES; i += 8) {
                    uint32_t v;
                    memcpy(&v, b + i, 4);
                    if (v) out[r * STATES + k++] = v;
                }
                rows++;
            }
            CFRelease(d);
        }
        IOObjectRelease(node);
    }
    return rows;
}

// Time in each performance state since the previous call: `STATES` slots per CPU then one row for
// the GPU. Slot 0 is all idle time; active state k is slot k + 1. `energy` takes the CPU and
// GPU energy in nanojoules over the same span, or -1 where the chip has no channel.
int32_t spo2_shim_report(uint64_t *out, size_t n, int64_t *energy, size_t energy_n) {
    size_t rows = (size_t)g.cpus + 1;
    if (!g.subscription || n < rows * STATES || energy_n < 2) return 0;
    CFDictionaryRef now = IOReportCreateSamples(g.subscription, g.channels, NULL);
    if (!now) return 0;
    CFDictionaryRef delta = g.last ? IOReportCreateSamplesDelta(g.last, now, NULL) : NULL;
    if (g.last) CFRelease(g.last);
    g.last = now;
    if (!delta) return 0;
    energy[0] = energy[1] = -1;
    bool seen[MAX_CPU] = {false};
    CFArrayRef list = CFDictionaryGetValue(delta, CFSTR("IOReportChannels"));
    for (CFIndex i = 0; list && i < CFArrayGetCount(list); i++) {
        CFDictionaryRef ch = CFArrayGetValueAtIndex(list, i);
        char group[32], name[64];
        text(IOReportChannelGetGroup(ch), group, sizeof group);
        text(IOReportChannelGetChannelName(ch), name, sizeof name);
        if (strcmp(group, "Energy Model") == 0) {
            int slot = strcmp(name, "CPU Energy") == 0 ? 0 : strcmp(name, "GPU Energy") == 0 ? 1 : -1;
            if (slot < 0) continue;
            char unit[16];
            text(IOReportChannelGetUnitLabel(ch), unit, sizeof unit);
            int64_t scale = strncmp(unit, "mJ", 2) == 0 ? 1000000 : strncmp(unit, "uJ", 2) == 0 ? 1000 : 1;
            energy[slot] = IOReportSimpleGetIntegerValue(ch, 0) * scale;
            continue;
        }
        size_t row;
        if (strcmp(name, "GPUPH") == 0) {
            row = (size_t)g.cpus;
        } else {
            // "PACC0_MCPU2": the letter before "CPU" is the core kind; the nth channel of a kind is
            // the nth logical CPU of that kind.
            char *cpu = strstr(name, "CPU");
            if (strcmp(group, "CPU Stats") != 0 || !cpu || cpu == name) continue;
            int32_t c = 0;
            while (c < g.cpus && (seen[c] || g.kinds[c] != (uint8_t)cpu[-1])) c++;
            if (c == g.cpus) continue;
            seen[c] = true;
            row = (size_t)c;
        }
        int32_t states = IOReportStateGetCount(ch);
        size_t slot = 1;
        for (int32_t s = 0; s < states; s++) {
            char state[24];
            text(IOReportStateGetNameForIndex(ch, s), state, sizeof state);
            int64_t t = IOReportStateGetResidency(ch, s);
            uint64_t time = t > 0 ? (uint64_t)t : 0;
            if (strcmp(state, "IDLE") == 0 || strcmp(state, "DOWN") == 0 || strcmp(state, "OFF") == 0)
                out[row * STATES] += time;
            else if (slot < STATES)
                out[row * STATES + slot++] = time;
        }
    }
    CFRelease(delta);
    return (int32_t)rows;
}

typedef struct {
    uint32_t key;
    uint8_t version[6];
    uint8_t limits[16];
    struct { uint32_t size, type; uint8_t attributes; } info;
    uint8_t result, status, command;
    uint32_t index;
    uint8_t bytes[32];
} SmcCall;
_Static_assert(sizeof(SmcCall) == 80, "the SMC driver checks this size");

static bool smc(SmcCall *in, SmcCall *out) {
    size_t n = sizeof *out;
    memset(out, 0, sizeof *out);
    return g.smc && IOConnectCallStructMethod(g.smc, 2, in, sizeof *in, out, &n) == KERN_SUCCESS && out->result == 0;
}

// The name of the SMC key at `index`, or 0 past the end.
uint32_t spo2_shim_smc_name(uint32_t index) {
    SmcCall in = {.command = 8, .index = index}, out;
    return smc(&in, &out) ? out.key : 0;
}

// Reads one key's bytes. Returns its type code, or 0 without a reading.
uint32_t spo2_shim_smc_read(uint32_t key, uint8_t *bytes, size_t n) {
    SmcCall in = {.key = key, .command = 9}, out;
    if (!smc(&in, &out)) return 0;
    uint32_t type = out.info.type, size = out.info.size;
    in = (SmcCall){.key = key, .command = 5, .info = {.size = size}};
    if (!smc(&in, &out)) return 0;
    for (size_t i = 0; i < n; i++) bytes[i] = i < size && i < sizeof out.bytes ? out.bytes[i] : 0;
    return type;
}

// Sums a pair of counters over every service of a class, from a nested statistics dictionary.
static int32_t sum_stats(const char *class, CFStringRef dict, CFStringRef a, CFStringRef b, int64_t out[2]) {
    io_iterator_t it = 0;
    int32_t found = 0;
    if (IOServiceGetMatchingServices(kIOMainPortDefault, IOServiceMatching(class), &it) != KERN_SUCCESS) return 0;
    for (io_registry_entry_t e; (e = IOIteratorNext(it)); IOObjectRelease(e)) {
        CFTypeRef d = IORegistryEntryCreateCFProperty(e, dict, NULL, 0);
        if (!d) continue;
        int64_t x = 0, y = 0;
        if (CFGetTypeID(d) == CFDictionaryGetTypeID() && number(d, a, &x)) {
            number(d, b, &y);
            out[0] += x;
            out[1] += y;
            found++;
        }
        CFRelease(d);
    }
    IOObjectRelease(it);
    return found;
}

// Bytes read and written by every block device since boot.
int32_t spo2_shim_disk(int64_t *out, size_t n) {
    return n < 2 ? 0 : sum_stats("IOBlockStorageDriver", CFSTR("Statistics"), CFSTR("Bytes (Read)"), CFSTR("Bytes (Write)"), out);
}

// GPU utilization in percent and the system memory it has in use.
int32_t spo2_shim_gpu(int64_t *out, size_t n) {
    return n < 2 ? 0 : sum_stats("IOAccelerator", CFSTR("PerformanceStatistics"), CFSTR("Device Utilization %"), CFSTR("In use system memory"), out);
}

// The battery's registry values in the order of `keys`; returns 0 on a Mac without one.
int32_t spo2_shim_battery(int64_t *out, size_t n) {
    static const CFStringRef keys[] = {
        CFSTR("CurrentCapacity"), CFSTR("MaxCapacity"), CFSTR("DesignCapacity"), CFSTR("NominalChargeCapacity"),
        CFSTR("AppleRawMaxCapacity"), CFSTR("CycleCount"), CFSTR("Voltage"), CFSTR("Amperage"),
        CFSTR("IsCharging"), CFSTR("ExternalConnected"), CFSTR("TimeRemaining")};
    if (n < sizeof keys / sizeof *keys) return 0;
    io_service_t s = IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching("AppleSmartBattery"));
    if (!s) return 0;
    CFMutableDictionaryRef d = properties(s);
    IOObjectRelease(s);
    int64_t installed = 0;
    number(d, CFSTR("BatteryInstalled"), &installed);
    for (size_t i = 0; i < sizeof keys / sizeof *keys; i++) number(d, keys[i], &out[i]);
    if (d) CFRelease(d);
    return installed != 0;
}

// Formats a Unix timestamp in the user's locale as short time ("9:41 PM"), adding a relative
// short date ("Yesterday, 9:41 PM") when it isn't today. Matches `app/native/mac.m`.
void spo2_short_time(double unix_secs, uint8_t *out, size_t size) {
    if (size == 0) return;
    out[0] = 0;
    CFAbsoluteTime at = unix_secs - kCFAbsoluteTimeIntervalSince1970;
    bool today = false;
    CFCalendarRef cal = CFCalendarCopyCurrent();
    if (cal) {
        int e1 = 0, y1 = 0, m1 = 0, d1 = 0;
        int e2 = 0, y2 = 0, m2 = 0, d2 = 0;
        if (CFCalendarDecomposeAbsoluteTime(cal, at, "GyMd", &e1, &y1, &m1, &d1) &&
            CFCalendarDecomposeAbsoluteTime(cal, CFAbsoluteTimeGetCurrent(), "GyMd", &e2, &y2, &m2, &d2)) {
            today = e1 == e2 && y1 == y2 && m1 == m2 && d1 == d2;
        }
        CFRelease(cal);
    }
    CFLocaleRef locale = CFLocaleCopyCurrent();
    CFDateFormatterStyle date_style = today ? kCFDateFormatterNoStyle : kCFDateFormatterShortStyle;
    CFDateFormatterRef fmt = CFDateFormatterCreate(kCFAllocatorDefault, locale, date_style, kCFDateFormatterShortStyle);
    if (fmt) {
        if (!today) CFDateFormatterSetProperty(fmt, kCFDateFormatterDoesRelativeDateFormattingKey, kCFBooleanTrue);
        CFStringRef s = CFDateFormatterCreateStringWithAbsoluteTime(kCFAllocatorDefault, fmt, at);
        if (s) {
            if (!CFStringGetCString(s, (char *)out, (CFIndex)size, kCFStringEncodingUTF8)) out[0] = 0;
            CFRelease(s);
        }
        CFRelease(fmt);
    }
    if (locale) CFRelease(locale);
}
