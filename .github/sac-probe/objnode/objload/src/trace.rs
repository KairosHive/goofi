//! Names for the frames of node code in a backtrace.
//!
//! An image is anonymous memory, not a module the system's symbolizer knows, so std's backtrace
//! shows its frames as `<unknown>`. Each loaded image registers the functions of its objects
//! here (address, size, name); [`symbolize`] answers an instruction address with `name+0xoff`.
//! The runtime library's panic hook asks [`symbolize_c`] for every frame (the host passes it to
//! the runtime once, as `goofi_rt_set_symbolizer`), so a node's panic prints its own names.

use std::sync::Mutex;

/// The functions of an image: the start address, the size in bytes and the symbol name of each.
/// The names lie in one text, so a load makes two allocations for them and not one for each
/// function (r11/U: the list is made on every system at every load).
#[derive(Default)]
pub struct Functions {
    names: String,
    /// Start, size, and where the name lies in `names`. Sorted by start once registered.
    list: Vec<(u64, u64, u32, u32)>,
}

impl Functions {
    pub fn push(&mut self, start: u64, size: u64, name: &str) {
        self.list.push((start, size, self.names.len() as u32, name.len() as u32));
        self.names.push_str(name);
    }
}

impl<'a> FromIterator<(u64, u64, &'a str)> for Functions {
    fn from_iter<I: IntoIterator<Item = (u64, u64, &'a str)>>(functions: I) -> Functions {
        // A first size for both: a small node's list then grows no more, and its load pays no
        // run of reallocations (r11/U: 3266 instructions for each load without it, 1112 with it).
        let mut out = Functions { names: String::with_capacity(1024), list: Vec::with_capacity(32) };
        for (start, size, name) in functions {
            out.push(start, size, name);
        }
        out
    }
}

struct Entry {
    base: usize,
    len: usize,
    functions: Functions,
}

static IMAGES: Mutex<Vec<Entry>> = Mutex::new(Vec::new());

/// Name the functions of the image at `base` (`len` bytes) until [`unregister`].
/// A function of size 0 (a format that records none) ends where the next one starts.
pub fn register(base: usize, len: usize, mut functions: Functions) {
    let list = &mut functions.list;
    list.sort_by_key(|f| f.0);
    for i in 0..list.len() {
        if list[i].1 == 0 {
            let end = list.get(i + 1).map_or((base + len) as u64, |next| next.0);
            list[i].1 = end.saturating_sub(list[i].0);
        }
    }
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
    let list = &entry.functions.list;
    let at = list.partition_point(|f| f.0 <= ip as u64);
    match at.checked_sub(1).map(|i| list[i]) {
        Some((start, size, name, len)) if (ip as u64) < start + size.max(1) => Some(format!("{}+{:#x}", crate::caps::readable(&entry.functions.names[name as usize..(name + len) as usize]), ip as u64 - start)),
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

#[cfg(test)]
mod tests {
    use super::*;

    /// r11/U: a format that records no size (COFF, Mach-O) gives 0; the function then ends where
    /// the next one starts, and the last one at the end of the image. An address between two
    /// functions with sizes is in the image and in no function.
    #[test]
    fn names_a_frame_by_the_function_that_holds_it() {
        let base = 0x7000_0000_0000usize;
        let mut functions = Functions::default();
        functions.push(base as u64 + 0x40, 0, "second");
        functions.push(base as u64 + 0x10, 0, "first");
        functions.push(base as u64 + 0x80, 0x10, "sized");
        register(base, 0x100, functions);
        assert_eq!(symbolize(base + 0x10).as_deref(), Some("first+0x0"));
        assert_eq!(symbolize(base + 0x3f).as_deref(), Some("first+0x2f"));
        assert_eq!(symbolize(base + 0x44).as_deref(), Some("second+0x4"));
        assert_eq!(symbolize(base + 0x8f).as_deref(), Some("sized+0xf"));
        assert_eq!(symbolize(base + 0x90), Some(format!("<image {base:#x}>+0x90")));
        assert_eq!(symbolize(base + 0x8), Some(format!("<image {base:#x}>+0x8")));
        assert_eq!(symbolize(base + 0x100), None);
        unregister(base);
        assert_eq!(symbolize(base + 0x10), None);
    }
}
