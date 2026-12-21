//! Linux: ELF objects, `mmap` near the runtime library, libgcc's frame registry. See `os` for
//! what each item is.
use crate::objload::image::{Linked, Tables};
use crate::objload::link::{Host, Var};
use crate::objload::model::Format;
use crate::objload::plan::Plan;
use crate::objload::Arch;
use std::ffi::{c_char, c_void, CString};
use std::path::Path;

mod tls;

extern "C" {
    // libgcc's registry of unwind tables that no loaded library owns.
    fn __register_frame(begin: *const u8);
}

/// The libraries a node object is linked against: files goofi ships, opened by the system
/// loader. Each one's handle and its base address. The handles are never closed.
pub struct Runtime(Vec<(*mut c_void, usize)>);

// The handles are process-wide.
unsafe impl Send for Runtime {}
unsafe impl Sync for Runtime {}

impl Runtime {
    pub fn open<P: AsRef<Path>>(paths: &[P]) -> Result<Runtime, String> {
        #[repr(C)]
        struct LinkMap {
            addr: usize,
        }
        let mut libraries = Vec::new();
        for path in paths {
            let path = path.as_ref();
            let c = CString::new(path.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
            // SAFETY: a plain dlopen; the symbols are bound now and stay private to the handle.
            let handle = unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
            if handle.is_null() {
                let why = unsafe { std::ffi::CStr::from_ptr(libc::dlerror()) }.to_string_lossy().into_owned();
                return Err(format!("{}: {why}", path.display()));
            }
            let mut map: *const LinkMap = std::ptr::null();
            // SAFETY: RTLD_DI_LINKMAP stores a `link_map *`, whose first word is the base.
            if unsafe { libc::dlinfo(handle, libc::RTLD_DI_LINKMAP, &mut map as *mut _ as *mut c_void) } != 0 || map.is_null() {
                return Err(format!("{}: no link map", path.display()));
            }
            libraries.push((handle, unsafe { (*map).addr }));
        }
        Ok(Runtime(libraries))
    }

    /// A symbol of the runtime libraries (a handle also answers for the C library it depends
    /// on), by its exact name.
    pub fn symbol(&self, name: &str) -> Option<*const u8> {
        let c = CString::new(name).ok()?;
        self.0.iter().map(|l| unsafe { libc::dlsym(l.0, c.as_ptr()) }).find(|a| !a.is_null()).map(|a| a as *const u8)
    }

    /// The address of `name`: a symbol of a runtime library, a C symbol it lends
    /// (`goofi_rt_c_symbol`: the compiler builtins it links and does not export), then the
    /// process's own.
    fn find(&self, name: &str) -> Option<usize> {
        if let Some(addr) = self.symbol(name) {
            return Some(addr as usize);
        }
        let c = CString::new(name).ok()?;
        if let Some(lend) = self.symbol("goofi_rt_c_symbol") {
            // SAFETY: the runtime's table of C symbols, which takes a NUL-terminated name.
            let lend = unsafe { std::mem::transmute::<*const u8, unsafe extern "C" fn(*const c_char) -> *const c_void>(lend) };
            let addr = unsafe { lend(c.as_ptr()) } as usize;
            if addr != 0 {
                return Some(addr);
            }
        }
        let addr = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c.as_ptr()) } as usize;
        (addr != 0).then_some(addr)
    }
}

struct Live<'a>(&'a Runtime);

impl Host for Live<'_> {
    fn find(&mut self, name: &str) -> Option<u64> {
        self.0.find(name).map(|a| a as u64)
    }
    fn thread_local(&mut self, name: &str) -> Option<Var> {
        tls::locate(self.0.find(name)?).map(|(m, o)| Var::Pair(m as u64, o as u64))
    }
    fn tls_entry(&mut self) -> Option<u64> {
        tls::entry().map(|e| e as u64)
    }
}

/// A fresh writable mapping of `len` bytes, below the runtime library when the system has a
/// hole there, so that calls into the runtime are direct. The hints go from near to far, the
/// near ones in small steps: an ARM64 call reaches 128 MiB, and the room below the library is
/// not all free (the allocator of each thread of the process reserves 64 MiB there).
fn map_near(rt: &Runtime, len: usize) -> Result<usize, String> {
    const NEAR: usize = 4 << 20;
    const FAR: usize = 64 << 20;
    let anon = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS;
    let below = (1..32).map(|k| k * NEAR).chain((2..8).map(|k| k * FAR));
    let hints = rt.0.iter().map(|l| l.1).min().into_iter().flat_map(|low| below.clone().filter_map(move |far| low.checked_sub(len + far)));
    for hint in hints.chain(std::iter::once(0)) {
        let hint = hint & !(Format::Elf.grain(here()) - 1);
        // A hint that is taken fails at once where the system knows `MAP_FIXED_NOREPLACE`;
        // an older system gives another place, which is given back below.
        let exact = if hint == 0 { 0 } else { libc::MAP_FIXED_NOREPLACE };
        // SAFETY: a fresh private mapping; with a hint and no MAP_FIXED it never replaces one.
        let at = unsafe { libc::mmap(hint as *mut c_void, len, libc::PROT_READ | libc::PROT_WRITE, anon | exact, -1, 0) };
        if at == libc::MAP_FAILED {
            continue;
        }
        if hint == 0 || at as usize == hint {
            return Ok(at as usize);
        }
        unsafe { libc::munmap(at, len) };
    }
    Err(format!("{} (mmap: {})", crate::objload::image::no_room(len), std::io::Error::last_os_error()))
}

/// The instruction cache of AArch64 does not see what the data side wrote: clean the data
/// cache to the point of unification and drop the stale instructions, line by line.
#[cfg(target_arch = "aarch64")]
unsafe fn sync_icache(start: usize, len: usize) {
    let ctr: u64;
    std::arch::asm!("mrs {}, ctr_el0", out(reg) ctr);
    let dline = 4usize << ((ctr >> 16) & 0xf);
    let iline = 4usize << (ctr & 0xf);
    let mut at = start & !(dline - 1);
    while at < start + len {
        std::arch::asm!("dc cvau, {}", in(reg) at);
        at += dline;
    }
    std::arch::asm!("dsb ish");
    at = start & !(iline - 1);
    while at < start + len {
        std::arch::asm!("ic ivau, {}", in(reg) at);
        at += iline;
    }
    std::arch::asm!("dsb ish", "isb");
}

#[cfg(not(target_arch = "aarch64"))]
unsafe fn sync_icache(_start: usize, _len: usize) {}

fn here() -> Arch {
    crate::objload::image::here()
}

/// The image's memory: one mapping, the text first.
pub(crate) struct Space {
    base: usize,
    len: usize,
}

impl Space {
    pub(crate) fn map(rt: &Runtime, _text: usize, size: usize) -> Result<Space, String> {
        // SAFETY: sysconf reads a constant of the system.
        let kernel = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
        if kernel > Format::Elf.grain(here()) {
            return Err(format!("this system's pages are {kernel} bytes, larger than the image's grain of {}", Format::Elf.grain(here())));
        }
        Ok(Space { base: map_near(rt, size)?, len: size })
    }

    /// Seal: code is never writable and executable at once.
    pub(crate) fn seal(&mut self, text: usize, ro: usize) -> Result<(), String> {
        let base = self.base;
        // SAFETY: the two ranges are whole pages of the mapping.
        unsafe {
            if text > 0 && libc::mprotect(base as *mut c_void, text, libc::PROT_READ | libc::PROT_EXEC) != 0 {
                return Err(format!("the system refused executable memory: {}", std::io::Error::last_os_error()));
            }
            if ro > 0 && libc::mprotect((base + text) as *mut c_void, ro, libc::PROT_READ) != 0 {
                return Err(format!("mprotect: {}", std::io::Error::last_os_error()));
            }
            sync_icache(base, text);
        }
        Ok(())
    }

    /// The memory of a load that failed goes back.
    pub(crate) fn release(&mut self) {
        // SAFETY: the mapping `map` made; no pointer into it has left the load.
        unsafe { libc::munmap(self.base as *mut c_void, self.len) };
    }
}

/// Relocate `plan` into `space` against `rt`.
pub(crate) fn link(plan: &Plan, space: &mut Space, rt: &Runtime) -> Result<Linked, String> {
    // SAFETY: the mapping is `len` fresh, zeroed, writable bytes that only the load knows.
    let bytes = unsafe { std::slice::from_raw_parts_mut(space.base as *mut u8, space.len) };
    plan.write(space.base as u64, (space.base + plan.text) as u64, bytes, &mut Live(rt))
}

/// Give libgcc each relocated `.eh_frame` of the image.
pub(crate) fn register(space: &Space, tables: Tables) -> Result<(), String> {
    for at in tables.eh_frames {
        // SAFETY: a relocated `.eh_frame` with a zero terminator after it, mapped for good.
        unsafe { __register_frame((space.base + at) as *const u8) };
    }
    Ok(())
}
