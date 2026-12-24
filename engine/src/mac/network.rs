//! macOS connection follower through the private `NetworkStatistics` framework, loaded at run time
//! with `dlopen`/`dlsym`. Callbacks only extract a few fields into a mutex-protected queue so all
//! accounting stays single-threaded and portable.

use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_void};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::ptr::{null, read_unaligned};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use super::apple::{Object, Ref, dict_data, dict_number, dict_str};
use super::process;
use crate::connections::{ConnectionUpdate, Event, Protocol};
use crate::settings::wall_secs;

const FRAMEWORK: &CStr = c"/System/Library/PrivateFrameworks/NetworkStatistics.framework/NetworkStatistics";
const BLOCK_HAS_COPY_DISPOSE: i32 = 1 << 25;
const REFRESH_TIMEOUT: Duration = Duration::from_millis(200);

unsafe extern "C" {
    static _NSConcreteStackBlock: c_void;
    fn dispatch_queue_create(label: *const c_char, attr: *const c_void) -> *mut c_void;
    fn dispatch_release(object: *mut c_void);
    fn mach_absolute_time() -> u64;
}

type ManagerCreateFn = unsafe extern "C" fn(Ref, *mut c_void, *const c_void) -> *mut c_void;
type ManagerDestroyFn = unsafe extern "C" fn(*mut c_void);
type ManagerSetFlagsFn = unsafe extern "C" fn(*mut c_void, i32) -> i32;
type ManagerAddFn = unsafe extern "C" fn(*mut c_void);
type ManagerQueryFn = unsafe extern "C" fn(*mut c_void, *const c_void);
type SourceSetBlockFn = unsafe extern "C" fn(*mut c_void, *const c_void);
type SourceQueryFn = unsafe extern "C" fn(*mut c_void);

#[derive(Clone, Copy)]
struct Api {
    create: ManagerCreateFn,
    destroy: ManagerDestroyFn,
    set_flags: ManagerSetFlagsFn,
    add_tcp: ManagerAddFn,
    add_udp: ManagerAddFn,
    query_all_update: ManagerQueryFn,
    set_counts: SourceSetBlockFn,
    set_removed: SourceSetBlockFn,
    query_update: SourceQueryFn,
}

impl Api {
    fn load() -> Option<Self> { Self::load_path(FRAMEWORK) }

    fn load_path(path: &CStr) -> Option<Self> {
        // SAFETY: `path` is NUL-terminated. The framework stays loaded for the process's life.
        let handle = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_LAZY) };
        if handle.is_null() {
            return None;
        }
        let sym = |name: &CStr| -> Option<*mut c_void> {
            // SAFETY: `handle` came from `dlopen` and `name` is NUL-terminated.
            let p = unsafe { libc::dlsym(handle, name.as_ptr()) };
            (!p.is_null()).then_some(p)
        };
        // SAFETY: each symbol matches the C signature of `NetworkStatistics`.
        unsafe {
            let loaded = (|| {
                Some(Self {
                    create: std::mem::transmute::<*mut c_void, ManagerCreateFn>(sym(c"NStatManagerCreate")?),
                    destroy: std::mem::transmute::<*mut c_void, ManagerDestroyFn>(sym(c"NStatManagerDestroy")?),
                    set_flags: std::mem::transmute::<*mut c_void, ManagerSetFlagsFn>(sym(c"NStatManagerSetFlags")?),
                    add_tcp: std::mem::transmute::<*mut c_void, ManagerAddFn>(sym(c"NStatManagerAddAllTCP")?),
                    add_udp: std::mem::transmute::<*mut c_void, ManagerAddFn>(sym(c"NStatManagerAddAllUDP")?),
                    query_all_update: std::mem::transmute::<*mut c_void, ManagerQueryFn>(sym(
                        c"NStatManagerQueryAllSourcesUpdate",
                    )?),
                    set_counts: std::mem::transmute::<*mut c_void, SourceSetBlockFn>(sym(c"NStatSourceSetCountsBlock")?),
                    set_removed: std::mem::transmute::<*mut c_void, SourceSetBlockFn>(sym(c"NStatSourceSetRemovedBlock")?),
                    query_update: std::mem::transmute::<*mut c_void, SourceQueryFn>(sym(c"NStatSourceQueryUpdate")?),
                })
            })();
            if loaded.is_none() {
                libc::dlclose(handle);
            }
            loaded
        }
    }
}

/// Cached immutable `CFString` keys so callbacks never allocate keys per socket.
struct Keys {
    pid: Object,
    process_name: Object,
    provider: Object,
    tcp_state: Object,
    if_loopback: Object,
    remote: Object,
    rx_bytes: Object,
    tx_bytes: Object,
    start_time: Object,
}

// SAFETY: immutable `CFString` objects are safe to read concurrently from any thread.
unsafe impl Send for Keys {}
unsafe impl Sync for Keys {}

impl Keys {
    fn new() -> Self {
        Self {
            pid: Object::string(c"processID"),
            process_name: Object::string(c"processName"),
            provider: Object::string(c"provider"),
            tcp_state: Object::string(c"TCPState"),
            if_loopback: Object::string(c"ifLoopback"),
            remote: Object::string(c"remoteAddress"),
            rx_bytes: Object::string(c"rxBytes"),
            tx_bytes: Object::string(c"txBytes"),
            start_time: Object::string(c"startAbsoluteTime"),
        }
    }
}

#[derive(Default)]
struct Shared {
    events: Vec<Event>,
    /// Resolved app name per live source id, looked up when the connection first appears.
    names: HashMap<u64, String>,
}

struct State {
    api: Api,
    keys: Keys,
    started_abs: u64,
    initial_done: AtomicBool,
    shared: Mutex<Shared>,
}

struct Done {
    ready: Mutex<bool>,
    wake: Condvar,
}

#[repr(C)]
struct BlockDescriptor {
    reserved: usize,
    size: usize,
    copy: unsafe extern "C" fn(*mut c_void, *const c_void),
    dispose: unsafe extern "C" fn(*mut c_void),
}

#[repr(C)]
struct ManagerBlock {
    isa: *const c_void,
    flags: i32,
    reserved: i32,
    invoke: unsafe extern "C" fn(*mut ManagerBlock, *mut c_void, *mut c_void),
    descriptor: *const BlockDescriptor,
    state: *const State,
}

#[repr(C)]
struct SourceBlock {
    isa: *const c_void,
    flags: i32,
    reserved: i32,
    invoke: *const c_void,
    descriptor: *const BlockDescriptor,
    state: *const State,
    source: u64,
}

#[repr(C)]
struct DoneBlock {
    isa: *const c_void,
    flags: i32,
    reserved: i32,
    invoke: unsafe extern "C" fn(*mut DoneBlock),
    descriptor: *const BlockDescriptor,
    done: *const Done,
}

unsafe extern "C" fn copy_manager(dst: *mut c_void, src: *const c_void) {
    // SAFETY: `libclosure` invokes `copy` once when moving a stack block to the heap.
    unsafe {
        let state = (*src.cast::<ManagerBlock>()).state;
        (*dst.cast::<ManagerBlock>()).state = state;
        Arc::increment_strong_count(state);
    }
}

unsafe extern "C" fn dispose_manager(blk: *mut c_void) {
    // SAFETY: pairs with `copy_manager` when the heap block's refcount reaches zero.
    unsafe { Arc::decrement_strong_count((*blk.cast::<ManagerBlock>()).state) };
}

unsafe extern "C" fn copy_source(dst: *mut c_void, src: *const c_void) {
    // SAFETY: `libclosure` invokes `copy` once when moving a stack block to the heap.
    unsafe {
        let state = (*src.cast::<SourceBlock>()).state;
        (*dst.cast::<SourceBlock>()).state = state;
        Arc::increment_strong_count(state);
    }
}

unsafe extern "C" fn dispose_source(blk: *mut c_void) {
    // SAFETY: pairs with `copy_source` when the heap block's refcount reaches zero.
    unsafe { Arc::decrement_strong_count((*blk.cast::<SourceBlock>()).state) };
}

unsafe extern "C" fn copy_done(dst: *mut c_void, src: *const c_void) {
    // SAFETY: `libclosure` invokes `copy` once when moving a stack block to the heap.
    unsafe {
        let done = (*src.cast::<DoneBlock>()).done;
        (*dst.cast::<DoneBlock>()).done = done;
        Arc::increment_strong_count(done);
    }
}

unsafe extern "C" fn dispose_done(blk: *mut c_void) {
    // SAFETY: pairs with `copy_done` when the heap block's refcount reaches zero.
    unsafe { Arc::decrement_strong_count((*blk.cast::<DoneBlock>()).done) };
}

static MANAGER_DESC: BlockDescriptor = BlockDescriptor {
    reserved: 0,
    size: size_of::<ManagerBlock>(),
    copy: copy_manager,
    dispose: dispose_manager,
};

static SOURCE_DESC: BlockDescriptor = BlockDescriptor {
    reserved: 0,
    size: size_of::<SourceBlock>(),
    copy: copy_source,
    dispose: dispose_source,
};

static DONE_DESC: BlockDescriptor = BlockDescriptor {
    reserved: 0,
    size: size_of::<DoneBlock>(),
    copy: copy_done,
    dispose: dispose_done,
};

unsafe extern "C" fn on_source_added(block: *mut ManagerBlock, source: *mut c_void, _ctx: *mut c_void) {
    if source.is_null() {
        return;
    }
    // SAFETY: `block` owns an `Arc<State>`, and `source` is a live `NStatSourceRef`.
    let state_ptr = unsafe { (*block).state };
    let state = unsafe { &*state_ptr };
    let id = source as usize as u64;
    let counts = SourceBlock {
        isa: &raw const _NSConcreteStackBlock,
        flags: BLOCK_HAS_COPY_DISPOSE,
        reserved: 0,
        invoke: on_counts as unsafe extern "C" fn(*mut SourceBlock, Ref) as *const c_void,
        descriptor: &raw const SOURCE_DESC,
        state: state_ptr,
        source: id,
    };
    let removed = SourceBlock {
        isa: &raw const _NSConcreteStackBlock,
        flags: BLOCK_HAS_COPY_DISPOSE,
        reserved: 0,
        invoke: on_removed as unsafe extern "C" fn(*mut SourceBlock) as *const c_void,
        descriptor: &raw const SOURCE_DESC,
        state: state_ptr,
        source: id,
    };
    // SAFETY: `NetworkStatistics` copies both stack blocks before returning.
    unsafe {
        (state.api.set_counts)(source, (&raw const counts).cast());
        (state.api.set_removed)(source, (&raw const removed).cast());
        // Startup runs a bulk `query_all_update`; query individually only for connections opened afterwards
        // so we resolve `proc_name(pid)` before a short-lived process exits.
        if state.initial_done.load(Ordering::Acquire) {
            (state.api.query_update)(source);
        }
    }
}

unsafe extern "C" fn on_counts(block: *mut SourceBlock, dict: Ref) {
    if dict.is_null() {
        return;
    }
    // SAFETY: `block` owns an `Arc<State>` and `dict` is a live `CFDictionary`.
    let (state, id) = unsafe { (&*(*block).state, (*block).source) };
    let keys = &state.keys;
    let mut prov_buf = [0u8; 16];
    let protocol = match unsafe { dict_str(dict, keys.provider.get(), &mut prov_buf) } {
        Some("TCP") => Protocol::Tcp,
        Some("UDP") => Protocol::Udp,
        _ => return,
    };
    let pid = unsafe { dict_number(dict, keys.pid.get()) }.unwrap_or(0) as i32;
    let mut state_buf = [0u8; 32];
    let listening = protocol == Protocol::Tcp
        && unsafe { dict_str(dict, keys.tcp_state.get(), &mut state_buf) } == Some("Listen");
    let if_loopback = unsafe { dict_number(dict, keys.if_loopback.get()) }.unwrap_or(0) != 0;
    let mut addr_buf = [0u8; 32];
    let addr_bytes = unsafe { dict_data(dict, keys.remote.get(), &mut addr_buf) };
    let (remote, port, ip_loopback) = parse_remote(addr_bytes);
    let ignored = listening || if_loopback || ip_loopback;
    let down = unsafe { dict_number(dict, keys.rx_bytes.get()) }.unwrap_or(0).max(0) as u64;
    let up = unsafe { dict_number(dict, keys.tx_bytes.get()) }.unwrap_or(0).max(0) as u64;
    let start_abs = unsafe { dict_number(dict, keys.start_time.get()) }.unwrap_or(0).max(0) as u64;
    let pre_existing = !state.initial_done.load(Ordering::Acquire) || (start_abs > 0 && start_abs < state.started_abs);
    let now = wall_secs();

    let Ok(mut shared) = state.shared.lock() else { return };
    let app = if ignored {
        String::new()
    } else if let Some(cached) = shared.names.get(&id) {
        cached.clone()
    } else {
        let mut fallback_buf = [0u8; 128];
        let name = process::live_name(pid)
            .or_else(|| {
                let s = unsafe { dict_str(dict, keys.process_name.get(), &mut fallback_buf) }?;
                (!s.is_empty()).then(|| s.to_owned())
            })
            .unwrap_or_else(|| format!("pid {pid}"));
        shared.names.insert(id, name.clone());
        name
    };
    shared.events.push(Event::Update(ConnectionUpdate {
        id,
        pid,
        app,
        protocol,
        remote,
        port,
        down,
        up,
        pre_existing,
        ignored,
        now,
    }));
}

unsafe extern "C" fn on_removed(block: *mut SourceBlock) {
    // SAFETY: `block` owns an `Arc<State>`.
    let (state, id) = unsafe { (&*(*block).state, (*block).source) };
    if let Ok(mut shared) = state.shared.lock() {
        shared.names.remove(&id);
        shared.events.push(Event::Removed { id });
    }
}

unsafe extern "C" fn on_query_done(block: *mut DoneBlock) {
    // SAFETY: `block` owns an `Arc<Done>`.
    let done = unsafe { &*(*block).done };
    if let Ok(mut ready) = done.ready.lock() {
        *ready = true;
        done.wake.notify_one();
    }
}

/// Parses a macOS `sockaddr` into `(ip, port, is_loopback)`. Unspecified addresses (`0.0.0.0`, `::`)
/// return `("", 0, false)`.
fn parse_remote(bytes: &[u8]) -> (String, u16, bool) {
    if bytes.len() < 2 {
        return (String::new(), 0, false);
    }
    let family = i32::from(bytes[1]);
    if family == libc::AF_INET && bytes.len() >= size_of::<libc::sockaddr_in>() {
        // SAFETY: length was checked above and `read_unaligned` handles arbitrary alignment.
        let sin = unsafe { read_unaligned(bytes.as_ptr().cast::<libc::sockaddr_in>()) };
        let ip = Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
        if ip.is_unspecified() {
            return (String::new(), 0, false);
        }
        (ip.to_string(), u16::from_be(sin.sin_port), ip.is_loopback())
    } else if family == libc::AF_INET6 && bytes.len() >= size_of::<libc::sockaddr_in6>() {
        // SAFETY: length was checked above and `read_unaligned` handles arbitrary alignment.
        let sin6 = unsafe { read_unaligned(bytes.as_ptr().cast::<libc::sockaddr_in6>()) };
        let ip6 = Ipv6Addr::from(sin6.sin6_addr.s6_addr);
        let port = u16::from_be(sin6.sin6_port);
        if let Some(v4) = ip6.to_ipv4_mapped() {
            if v4.is_unspecified() {
                return (String::new(), 0, false);
            }
            return (v4.to_string(), port, v4.is_loopback());
        }
        if ip6.is_unspecified() {
            return (String::new(), 0, false);
        }
        (ip6.to_string(), port, ip6.is_loopback())
    } else {
        (String::new(), 0, false)
    }
}

/// Live `NetworkStatistics` follower. `Drop` tears down the manager and releases the queue.
pub struct Follower {
    api: Api,
    manager: *mut c_void,
    queue: *mut c_void,
    state: Arc<State>,
}

impl Follower {
    /// Starts following TCP and UDP sockets, or returns `None` when `NetworkStatistics` is absent.
    pub fn open() -> Option<Self> {
        let api = Api::load()?;
        // SAFETY: creates a serial dispatch queue owned until `Drop`.
        let queue = unsafe { dispatch_queue_create(c"dev.spo2.network".as_ptr(), null()) };
        if queue.is_null() {
            return None;
        }
        // SAFETY: takes and returns a counter.
        let started_abs = unsafe { mach_absolute_time() };
        let state = Arc::new(State {
            api,
            keys: Keys::new(),
            started_abs,
            initial_done: AtomicBool::new(false),
            shared: Mutex::new(Shared::default()),
        });
        let added = ManagerBlock {
            isa: &raw const _NSConcreteStackBlock,
            flags: BLOCK_HAS_COPY_DISPOSE,
            reserved: 0,
            invoke: on_source_added,
            descriptor: &raw const MANAGER_DESC,
            state: Arc::as_ptr(&state),
        };
        // SAFETY: `queue` is live and `NStatManagerCreate` copies `added` before returning.
        let manager = unsafe { (api.create)(null(), queue, (&raw const added).cast()) };
        if manager.is_null() {
            unsafe { dispatch_release(queue) };
            return None;
        }
        // SAFETY: `manager` is live.
        unsafe {
            (api.set_flags)(manager, 0);
            (api.add_tcp)(manager);
            (api.add_udp)(manager);
        }
        let follower = Self { api, manager, queue, state };
        // Capture initial counts for all pre-existing sockets before counting new traffic.
        follower.refresh();
        follower.state.initial_done.store(true, Ordering::Release);
        Some(follower)
    }

    /// Queries all live sockets and waits briefly for the dispatch queue to deliver their counts.
    pub fn refresh(&self) {
        let done = Arc::new(Done { ready: Mutex::new(false), wake: Condvar::new() });
        let block = DoneBlock {
            isa: &raw const _NSConcreteStackBlock,
            flags: BLOCK_HAS_COPY_DISPOSE,
            reserved: 0,
            invoke: on_query_done,
            descriptor: &raw const DONE_DESC,
            done: Arc::as_ptr(&done),
        };
        // SAFETY: `self.manager` is live and `query_all_update` copies `block` before returning.
        unsafe { (self.api.query_all_update)(self.manager, (&raw const block).cast()) };
        if let Ok(guard) = done.ready.lock() {
            let _ = done.wake.wait_timeout_while(guard, REFRESH_TIMEOUT, |ready| !*ready);
        }
    }

    /// Takes every event queued by the callbacks since the last call.
    pub fn drain(&self) -> Vec<Event> {
        self.state.shared.lock().map(|mut s| std::mem::take(&mut s.events)).unwrap_or_default()
    }
}

impl Drop for Follower {
    fn drop(&mut self) {
        // SAFETY: both handles were created in `open` and are torn down once.
        unsafe {
            (self.api.destroy)(self.manager);
            dispatch_release(self.queue);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sockaddr_v4(ip: [u8; 4], port: u16) -> Vec<u8> {
        let mut sin: libc::sockaddr_in = unsafe { std::mem::zeroed() };
        sin.sin_len = size_of::<libc::sockaddr_in>() as u8;
        sin.sin_family = libc::AF_INET as u8;
        sin.sin_port = port.to_be();
        sin.sin_addr = libc::in_addr { s_addr: u32::from_be_bytes(ip).to_be() };
        unsafe { std::slice::from_raw_parts((&raw const sin).cast::<u8>(), size_of_val(&sin)).to_vec() }
    }

    fn sockaddr_v6(ip: [u8; 16], port: u16) -> Vec<u8> {
        let mut sin6: libc::sockaddr_in6 = unsafe { std::mem::zeroed() };
        sin6.sin6_len = size_of::<libc::sockaddr_in6>() as u8;
        sin6.sin6_family = libc::AF_INET6 as u8;
        sin6.sin6_port = port.to_be();
        sin6.sin6_addr = libc::in6_addr { s6_addr: ip };
        unsafe { std::slice::from_raw_parts((&raw const sin6).cast::<u8>(), size_of_val(&sin6)).to_vec() }
    }

    #[test]
    fn parse_remote_handles_v4_v6_mapped_loopback_and_unspecified() {
        assert_eq!(parse_remote(&sockaddr_v4([162, 125, 6, 1], 443)), ("162.125.6.1".into(), 443, false));
        assert_eq!(parse_remote(&sockaddr_v4([127, 0, 0, 1], 8080)), ("127.0.0.1".into(), 8080, true));
        assert_eq!(parse_remote(&sockaddr_v4([0, 0, 0, 0], 0)), (String::new(), 0, false));
        assert_eq!(
            parse_remote(&sockaddr_v6(Ipv6Addr::LOCALHOST.octets(), 3773)),
            ("::1".into(), 3773, true)
        );
        assert_eq!(parse_remote(&sockaddr_v6(Ipv6Addr::UNSPECIFIED.octets(), 0)), (String::new(), 0, false));
        let mapped = Ipv4Addr::new(93, 184, 216, 34).to_ipv6_mapped();
        assert_eq!(parse_remote(&sockaddr_v6(mapped.octets(), 443)), ("93.184.216.34".into(), 443, false));
        let mapped_lo = Ipv4Addr::LOCALHOST.to_ipv6_mapped();
        assert_eq!(parse_remote(&sockaddr_v6(mapped_lo.octets(), 80)), ("127.0.0.1".into(), 80, true));
        assert_eq!(parse_remote(&[]), (String::new(), 0, false));
    }

    #[test]
    fn missing_framework_returns_none() {
        assert!(Api::load_path(c"/System/Library/PrivateFrameworks/NoSuchFramework.framework/NoSuchFramework").is_none());
    }
}
