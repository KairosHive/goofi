//! macOS: Mach-O objects, code in `MAP_JIT` memory and data in a mapping beside it, the FDE
//! registry of libunwind. See `os` for what each item is.
use crate::objload::image::{Linked, Tables};
use crate::objload::link::{Host, Var};
use crate::objload::model::Format;
use crate::objload::plan::Plan;
use std::ffi::{c_void, CString};
use std::path::Path;

#[repr(C)]
struct DlInfo {
    fname: *const libc::c_char,
    fbase: *mut c_void,
    sname: *const libc::c_char,
    saddr: *mut c_void,
}

extern "C" {
    // libunwind of macOS: register one FDE of code no image owns.
    fn __register_frame(fde: *const u8);
    fn sys_icache_invalidate(start: *mut c_void, len: usize);
    fn dladdr(addr: *const c_void, info: *mut DlInfo) -> i32;
    fn getsectiondata(header: *const c_void, seg: *const libc::c_char, sect: *const libc::c_char, size: *mut usize) -> *mut u8;
}

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn pthread_jit_write_protect_np(enabled: i32);
}

/// The libraries a node object is linked against: files goofi ships, signed with it. Each
/// one's handle and its Mach-O header. The handles are never closed.
pub struct Runtime(Vec<(*mut c_void, usize)>);

unsafe impl Send for Runtime {}
unsafe impl Sync for Runtime {}

impl Runtime {
    pub fn open<P: AsRef<Path>>(paths: &[P]) -> Result<Runtime, String> {
        let mut libraries = Vec::new();
        for path in paths {
            let path = path.as_ref();
            let c = CString::new(path.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
            // SAFETY: a plain dlopen of a signed library goofi ships.
            let handle = unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
            if handle.is_null() {
                let why = unsafe { std::ffi::CStr::from_ptr(libc::dlerror()) }.to_string_lossy().into_owned();
                return Err(format!("{}: {why}", path.display()));
            }
            let probe = unsafe { libc::dlsym(handle, c"goofi_rt_c_symbol".as_ptr()) };
            let mut info = DlInfo { fname: std::ptr::null(), fbase: std::ptr::null_mut(), sname: std::ptr::null(), saddr: std::ptr::null_mut() };
            // SAFETY: dladdr fills `info` for an address of a loaded image.
            if probe.is_null() || unsafe { dladdr(probe, &mut info) } == 0 {
                return Err(format!("{}: not a node runtime (no `goofi_rt_c_symbol`)", path.display()));
            }
            libraries.push((handle, info.fbase as usize));
        }
        Ok(Runtime(libraries))
    }

    /// A symbol of the runtime libraries, by its exact name.
    pub fn symbol(&self, name: &str) -> Option<*const u8> {
        let c = CString::new(name).ok()?;
        self.0.iter().map(|l| unsafe { libc::dlsym(l.0, c.as_ptr()) }).find(|a| !a.is_null()).map(|a| a as *const u8)
    }

    /// The address of `name`: a symbol of a runtime library, a C symbol it lends
    /// (`goofi_rt_c_symbol`), then the process's own.
    fn find(&self, name: &str) -> Option<usize> {
        if let Some(addr) = self.symbol(name) {
            return Some(addr as usize);
        }
        let c = CString::new(name).ok()?;
        if let Some(lend) = self.symbol("goofi_rt_c_symbol") {
            // SAFETY: the runtime's table of C symbols, which takes a NUL-terminated name.
            let lend = unsafe { std::mem::transmute::<*const u8, unsafe extern "C" fn(*const libc::c_char) -> *const c_void>(lend) };
            let addr = unsafe { lend(c.as_ptr()) } as usize;
            if addr != 0 {
                return Some(addr);
            }
        }
        let addr = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c.as_ptr()) } as usize;
        (addr != 0).then_some(addr)
    }

    /// The thread-local descriptor of `name` in a runtime library: what `dlsym` answers when it
    /// is a descriptor of the library's `__thread_vars`, else the descriptor whose variable,
    /// for this thread, is at the address `dlsym` answered.
    fn tlv(&self, name: &str) -> Option<usize> {
        let addr = self.find(name)?;
        for (_, base) in &self.0 {
            let mut size = 0usize;
            // SAFETY: `base` is the Mach-O header of a loaded library.
            let vars = unsafe { getsectiondata(*base as *const c_void, c"__DATA".as_ptr(), c"__thread_vars".as_ptr(), &mut size) } as usize;
            if vars == 0 {
                continue;
            }
            if addr >= vars && addr < vars + size {
                return Some(addr);
            }
            for d in (vars..vars + size).step_by(24) {
                // SAFETY: a descriptor of the library: its thunk answers the variable's address.
                let thunk = unsafe { *(d as *const unsafe extern "C" fn(usize) -> usize) };
                if unsafe { thunk(d) } == addr {
                    return Some(d);
                }
            }
        }
        None
    }
}

struct Live<'a>(&'a Runtime);

impl Host for Live<'_> {
    fn find(&mut self, name: &str) -> Option<u64> {
        self.0.find(name).map(|a| a as u64)
    }
    fn thread_local(&mut self, name: &str) -> Option<Var> {
        self.0.tlv(name).map(|a| Var::Descriptor(a as u64))
    }
}

/// Make the calling thread's view of `MAP_JIT` memory writable (`true`) or executable.
unsafe fn jit_writable(writable: bool) {
    #[cfg(target_arch = "aarch64")]
    pthread_jit_write_protect_np(if writable { 0 } else { 1 });
    let _ = writable;
}

/// The image's memory: the code in a `MAP_JIT` mapping, the data in a mapping after it where
/// the system has room, and the linked bytes until `seal` copies them in.
pub(crate) struct Space {
    text: (usize, usize),
    data: (usize, usize),
    /// The image offset where the data starts.
    split: usize,
    staged: Vec<u8>,
}

impl Space {
    pub(crate) fn map(_rt: &Runtime, split: usize, size: usize) -> Result<Space, String> {
        let grain = Format::Macho.grain(crate::objload::image::here());
        let text_len = split.max(grain);
        let data_len = (size - split).max(grain);
        // SAFETY: fresh private anonymous mappings that only the load knows.
        unsafe {
            let text = libc::mmap(std::ptr::null_mut(), text_len, libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC, libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_JIT, -1, 0);
            if text == libc::MAP_FAILED {
                return Err(format!("mmap(MAP_JIT) of {text_len} bytes: {} (a hardened runtime needs the allow-jit entitlement)", std::io::Error::last_os_error()));
            }
            let text = text as usize;
            let hint = text + text_len;
            let data = libc::mmap(hint as *mut c_void, data_len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANON, -1, 0);
            if data == libc::MAP_FAILED {
                libc::munmap(text as *mut c_void, text_len);
                return Err(format!("{} (mmap: {})", crate::objload::image::no_room(text_len + data_len), std::io::Error::last_os_error()));
            }
            Ok(Space { text: (text, text_len), data: (data as usize, data_len), split, staged: vec![0u8; size] })
        }
    }

    /// Copy the linked bytes in: the code while this thread's view of `MAP_JIT` memory is
    /// writable, then the data, and the constants to read only.
    pub(crate) fn seal(&mut self, text: usize, ro: usize) -> Result<(), String> {
        let bytes = std::mem::take(&mut self.staged);
        // SAFETY: the two mappings hold `text` and `bytes.len() - text` bytes at the least.
        unsafe {
            jit_writable(true);
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), self.text.0 as *mut u8, text);
            jit_writable(false);
            sys_icache_invalidate(self.text.0 as *mut c_void, self.text.1);
            std::ptr::copy_nonoverlapping(bytes[text..].as_ptr(), self.data.0 as *mut u8, bytes.len() - text);
            if ro > 0 && libc::mprotect(self.data.0 as *mut c_void, ro, libc::PROT_READ) != 0 {
                return Err(format!("mprotect: {}", std::io::Error::last_os_error()));
            }
        }
        Ok(())
    }

    /// The memory of a load that failed goes back.
    pub(crate) fn release(&mut self) {
        // SAFETY: the mappings `map` made; no pointer into them has left the load.
        unsafe {
            libc::munmap(self.text.0 as *mut c_void, self.text.1);
            libc::munmap(self.data.0 as *mut c_void, self.data.1);
        }
    }
}

/// Relocate `plan` for `space` against `rt`.
pub(crate) fn link(plan: &Plan, space: &mut Space, rt: &Runtime) -> Result<Linked, String> {
    plan.write(space.text.0 as u64, space.data.0 as u64, &mut space.staged, &mut Live(rt))
}

/// Give libunwind each FDE of the image, and those written from compact encodings: their
/// buffer lives as long as the image does, for the life of the process.
pub(crate) fn register(space: &Space, tables: Tables) -> Result<(), String> {
    let synthetic = tables.synthetic.0.leak();
    // SAFETY: relocated FDEs of the image and of the buffer, both alive for good.
    unsafe {
        for fde in tables.fdes {
            __register_frame((space.data.0 + fde - space.split) as *const u8);
        }
        for fde in tables.synthetic.1 {
            __register_frame(synthetic.as_ptr().add(fde));
        }
    }
    Ok(())
}
