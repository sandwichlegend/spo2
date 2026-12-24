//! CoreFoundation and IOKit, as far as the sampler needs them. An `Object` is released when dropped.

use std::ffi::{CStr, c_char, c_void};
use std::ptr::{NonNull, null};

pub type Ref = *const c_void;
type Port = u32;

const UTF8: u32 = 0x0800_0100;
const SINT64: isize = 4;
/// Seconds from 1970 to 2001, where CoreFoundation's clock starts.
const CF_EPOCH: f64 = 978_307_200.0;
const NO_STYLE: isize = 0;
const SHORT_STYLE: isize = 1;

#[repr(C)]
struct Range {
    at: isize,
    len: isize,
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFBooleanTrue: Ref;
    static kCFDateFormatterDoesRelativeDateFormattingKey: Ref;
    fn CFRelease(x: Ref);
    fn CFGetTypeID(x: Ref) -> usize;
    fn CFBooleanGetTypeID() -> usize;
    fn CFNumberGetTypeID() -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFDataGetTypeID() -> usize;
    fn CFDictionaryGetTypeID() -> usize;
    fn CFBooleanGetValue(b: Ref) -> u8;
    fn CFNumberGetValue(n: Ref, kind: isize, out: *mut i64) -> u8;
    fn CFStringCreateWithCString(alloc: Ref, s: *const c_char, encoding: u32) -> Ref;
    fn CFStringGetCString(s: Ref, out: *mut c_char, size: isize, encoding: u32) -> u8;
    fn CFDataGetLength(d: Ref) -> isize;
    fn CFDataGetBytes(d: Ref, range: Range, out: *mut u8);
    fn CFDictionaryGetValue(d: Ref, key: Ref) -> Ref;
    fn CFAbsoluteTimeGetCurrent() -> f64;
    fn CFLocaleCopyCurrent() -> Ref;
    fn CFDateFormatterCreate(alloc: Ref, locale: Ref, date_style: isize, time_style: isize) -> Ref;
    fn CFDateFormatterSetProperty(f: Ref, key: Ref, value: Ref);
    fn CFDateFormatterSetFormat(f: Ref, pattern: Ref);
    fn CFDateFormatterCreateStringWithAbsoluteTime(alloc: Ref, f: Ref, at: f64) -> Ref;
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IORegistryEntryFromPath(port: Port, path: *const c_char) -> Port;
    fn IORegistryEntryGetChildIterator(entry: Port, plane: *const c_char, it: *mut Port) -> i32;
    fn IOIteratorNext(it: Port) -> Port;
    fn IOObjectRelease(o: Port) -> i32;
    fn IORegistryEntryCreateCFProperties(entry: Port, out: *mut Ref, alloc: Ref, options: u32) -> i32;
    fn IORegistryEntryCreateCFProperty(entry: Port, key: Ref, alloc: Ref, options: u32) -> Ref;
    fn IOServiceMatching(class: *const c_char) -> Ref;
    fn IOServiceGetMatchingServices(port: Port, matching: Ref, it: *mut Port) -> i32;
}

/// A CoreFoundation object this program owns.
pub struct Object(NonNull<c_void>);

impl Drop for Object {
    // SAFETY: it is owned, and released once.
    fn drop(&mut self) { unsafe { CFRelease(self.0.as_ptr()) } }
}

impl Object {
    /// Takes ownership of what a "create" or "copy" function gave.
    ///
    /// # Safety
    /// `x` is null, or an object with a reference to give away.
    pub unsafe fn own(x: Ref) -> Option<Self> { NonNull::new(x.cast_mut()).map(Self) }

    pub fn get(&self) -> Ref { self.0.as_ptr() }

    pub fn string(s: &CStr) -> Self {
        // SAFETY: `s` is NUL-terminated and the result is ours.
        unsafe { Self::own(CFStringCreateWithCString(null(), s.as_ptr(), UTF8)) }.expect("the text is UTF-8")
    }

    /// The value under `key`, if this is a dictionary that has one.
    fn value(&self, key: &CStr) -> Option<Ref> {
        // SAFETY: both are live objects, and the type is checked. The value lives as long as `self`.
        unsafe {
            if CFGetTypeID(self.get()) != CFDictionaryGetTypeID() {
                return None;
            }
            Some(CFDictionaryGetValue(self.get(), Self::string(key).get())).filter(|v| !v.is_null())
        }
    }

    /// The number or boolean under `key`.
    pub fn number(&self, key: &CStr) -> Option<i64> {
        let v = self.value(key)?;
        // SAFETY: `v` lives as long as `self`, and is read as what it says it is.
        unsafe {
            let kind = CFGetTypeID(v);
            if kind == CFBooleanGetTypeID() {
                return Some(CFBooleanGetValue(v).into());
            }
            let mut out = 0;
            (kind == CFNumberGetTypeID() && CFNumberGetValue(v, SINT64, &mut out) != 0).then_some(out)
        }
    }

    pub fn data(&self, key: &CStr) -> Vec<u8> { self.value(key).map_or_else(Vec::new, bytes) }

    pub fn bytes(&self) -> Vec<u8> { bytes(self.get()) }
}

/// The bytes of a `CFData`, or none of anything else.
fn bytes(v: Ref) -> Vec<u8> {
    // SAFETY: `v` is a live object, its type is checked, and `out` is as long as the data.
    unsafe {
        if CFGetTypeID(v) != CFDataGetTypeID() {
            return Vec::new();
        }
        let len = CFDataGetLength(v);
        let mut out = vec![0; len as usize];
        CFDataGetBytes(v, Range { at: 0, len }, out.as_mut_ptr());
        out
    }
}

/// Looks up a number or boolean in a borrowed `CFDictionary` using a cached `CFString` key.
///
/// # Safety
/// `dict` and `key` are live CoreFoundation objects.
pub unsafe fn dict_number(dict: Ref, key: Ref) -> Option<i64> {
    if dict.is_null() {
        return None;
    }
    // SAFETY: `dict` and `key` are live, and the value's type is checked before reading.
    unsafe {
        let v = CFDictionaryGetValue(dict, key);
        if v.is_null() {
            return None;
        }
        let kind = CFGetTypeID(v);
        if kind == CFBooleanGetTypeID() {
            return Some(CFBooleanGetValue(v).into());
        }
        let mut out = 0;
        (kind == CFNumberGetTypeID() && CFNumberGetValue(v, SINT64, &mut out) != 0).then_some(out)
    }
}

/// Copies a short string value from a borrowed `CFDictionary` into `out`, returning its byte length.
///
/// # Safety
/// `dict` and `key` are live CoreFoundation objects.
pub unsafe fn dict_str(dict: Ref, key: Ref, out: &mut [u8]) -> Option<&str> {
    if dict.is_null() || out.is_empty() {
        return None;
    }
    // SAFETY: `dict` and `key` are live, and at most `out.len()` bytes (NUL-terminated) are written.
    unsafe {
        let v = CFDictionaryGetValue(dict, key);
        if v.is_null() || CFGetTypeID(v) != CFStringGetTypeID() {
            return None;
        }
        if CFStringGetCString(v, out.as_mut_ptr().cast(), out.len() as isize, UTF8) == 0 {
            return None;
        }
        CStr::from_bytes_until_nul(out).ok()?.to_str().ok()
    }
}

/// Copies up to `out.len()` bytes of a `CFData` value from a borrowed `CFDictionary`.
///
/// # Safety
/// `dict` and `key` are live CoreFoundation objects.
pub unsafe fn dict_data(dict: Ref, key: Ref, out: &mut [u8]) -> &[u8] {
    if dict.is_null() {
        return &[];
    }
    // SAFETY: `dict` and `key` are live, and `len` is clamped to `out.len()`.
    unsafe {
        let v = CFDictionaryGetValue(dict, key);
        if v.is_null() || CFGetTypeID(v) != CFDataGetTypeID() {
            return &[];
        }
        let len = usize::try_from(CFDataGetLength(v)).unwrap_or(0).min(out.len());
        CFDataGetBytes(v, Range { at: 0, len: len as isize }, out.as_mut_ptr());
        &out[..len]
    }
}

/// A short text, or an empty one for null.
///
/// # Safety
/// `s` is null or a live `CFString`.
pub unsafe fn text(s: Ref) -> String {
    let mut out = [0u8; 128];
    // SAFETY: at most `out.len()` bytes are written, the last of them a NUL.
    if s.is_null() || unsafe { CFStringGetCString(s, out.as_mut_ptr().cast(), out.len() as isize, UTF8) } == 0 {
        return String::new();
    }
    CStr::from_bytes_until_nul(&out).map_or_else(|_| String::new(), |s| s.to_string_lossy().into_owned())
}

/// Something in the IO registry, or an iterator over it.
pub struct Entry(Port);

impl Drop for Entry {
    // SAFETY: it is owned, and released once.
    fn drop(&mut self) { let _ = unsafe { IOObjectRelease(self.0) }; }
}

impl Entry {
    fn own(port: Port) -> Option<Self> { (port != 0).then_some(Self(port)) }

    pub fn port(&self) -> Port { self.0 }

    pub fn at(path: &CStr) -> Option<Self> {
        // SAFETY: `path` is NUL-terminated.
        Self::own(unsafe { IORegistryEntryFromPath(0, path.as_ptr()) })
    }

    /// Every service of a class.
    pub fn services(class: &CStr) -> impl Iterator<Item = Self> {
        let mut it = 0;
        // SAFETY: `class` is NUL-terminated. The call takes the dictionary over.
        unsafe { IOServiceGetMatchingServices(0, IOServiceMatching(class.as_ptr()), &mut it) };
        Self::walk(it)
    }

    pub fn children(&self, plane: &CStr) -> impl Iterator<Item = Self> + use<> {
        let mut it = 0;
        // SAFETY: `self` is live and `plane` is NUL-terminated.
        unsafe { IORegistryEntryGetChildIterator(self.0, plane.as_ptr(), &mut it) };
        Self::walk(it)
    }

    fn walk(it: Port) -> impl Iterator<Item = Self> {
        let it = Self::own(it);
        // SAFETY: the iterator lives as long as the closure.
        std::iter::from_fn(move || Self::own(unsafe { IOIteratorNext(it.as_ref()?.0) }))
    }

    pub fn properties(&self) -> Option<Object> {
        let mut out = null();
        // SAFETY: `self` is live, and what is written to `out` is ours.
        unsafe {
            IORegistryEntryCreateCFProperties(self.0, &mut out, null(), 0);
            Object::own(out)
        }
    }

    pub fn property(&self, key: &CStr) -> Option<Object> {
        // SAFETY: `self` and the key are live, and the result is ours.
        unsafe { Object::own(IORegistryEntryCreateCFProperty(self.0, Object::string(key).get(), null(), 0)) }
    }
}

/// The time of day as short as the user's settings write it, such as "21:41" or "9:41 PM". Another
/// day is named too: "Yesterday, 9:41 PM". Matches `app/src/mac.rs`.
pub fn short_time(unix_secs: u64) -> String {
    let at = unix_secs as f64 - CF_EPOCH;
    // SAFETY: every object is live while it is used, and each "create" is owned.
    unsafe {
        let locale = Object::own(CFLocaleCopyCurrent());
        let locale = locale.as_ref().map_or(null(), Object::get);
        let write = |f: &Object, at| {
            let words = Object::own(CFDateFormatterCreateStringWithAbsoluteTime(null(), f.get(), at));
            words.map_or_else(String::new, |w| text(w.get()))
        };
        let Some(day) = Object::own(CFDateFormatterCreate(null(), locale, NO_STYLE, NO_STYLE)) else { return String::new() };
        CFDateFormatterSetFormat(day.get(), Object::string(c"yyyy-MM-dd G").get());
        let today = write(&day, at) == write(&day, CFAbsoluteTimeGetCurrent());
        let style = if today { NO_STYLE } else { SHORT_STYLE };
        let Some(time) = Object::own(CFDateFormatterCreate(null(), locale, style, SHORT_STYLE)) else { return String::new() };
        if !today {
            CFDateFormatterSetProperty(time.get(), kCFDateFormatterDoesRelativeDateFormattingKey, kCFBooleanTrue);
        }
        // macOS puts a narrow no-break space before "PM".
        write(&time, at).replace('\u{202f}', " ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_has_only_plain_spaces() {
        let words = short_time(1_700_000_000);
        assert!(!words.is_empty() && !words.contains('\u{202f}'), "{words}");
    }
}
