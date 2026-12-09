//! What all nodes share in this one std, owned here and nowhere else.
//!
//! - The panic hook. Every node object takes std from this library, so a hook a node set would be
//!   the hook of every node (measured in round 3). The loader refuses a node that names
//!   `set_hook` (class `hooks`, which no grant holds); this module installs the one hook. Quiet:
//!   a node's panic is the answer of its call. Traced: the message and every frame, the frames of
//!   node code named by the host's symbolizer (`objload::trace`), which knows the images.
//! - The threads of each image (feature `counted-threads`): a spawn hook finds the image whose
//!   code asked for the thread and counts the thread until it has ended, so the loader can unmap
//!   an image whose threads were all joined instead of keeping it for the life of the process.

use std::ffi::c_void;
use std::panic::PanicHookInfo;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Once;

/// Names an instruction address of node code: writes at most `cap` bytes, answers the length.
pub type Symbolizer = unsafe extern "C" fn(ip: usize, buf: *mut u8, cap: usize) -> usize;

static SYMBOLIZER: AtomicUsize = AtomicUsize::new(0);
static TRACE: AtomicBool = AtomicBool::new(false);

/// The host's symbolizer for the frames of node code, or none.
#[no_mangle]
pub extern "C" fn goofi_rt_set_symbolizer(f: Option<Symbolizer>) {
    SYMBOLIZER.store(f.map_or(0, |f| f as usize), Ordering::SeqCst);
}

/// A panic in a node is an answer of the call, not a line on the console.
#[no_mangle]
pub extern "C" fn probe_rt_quiet() {
    install();
    TRACE.store(false, Ordering::SeqCst);
}

/// A panic prints its message and a backtrace with the names of node frames.
#[no_mangle]
pub extern "C" fn goofi_rt_trace_panics() {
    install();
    TRACE.store(true, Ordering::SeqCst);
}

fn install() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| std::panic::set_hook(Box::new(hook)));
}

fn hook(info: &PanicHookInfo) {
    if !TRACE.load(Ordering::SeqCst) {
        return;
    }
    let what = info.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_default();
    let mut text = format!("panicked at {}: {what}\nstack backtrace:\n", info.location().map(|l| l.to_string()).unwrap_or_default());
    let mut n = 0;
    frames(&mut |ip| {
        text.push_str(&format!("  {n:2}: {}\n", name(ip)));
        n += 1;
        n < 64
    });
    eprint!("{text}");
}

/// The name of the function at `ip`: the host's symbolizer for node code, else the system's.
fn name(ip: usize) -> String {
    let f = SYMBOLIZER.load(Ordering::SeqCst);
    if f != 0 {
        let mut buf = [0u8; 256];
        // SAFETY: a `Symbolizer` the host gave, with a buffer of `buf.len()` bytes.
        let len = unsafe { std::mem::transmute::<usize, Symbolizer>(f)(ip, buf.as_mut_ptr(), buf.len()) };
        if len > 0 {
            return String::from_utf8_lossy(&buf[..len]).into_owned();
        }
    }
    system_name(ip).unwrap_or_else(|| "<unknown>".into())
}

#[cfg(unix)]
fn system_name(ip: usize) -> Option<String> {
    #[repr(C)]
    struct DlInfo {
        fname: *const std::ffi::c_char,
        fbase: *mut c_void,
        sname: *const std::ffi::c_char,
        saddr: *mut c_void,
    }
    extern "C" {
        fn dladdr(addr: *const c_void, info: *mut DlInfo) -> i32;
    }
    let mut info = DlInfo { fname: std::ptr::null(), fbase: std::ptr::null_mut(), sname: std::ptr::null(), saddr: std::ptr::null_mut() };
    // SAFETY: dladdr fills `info` for an address of a loaded library and answers 0 otherwise.
    if unsafe { dladdr(ip as *const c_void, &mut info) } == 0 || info.sname.is_null() {
        return None;
    }
    // SAFETY: `sname` is a NUL-terminated name of the library's symbol table.
    Some(format!("{}+{:#x}", unsafe { std::ffi::CStr::from_ptr(info.sname) }.to_string_lossy(), ip - info.saddr as usize))
}

#[cfg(windows)]
fn system_name(_ip: usize) -> Option<String> {
    None
}

/// Every return address of the calling thread's stack, innermost first, while `f` says go on.
/// The unwinder walks node frames through the tables the loader registered.
#[cfg(unix)]
pub fn frames(f: &mut dyn FnMut(usize) -> bool) {
    extern "C" {
        fn _Unwind_Backtrace(trace: extern "C" fn(*mut c_void, *mut c_void) -> i32, arg: *mut c_void) -> i32;
        fn _Unwind_GetIP(ctx: *mut c_void) -> usize;
    }
    extern "C" fn each(ctx: *mut c_void, arg: *mut c_void) -> i32 {
        // SAFETY: `arg` is the `&mut dyn FnMut` below, alive for the walk; `ctx` is the unwinder's.
        let f = unsafe { &mut *(arg as *mut &mut dyn FnMut(usize) -> bool) };
        // 0 is `_URC_NO_REASON` (go on), 5 `_URC_END_OF_STACK` (stop).
        if f(unsafe { _Unwind_GetIP(ctx) }) {
            0
        } else {
            5
        }
    }
    let mut f = f;
    // SAFETY: `each` reads `arg` as the closure reference for the length of this call.
    unsafe { _Unwind_Backtrace(each, &mut f as *mut &mut dyn FnMut(usize) -> bool as *mut c_void) };
}

#[cfg(windows)]
pub fn frames(f: &mut dyn FnMut(usize) -> bool) {
    #[link(name = "kernel32")]
    extern "system" {
        fn RtlCaptureStackBackTrace(skip: u32, count: u32, frames: *mut *mut c_void, hash: *mut u32) -> u16;
    }
    let mut buf = [std::ptr::null_mut(); 64];
    // SAFETY: a buffer of 64 pointers; the system walks the stack with the registered tables.
    let n = unsafe { RtlCaptureStackBackTrace(0, buf.len() as u32, buf.as_mut_ptr(), std::ptr::null_mut()) };
    for ip in &buf[..n as usize] {
        if !f(*ip as usize) {
            break;
        }
    }
}

/// The images whose threads are counted, and the spawn hook that counts them.
#[cfg(feature = "counted-threads")]
mod threads {
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, Once};

    struct Image {
        id: u64,
        base: usize,
        len: usize,
        live: Arc<AtomicUsize>,
    }

    static IMAGES: Mutex<Vec<Image>> = Mutex::new(Vec::new());
    static NEXT: AtomicU64 = AtomicU64::new(1);

    /// A thread of an image: counted from its spawn until its thread-locals are destroyed, the
    /// last thing a thread does (this guard is registered before any of the node's own).
    struct Guard(Arc<AtomicUsize>);

    impl Drop for Guard {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }

    thread_local! {
        static GUARDS: RefCell<Vec<Guard>> = const { RefCell::new(Vec::new()) };
    }

    /// The image whose code is on the spawning thread's stack, with its count raised.
    fn owner() -> Option<Arc<AtomicUsize>> {
        let images = IMAGES.lock().unwrap_or_else(|e| e.into_inner());
        let mut found = None;
        super::frames(&mut |ip| {
            found = images.iter().find(|i| ip >= i.base && ip < i.base + i.len).map(|i| i.live.clone());
            found.is_none()
        });
        found.inspect(|live| {
            live.fetch_add(1, Ordering::SeqCst);
        })
    }

    /// Count the threads that code in `base..base+len` starts. The spawn hook is std's, and it is
    /// inherited: it covers threads spawned by the thread that first calls this and by theirs.
    #[no_mangle]
    pub extern "C" fn goofi_rt_image_add(base: usize, len: usize) -> u64 {
        static HOOK: Once = Once::new();
        HOOK.call_once(|| {
            std::thread::add_spawn_hook(|_| {
                let owner = owner();
                move || {
                    if let Some(live) = owner {
                        GUARDS.with(|g| g.borrow_mut().push(Guard(live)));
                    }
                }
            })
        });
        let id = NEXT.fetch_add(1, Ordering::SeqCst);
        IMAGES.lock().unwrap_or_else(|e| e.into_inner()).push(Image { id, base, len, live: Arc::new(AtomicUsize::new(0)) });
        id
    }

    /// The threads of image `id` that have not ended.
    #[no_mangle]
    pub extern "C" fn goofi_rt_image_live(id: u64) -> usize {
        IMAGES.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|i| i.id == id).map_or(0, |i| i.live.load(Ordering::SeqCst))
    }

    #[no_mangle]
    pub extern "C" fn goofi_rt_image_remove(id: u64) {
        IMAGES.lock().unwrap_or_else(|e| e.into_inner()).retain(|i| i.id != id);
    }
}
