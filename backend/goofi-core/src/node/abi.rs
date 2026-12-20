//! The half of a node's boundary that is the same whatever engine runs it: the describe symbol
//! every scan parses, and the byte slice a reply or a panic's own words cross on.

use std::ffi::{c_char, c_void, CString};
use std::sync::OnceLock;

/// The `goofi_describe` answer, once per node: the probe schema every out-of-crate node answers,
/// whatever language or engine it belongs to. `cell` is the node's own: every node takes this
/// function from the one runtime library, so a cell here would answer the first node's text
/// for each node after it.
pub fn describe_once(cell: &'static OnceLock<CString>, json: impl FnOnce() -> String) -> *const c_char {
    cell.get_or_init(|| CString::new(json()).expect("no NUL in a manifest")).as_ptr()
}

/// A borrowed byte slice as the boundary spells it.
#[repr(C)]
pub struct Bytes {
    pub ptr: *const u8,
    pub len: usize,
}

impl Bytes {
    pub fn of(s: &[u8]) -> Bytes {
        Bytes { ptr: s.as_ptr(), len: s.len() }
    }

    /// # Safety
    /// `ptr` addresses `len` readable bytes that outlive the slice.
    pub unsafe fn as_slice<'a>(&self) -> &'a [u8] {
        match self.len {
            0 => &[],
            n => std::slice::from_raw_parts(self.ptr, n),
        }
    }
}

/// A request as the boundary spells it: byte runs read as one, so a frame's samples cross by
/// reference rather than being copied into a request around them.
#[repr(C)]
pub struct Segments {
    pub ptr: *const Bytes,
    pub len: usize,
}

impl Segments {
    pub fn of(runs: &[Bytes]) -> Segments {
        Segments { ptr: runs.as_ptr(), len: runs.len() }
    }

    /// # Safety
    /// `ptr` addresses `len` [`Bytes`], each addressing memory that outlives the slices.
    pub unsafe fn as_slices<'a>(&self) -> Vec<&'a [u8]> {
        match self.len {
            0 => Vec::new(),
            n => std::slice::from_raw_parts(self.ptr, n).iter().map(|b| b.as_slice()).collect(),
        }
    }
}

/// The host's collector: the node writes, the host owns the bytes.
pub type Write = unsafe extern "C" fn(sink: *mut c_void, bytes: Bytes);

/// The host's end of [`Write`]. `sink` is the `Vec<u8>` the caller is filling.
///
/// # Safety
/// `sink` is a live `&mut Vec<u8>` and `bytes` names readable memory.
pub unsafe extern "C" fn collect(sink: *mut c_void, bytes: Bytes) {
    (*(sink as *mut Vec<u8>)).extend_from_slice(bytes.as_slice());
}
