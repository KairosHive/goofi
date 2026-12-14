//! macOS: Mach-O objects, code in `MAP_JIT` memory and data in a mapping beside it, the FDE
//! registry of libunwind, a thread-specific key for the image's thread-locals. See `crate::os`
//! for what each item is.

use crate::image::{Linked, Tables};
use crate::link::{Block, Host, Var};
use crate::model::Format;
use crate::plan::Plan;
use std::ffi::{c_void, CString};

use std::path::Path;

mod grants;
#[path = "../libraries.rs"]
mod libraries;
mod tls;
pub use libraries::Libraries;
#[path = "../unix.rs"]
mod unix;
pub(crate) use unix::identity;

/// macOS has no bounded name: no checked version, and no refusal of one.
pub(crate) fn checked(_name: &str) -> Option<u64> {
    None
}

pub(crate) fn refusals() -> Vec<(String, u64)> {
    Vec::new()
}

pub const HERE: crate::System = crate::System::Macos;

extern "C" {
    // libunwind of macOS: register one FDE of code no image owns.
    fn __register_frame(fde: *const u8);
    fn __deregister_frame(fde: *const u8);
    fn sys_icache_invalidate(start: *mut c_void, len: usize);
}

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn pthread_jit_write_protect_np(enabled: i32);
}

/// The libraries a node object is linked against: files goofi ships, signed with it.
pub struct Runtime {
    libraries: Vec<(*mut c_void, usize)>,
    hooks: crate::holds::Hooks,
}

unsafe impl Send for Runtime {}
unsafe impl Sync for Runtime {}

#[repr(C)]
struct DlInfo {
    fname: *const libc::c_char,
    fbase: *mut c_void,
    sname: *const libc::c_char,
    saddr: *mut c_void,
}

extern "C" {
    fn dladdr(addr: *const c_void, info: *mut DlInfo) -> i32;
    fn getsectiondata(header: *const c_void, seg: *const libc::c_char, sect: *const libc::c_char, size: *mut usize) -> *mut u8;
}

fn image_base(addr: usize) -> usize {
    let mut info = DlInfo { fname: std::ptr::null(), fbase: std::ptr::null_mut(), sname: std::ptr::null(), saddr: std::ptr::null_mut() };
    // SAFETY: dladdr fills `info` for an address of a loaded image.
    if unsafe { dladdr(addr as *const c_void, &mut info) } == 0 {
        return 0;
    }
    info.fbase as usize
}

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
            let probe = unsafe { libc::dlsym(handle, c"goofi_rt_c_symbol".as_ptr()) } as usize;
            if probe == 0 {
                return Err(format!("{}: not a node runtime (no `goofi_rt_c_symbol`)", path.display()));
            }
            libraries.push((handle, image_base(probe)));
        }
        let mut rt = Runtime { libraries, hooks: Default::default() };
        rt.hooks = crate::holds::Hooks::of(&|name| rt.symbol(name));
        Ok(rt)
    }

    /// The runtime library's functions of the holds.
    pub(crate) fn hooks(&self) -> &crate::holds::Hooks {
        &self.hooks
    }

    pub fn symbol(&self, name: &str) -> Option<*const u8> {
        self.find(name).filter(|f| f.1).map(|f| f.0 as *const u8)
    }

    /// r8/J: the address a C name of the loader's list binds to without the system grant:
    /// the runtime library's export, the C symbol it lends, or the process's own (`dlsym`).
    /// What `objhost names` checks.
    pub fn c_address(&self, name: &str) -> Option<usize> {
        self.find(name).map(|f| f.0)
    }

    pub(crate) fn find(&self, name: &str) -> Option<(usize, bool)> {
        let c = CString::new(name).ok()?;
        for (handle, base) in &self.libraries {
            let addr = unsafe { libc::dlsym(*handle, c.as_ptr()) } as usize;
            if addr != 0 {
                return Some((addr, image_base(addr) == *base));
            }
        }
        for (handle, _) in &self.libraries {
            let lend = unsafe { libc::dlsym(*handle, c"goofi_rt_c_symbol".as_ptr()) };
            // SAFETY: the runtime's table of C symbols, which takes a NUL-terminated name.
            let lend = unsafe { std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*const libc::c_char) -> *const c_void>(lend) };
            let addr = unsafe { lend(c.as_ptr()) } as usize;
            if addr != 0 {
                return Some((addr, false));
            }
        }
        let addr = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c.as_ptr()) } as usize;
        (addr != 0).then_some((addr, false))
    }

    /// The thread-local descriptor of `name` in a runtime library: what `dlsym` answers when it
    /// is a descriptor of the library's `__thread_vars`, else the descriptor whose variable,
    /// for this thread, is at the address `dlsym` answered.
    fn tlv(&self, name: &str) -> Option<usize> {
        let (addr, true) = self.find(name)? else { return None };
        for (_, base) in &self.libraries {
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

/// The runtime, the grant's libraries, and the image's key once the link has asked for one.
struct Live<'a>(&'a Runtime, Option<&'a crate::Libraries>, Option<Place>);

impl Host for Live<'_> {
    fn granted(&mut self, name: &str) -> Option<Result<u64, String>> {
        let libs = self.1?;
        crate::caps::system_import(name, crate::System::Macos).then(|| libs.find(name).ok_or_else(|| libs.refusal(name)))
    }
    fn selector(&mut self, name: &str) -> Option<u64> {
        let register = self.1?.find("sel_registerName")?;
        let c = std::ffi::CString::new(name).ok()?;
        // SAFETY: libobjc's `sel_registerName` takes a NUL-terminated name and answers the
        // process's one selector for it.
        Some(unsafe { std::mem::transmute::<u64, extern "C" fn(*const libc::c_char) -> *const c_void>(register)(c.as_ptr()) } as u64)
    }
    fn find(&mut self, name: &str) -> Option<(u64, bool)> {
        self.0.find(name).map(|(a, r)| (a as u64, r))
    }
    fn forward(&mut self, which: usize, real: u64, _ours: u64) -> Option<u64> {
        crate::holds::forward(self.0, which, real)
    }
    fn thread_local(&mut self, name: &str) -> Option<Var> {
        self.0.tlv(name).map(|a| Var::Descriptor(a as u64))
    }
    /// The node's own thread-locals: a place in the arena, the loader's key and thunk in every
    /// descriptor. The template is at `at` once the data is copied in.
    fn tls_block(&mut self, template: &[u8], at: u64, align: usize) -> Result<Block, String> {
        let (place, thunk, key) = tls::place(at as usize, template.len(), align)?;
        let block = Block::Key(thunk as u64, key as u64, place.offset() as u64);
        self.2 = Some(Place(place));
        Ok(block)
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
    pub(crate) fn map(_rt: &Runtime, split: usize, size: usize, far: bool) -> Result<Space, String> {
        if far {
            return Err("the far placement is a form of the Windows bench".into());
        }
        let grain = Format::Macho.grain(crate::image::here());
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
                return Err(format!("{} (mmap: {})", crate::image::no_room(text_len + data_len), std::io::Error::last_os_error()));
            }
            Ok(Space { text: (text, text_len), data: (data as usize, data_len), split, staged: vec![0u8; size] })
        }
    }

    /// The code mapping: where it starts and how long it is.
    pub(crate) fn range(&self) -> (usize, usize) {
        self.text
    }

    /// The writable data: a mapping of its own.
    pub(crate) fn data(&self) -> (usize, usize) {
        self.data
    }

    /// The bytes of address space the image takes: both mappings.
    pub(crate) fn bytes(&self) -> usize {
        self.text.1 + self.data.1
    }

    /// Copy the linked bytes in: the code while this thread's view of `MAP_JIT` memory is
    /// writable, then the data, and the constants to read only.
    pub(crate) fn seal(&mut self, text: usize, ro: usize, memfd: bool) -> Result<(), String> {
        if memfd {
            return Err("a memfd behind the text is a form of Linux".into());
        }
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

    /// The memory goes back: a load that failed, or a retired range.
    pub(crate) fn release(&mut self) {
        // SAFETY: the mappings `map` made, and no pointer into them has left the load or is used.
        unsafe {
            if self.text.1 > 0 {
                libc::munmap(self.text.0 as *mut c_void, self.text.1);
            }
            libc::munmap(self.data.0 as *mut c_void, self.data.1);
        }
    }

    /// The code range keeps no access, so a stale pointer into it faults; the data range is
    /// replaced by an inaccessible one. A code range the system does not let go of its access
    /// is given back at once, and then is no range of this image.
    pub(crate) fn retire(&mut self) {
        // SAFETY: the mappings are what `map` made.
        unsafe {
            if libc::mprotect(self.text.0 as *mut c_void, self.text.1, libc::PROT_NONE) != 0 {
                libc::munmap(self.text.0 as *mut c_void, self.text.1);
                self.text.1 = 0;
            }
            libc::mmap(self.data.0 as *mut c_void, self.data.1, libc::PROT_NONE, libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_FIXED, -1, 0);
        }
    }
}

/// The image's place in the thread-local arena. It goes back when the image is dropped, unless
/// it is kept.
pub(crate) struct Place(tls::Place);

impl Place {
    pub(crate) fn enter(&self) {
        self.0.enter();
    }

    /// Every thread's arena made from now on starts with the template; this one gets it now.
    pub(crate) fn publish(&mut self, _space: &Space, _plan: &Plan) {
        self.0.publish();
    }

    pub(crate) fn keep(&mut self) {
        self.0.keep();
    }
}

/// Relocate `plan` for `space` against `rt` (and `libs`, the grant's libraries).
pub(crate) fn link(plan: &Plan, space: &mut Space, rt: &Runtime, libs: Option<&crate::Libraries>) -> Result<(Linked, Option<Place>), String> {
    let mut live = Live(rt, libs, None);
    let linked = plan.write(space.text.0 as u64, space.data.0 as u64, &mut space.staged, &mut live)?;
    Ok((linked, live.2))
}

/// The registered FDEs of one image.
#[derive(Default)]
pub(crate) struct Unwind {
    fdes: Vec<usize>,
    /// The FDEs written from compact encodings (registered from this buffer).
    synthetic: Vec<u8>,
}

impl Unwind {
    pub(crate) fn register(space: &Space, tables: Tables) -> Result<Unwind, String> {
        let mut unwind = Unwind { fdes: Vec::new(), synthetic: tables.synthetic.0 };
        // SAFETY: relocated FDEs of the image and of the buffer, alive until `remove`.
        unsafe {
            for fde in tables.fdes {
                let fde = space.data.0 + fde - space.split;
                __register_frame(fde as *const u8);
                unwind.fdes.push(fde);
            }
            for fde in tables.synthetic.1 {
                __register_frame(unwind.synthetic.as_ptr().add(fde));
                unwind.fdes.push(unwind.synthetic.as_ptr() as usize + fde);
            }
        }
        Ok(unwind)
    }

    pub(crate) fn remove(&mut self) {
        for fde in self.fdes.drain(..) {
            // SAFETY: the FDEs were registered by `register`.
            unsafe { __deregister_frame(fde as *const u8) };
        }
    }

    /// Registered FDEs point into the buffer for the life of the process.
    pub(crate) fn leak(&mut self) {
        std::mem::forget(std::mem::take(&mut self.synthetic));
    }

    pub(crate) fn eh_targets(&self) -> (usize, Option<u32>) {
        (0, None)
    }

    pub(crate) fn eh_addresses(&self) -> &[u64] {
        &[]
    }
}
