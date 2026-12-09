//! Names for the frames of node code in a backtrace.
//!
//! An image is anonymous memory, not a module the system's symbolizer knows, so std's backtrace
//! shows its frames as `<unknown>`. Each loaded image registers the functions of its objects
//! here (address, size, name); [`symbolize`] answers an instruction address with `name+0xoff`.
//! The runtime library's panic hook asks [`symbolize_c`] for every frame (the host passes it to
//! the runtime once, as `goofi_rt_set_symbolizer`), so a node's panic prints its own names.

use std::sync::Mutex;

/// One function of an image: start address, size in bytes, symbol name.
pub type Function = (u64, u64, String);

struct Entry {
    base: usize,
    len: usize,
    /// Sorted by start address.
    functions: Vec<Function>,
}

static IMAGES: Mutex<Vec<Entry>> = Mutex::new(Vec::new());

/// Name the functions of the image at `base` (`len` bytes) until [`unregister`].
pub fn register(base: usize, len: usize, mut functions: Vec<Function>) {
    functions.sort_by_key(|f| f.0);
    IMAGES.lock().unwrap_or_else(|e| e.into_inner()).push(Entry { base, len, functions });
}

pub fn unregister(base: usize) {
    IMAGES.lock().unwrap_or_else(|e| e.into_inner()).retain(|e| e.base != base);
}

/// How many images are mapped and registered: an image leaves when it is unmapped.
pub fn images() -> usize {
    IMAGES.lock().unwrap_or_else(|e| e.into_inner()).len()
}

/// The function of a registered image that holds `ip`, as `name+0xoff` (the name demangled), or
/// `<image>+0xoff` for an address in an image outside every function.
pub fn symbolize(ip: usize) -> Option<String> {
    let images = IMAGES.lock().unwrap_or_else(|e| e.into_inner());
    let entry = images.iter().find(|e| ip >= e.base && ip < e.base + e.len)?;
    let at = entry.functions.partition_point(|f| f.0 <= ip as u64);
    match at.checked_sub(1).map(|i| &entry.functions[i]) {
        Some((start, size, name)) if (ip as u64) < start + size.max(&1) => Some(format!("{}+{:#x}", crate::caps::readable(name), ip as u64 - start)),
        _ => Some(format!("<image {:#x}>+{:#x}", entry.base, ip - entry.base)),
    }
}

/// The C form of [`symbolize`], as a runtime takes it (`goofi_rt_set_symbolizer`).
pub type Symbolizer = unsafe extern "C" fn(ip: usize, buf: *mut u8, cap: usize) -> usize;

/// [`symbolize`] for the runtime library's panic hook: writes the name into `buf` (at most `cap`
/// bytes, not terminated) and answers its length, or 0 when `ip` is in no image.
///
/// # Safety
/// `buf` is valid for `cap` bytes of writes.
pub unsafe extern "C" fn symbolize_c(ip: usize, buf: *mut u8, cap: usize) -> usize {
    let Some(name) = symbolize(ip) else { return 0 };
    let n = name.len().min(cap);
    // SAFETY: the caller gives `cap` writable bytes at `buf`.
    unsafe { std::ptr::copy_nonoverlapping(name.as_ptr(), buf, n) };
    n
}
