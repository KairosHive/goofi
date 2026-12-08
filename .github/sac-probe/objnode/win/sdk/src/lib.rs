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
