//! The node vocabulary of the probe: a small stand-in for `goofi_sdk` with the same shape.
//! A node file is safe Rust that implements `Node`; `export!` makes the C entry and the vtable.
//! The glue is generic, so rustc instantiates it, `catch_unwind` included, in the node's object.

use std::any::Any;
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};

pub const VERSION: u32 = 7;

pub trait Node: Default + Send + 'static {
    fn process(&mut self, input: &[f32]) -> Vec<f32>;
}

/// How a call answers: status 0 with the values as bytes, status 1 with the panic message.
pub type Give = unsafe extern "C" fn(reply: *mut c_void, status: i32, bytes: *const u8, len: usize);

#[repr(C)]
pub struct VTable {
    pub create: unsafe extern "C" fn() -> *mut c_void,
    pub destroy: unsafe extern "C" fn(*mut c_void),
    pub call: unsafe extern "C" fn(node: *mut c_void, input: *const f32, len: usize, reply: *mut c_void, give: Give),
}

/// # Safety
/// The entry of a vtable: called by the host with no argument.
pub unsafe extern "C" fn create<N: Node>() -> *mut c_void {
    match catch_unwind(|| Box::into_raw(Box::new(N::default()))) {
        Ok(node) => node.cast(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// # Safety
/// `node` is a pointer `create::<N>` gave, not yet destroyed.
pub unsafe extern "C" fn destroy<N: Node>(node: *mut c_void) {
    drop(Box::from_raw(node.cast::<N>()));
}

/// # Safety
/// `node` is a live pointer of `create::<N>`, `input` is `len` values, `give` takes `reply`.
pub unsafe extern "C" fn call<N: Node>(node: *mut c_void, input: *const f32, len: usize, reply: *mut c_void, give: Give) {
    let node = &mut *node.cast::<N>();
    let input = std::slice::from_raw_parts(input, len);
    match catch_unwind(AssertUnwindSafe(|| node.process(input))) {
        Ok(values) => give(reply, 0, values.as_ptr().cast(), values.len() * 4),
        Err(payload) => {
            let text = message(payload);
            give(reply, 1, text.as_ptr(), text.len())
        }
    }
}

// ---- r4/S begin: the catch in the runtime library ----
// Windows with shadow stacks ends a process that continues after a `catch` at an address no
// image owns (probe run 17: 0xC0000409, with or without a registered table). `guard` is not
// generic, so its code, and the one `catch` of a call, are in the runtime DLL, a signed image;
// the generic glue below runs the node through a callback that has no `catch`. A panic still
// runs the node's cleanups (drops) in the object: the frame handler calls them as functions and
// they return, so no continuation is in loader memory.

/// Run `f(data)`; a panic it raises is caught HERE, in the runtime library, and answered as its
/// message.
///
/// # Safety
/// `f` may be called with `data`.
#[inline(never)]
pub unsafe fn guard(f: unsafe fn(*mut c_void), data: *mut c_void) -> Result<(), String> {
    // SAFETY: the caller's contract for `f` and `data`.
    catch_unwind(AssertUnwindSafe(|| unsafe { f(data) })).map_err(message)
}

/// [`create`] with its `catch` in the runtime library.
///
/// # Safety
/// The entry of a vtable: called by the host with no argument.
pub unsafe extern "C" fn create_guarded<N: Node>() -> *mut c_void {
    unsafe fn make<N: Node>(out: *mut c_void) {
        *out.cast::<*mut N>() = Box::into_raw(Box::new(N::default()));
    }
    let mut node: *mut N = std::ptr::null_mut();
    match guard(make::<N>, (&mut node as *mut *mut N).cast()) {
        Ok(()) => node.cast(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// [`call`] with its `catch` in the runtime library.
///
/// # Safety
/// `node` is a live pointer of `create_guarded::<N>`, `input` is `len` values, `give` takes `reply`.
pub unsafe extern "C" fn call_guarded<N: Node>(node: *mut c_void, input: *const f32, len: usize, reply: *mut c_void, give: Give) {
    struct Frame<'a, N> {
        node: &'a mut N,
        input: &'a [f32],
        out: Vec<f32>,
    }
    unsafe fn run<N: Node>(frame: *mut c_void) {
        let frame = &mut *frame.cast::<Frame<N>>();
        frame.out = frame.node.process(frame.input);
    }
    let mut frame = Frame { node: &mut *node.cast::<N>(), input: std::slice::from_raw_parts(input, len), out: Vec::new() };
    match guard(run::<N>, (&mut frame as *mut Frame<N>).cast()) {
        Ok(()) => give(reply, 0, frame.out.as_ptr().cast(), frame.out.len() * 4),
        Err(text) => give(reply, 1, text.as_ptr(), text.len()),
    }
}

/// [`export!`] with the `catch` of every entry in the runtime library.
#[macro_export]
macro_rules! export_guarded {
    ($node:ty) => {
        #[no_mangle]
        pub extern "C" fn probe_node() -> *const $crate::VTable {
            static TABLE: $crate::VTable = $crate::VTable { create: $crate::create_guarded::<$node>, destroy: $crate::destroy::<$node>, call: $crate::call_guarded::<$node> };
            &TABLE
        }
        #[no_mangle]
        pub extern "C" fn probe_version() -> u32 {
            $crate::VERSION
        }
    };
}
// ---- r4/S end ----

/// Plain code of the runtime library that a node object calls.
pub fn message(payload: Box<dyn Any + Send>) -> String {
    match payload.downcast::<String>() {
        Ok(text) => format!("panic: {text}"),
        Err(payload) => format!("panic: {}", payload.downcast_ref::<&str>().copied().unwrap_or("?")),
    }
}

pub fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

/// A generic of the runtime library: its code is made in the node's object.
pub fn scale<T: Copy + std::ops::Mul<Output = T>>(x: &mut [T], by: T) {
    for v in x {
        *v = *v * by;
    }
}

/// Data of the runtime library that a node object reads.
pub static TABLE: [f32; 8] = [1.0, 1.5, 2.25, 3.375, 5.0, 7.5, 11.25, 17.0];

#[macro_export]
macro_rules! export {
    ($node:ty) => {
        #[no_mangle]
        pub extern "C" fn probe_node() -> *const $crate::VTable {
            static TABLE: $crate::VTable = $crate::VTable { create: $crate::create::<$node>, destroy: $crate::destroy::<$node>, call: $crate::call::<$node> };
            &TABLE
        }
        #[no_mangle]
        pub extern "C" fn probe_version() -> u32 {
            $crate::VERSION
        }
    };
}

/// r14/A: counters that a node adds to and the host reads, for the fixtures of the holds of the
/// runtime library: what a node's destructor or thread did, also after its image was dropped.
pub mod tally {
    use std::sync::atomic::{AtomicU64, Ordering};

    static TALLY: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];

    pub fn add(i: usize, n: u64) {
        TALLY[i % 8].fetch_add(n, Ordering::SeqCst);
    }

    pub fn get(i: usize) -> u64 {
        TALLY[i % 8].load(Ordering::SeqCst)
    }

    /// The host's read of counter `i`.
    #[no_mangle]
    pub extern "C" fn probe_sdk_tally(i: usize) -> u64 {
        get(i)
    }

    /// The host's add to counter `i`.
    #[no_mangle]
    pub extern "C" fn probe_sdk_tally_add(i: usize, n: u64) {
        add(i, n)
    }
}
