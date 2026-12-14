//! Linux: ELF objects, `mmap` near the runtime library, libgcc's frame registry, the static
//! thread-local arena. See `crate::os` for what each item is.

use crate::link::{Block, Host, Var};
use crate::model::Format;
use crate::image::{Linked, Tables};
use crate::Arch;
use std::ffi::{c_void, CString};
use std::path::Path;

mod bounded;
#[path = "../tally.rs"]
mod tally;
mod grants;
#[path = "../libraries.rs"]
mod libraries;
mod tls;
pub use libraries::Libraries;
pub(crate) use bounded::checked;
pub(crate) use tally::refusals;
#[path = "../unix.rs"]
mod unix;
pub(crate) use unix::identity;

/// The object format rustc emits for this system.
use crate::plan::Plan;
pub const HERE: crate::System = crate::System::Linux;

extern "C" {
    // libgcc's registry of unwind tables that no loaded library owns.
    fn __register_frame(begin: *const u8);
    fn __deregister_frame(begin: *const u8);
}

/// The libraries a node object is linked against: files goofi ships, opened by the system loader.
pub struct Runtime {
    /// Each library's handle and the range its image occupies.
    libraries: Vec<(*mut c_void, usize, usize)>,
    hooks: crate::holds::Hooks,
}

// The handles are process-wide and never closed.
unsafe impl Send for Runtime {}
unsafe impl Sync for Runtime {}

impl Runtime {
    pub fn open<P: AsRef<Path>>(paths: &[P]) -> Result<Runtime, String> {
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
            let (lo, hi) = extent(handle).ok_or_else(|| format!("{}: no program headers", path.display()))?;
            libraries.push((handle, lo, hi));
        }
        let mut rt = Runtime { libraries, hooks: Default::default() };
        rt.hooks = crate::holds::Hooks::of(&|name| rt.symbol(name));
        Ok(rt)
    }

    /// The runtime library's functions of the holds.
    pub(crate) fn hooks(&self) -> &crate::holds::Hooks {
        &self.hooks
    }

    /// An export of the runtime libraries, by its exact name.
    pub fn symbol(&self, name: &str) -> Option<*const u8> {
        self.find(name).filter(|f| f.1).map(|f| f.0 as *const u8)
    }

    /// r8/J: the address a C name of the loader's list binds to without the system grant:
    /// the runtime library's export, the C symbol it lends, the process's own (`dlsym`), or
    /// for `__tls_get_addr` the loader's own entry. What `objhost names` checks.
    pub fn c_address(&self, name: &str) -> Option<usize> {
        if name == "__tls_get_addr" {
            return Some(tls::entry());
        }
        self.find(name).map(|f| f.0)
    }

    /// The address of `name` in a runtime library, and whether that library itself defines it
    /// (a handle also answers for the C library it depends on). The C symbols a library lends
    /// (`goofi_rt_c_symbol`: the compiler builtins it links, which it does not export) come
    /// next, then the process's own.
    fn find(&self, name: &str) -> Option<(usize, bool)> {
        // r8/K: a bounded name binds goofi's checked version, never the system's own.
        if let Some(addr) = crate::bounded::address(crate::caps::undecorate(name, crate::System::Linux)) {
            return Some((addr as usize, false));
        }
        let c = CString::new(name).ok()?;
        for (handle, lo, hi) in &self.libraries {
            let addr = unsafe { libc::dlsym(*handle, c.as_ptr()) } as usize;
            if addr != 0 {
                return Some((addr, addr >= *lo && addr < *hi));
            }
        }
        for (handle, ..) in &self.libraries {
            let lend = unsafe { libc::dlsym(*handle, c"goofi_rt_c_symbol".as_ptr()) };
            if !lend.is_null() {
                // SAFETY: the runtime's table of C symbols, which takes a NUL-terminated name.
                let lend = unsafe { std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*const libc::c_char) -> *const c_void>(lend) };
                let addr = unsafe { lend(c.as_ptr()) } as usize;
                if addr != 0 {
                    return Some((addr, false));
                }
            }
        }
        let addr = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c.as_ptr()) } as usize;
        (addr != 0).then_some((addr, false))
    }

    fn low(&self) -> Option<usize> {
        self.libraries.iter().map(|l| l.1).min()
    }
}

/// The address range of a loaded library, from its link map and program headers.
fn extent(handle: *mut c_void) -> Option<(usize, usize)> {
    #[repr(C)]
    struct LinkMap {
        addr: usize,
        name: *const libc::c_char,
    }
    let mut map: *const LinkMap = std::ptr::null();
    // SAFETY: RTLD_DI_LINKMAP stores a `link_map *`.
    if unsafe { libc::dlinfo(handle, libc::RTLD_DI_LINKMAP, &mut map as *mut _ as *mut c_void) } != 0 || map.is_null() {
        return None;
    }
    struct Find {
        base: usize,
        range: Option<(usize, usize)>,
    }
    unsafe extern "C" fn visit(info: *mut libc::dl_phdr_info, _size: usize, data: *mut c_void) -> i32 {
        let find = &mut *(data as *mut Find);
        let info = &*info;
        if info.dlpi_addr as usize != find.base {
            return 0;
        }
        let (mut lo, mut hi) = (usize::MAX, 0);
        for i in 0..info.dlpi_phnum as usize {
            let ph = &*info.dlpi_phdr.add(i);
            if ph.p_type == libc::PT_LOAD {
                lo = lo.min(find.base + ph.p_vaddr as usize);
                hi = hi.max(find.base + (ph.p_vaddr + ph.p_memsz) as usize);
            }
        }
        find.range = Some((lo, hi));
        1
    }
    let mut find = Find { base: unsafe { (*map).addr }, range: None };
    unsafe { libc::dl_iterate_phdr(Some(visit), &mut find as *mut Find as *mut c_void) };
    find.range
}

/// Write the `len` bytes of text at `base` to a sealed memfd and map it read+execute there.
unsafe fn map_text_memfd(base: usize, len: usize) -> Result<(), String> {
    let fd = libc::memfd_create(c"goofi-node-text".as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING);
    if fd < 0 {
        return Err(format!("memfd_create: {}", std::io::Error::last_os_error()));
    }
    let mut off = 0usize;
    while off < len {
        let n = libc::pwrite(fd, (base + off) as *const c_void, len - off, off as libc::off_t);
        if n <= 0 {
            let why = std::io::Error::last_os_error();
            libc::close(fd);
            return Err(format!("write to memfd: {why}"));
        }
        off += n as usize;
    }
    // The file can no longer change, so the executable view is the code that was written.
    libc::fcntl(fd, libc::F_ADD_SEALS, libc::F_SEAL_WRITE | libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL);
    let at = libc::mmap(base as *mut c_void, len, libc::PROT_READ | libc::PROT_EXEC, libc::MAP_SHARED | libc::MAP_FIXED, fd, 0);
    libc::close(fd);
    if at == libc::MAP_FAILED {
        return Err(format!("the system refused a memfd-backed executable mapping: {}", std::io::Error::last_os_error()));
    }
    Ok(())
}

struct Live<'a>(&'a Runtime, Option<tls::arena::Place>, Option<&'a crate::Libraries>);

impl Host for Live<'_> {
    fn granted(&mut self, name: &str) -> Option<Result<u64, String>> {
        let libs = self.2?;
        let system = crate::System::Linux;
        // r8/K: under the system grant a bounded name binds the system's own function from
        // the grant's libraries, as before; with none of them it keeps the checked version.
        if crate::bounded::is_bounded(crate::caps::undecorate(name, system), system) {
            return libs.find(name).map(Ok);
        }
        crate::caps::system_import(crate::caps::undecorate(name, system), system).then(|| libs.find(name).ok_or_else(|| libs.refusal(name)))
    }
    /// The static arena: the template at one offset from the thread pointer in every thread.
    fn tls_block(&mut self, template: &[u8], _at: u64, align: usize) -> Result<Block, String> {
        let (place, offset) = tls::arena::place(template, align)?;
        self.1 = Some(place);
        Ok(Block::Fixed(offset as i64))
    }
    fn find(&mut self, name: &str) -> Option<(u64, bool)> {
        self.0.find(name).map(|(a, r)| (a as u64, r))
    }
    fn forward(&mut self, which: usize, real: u64, _ours: u64) -> Option<u64> {
        crate::holds::forward(self.0, which, real)
    }
    fn thread_local(&mut self, name: &str) -> Option<Var> {
        let (addr, _) = self.0.find(name)?;
        tls::locate(addr).map(|(m, o)| Var::Pair(m as u64, o as u64))
    }
    fn tls_entry(&mut self) -> Option<u64> {
        Some(tls::entry() as u64)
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
    let hints = rt.low().into_iter().flat_map(|low| below.clone().filter_map(move |far| low.checked_sub(len + far)));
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
    Err(format!("{} (mmap: {})", crate::image::no_room(len), std::io::Error::last_os_error()))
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
    crate::image::here()
}

/// The image's memory: one mapping, the text first.
pub(crate) struct Space {
    base: usize,
    len: usize,
}

impl Space {
    pub(crate) fn map(rt: &Runtime, _text: usize, size: usize, far: bool) -> Result<Space, String> {
        if far {
            return Err("the far placement is a form of the Windows bench".into());
        }
        // SAFETY: sysconf reads a constant of the system.
        let kernel = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
        if kernel > Format::Elf.grain(here()) {
            return Err(format!("this system's pages are {kernel} bytes, larger than the image's grain of {}", Format::Elf.grain(here())));
        }
        Ok(Space { base: map_near(rt, size)?, len: size })
    }

    /// The mapping: where it starts and how long it is.
    pub(crate) fn range(&self) -> (usize, usize) {
        (self.base, self.len)
    }

    /// The writable data: in the one mapping.
    pub(crate) fn data(&self) -> (usize, usize) {
        self.range()
    }

    /// The bytes of address space the image takes.
    pub(crate) fn bytes(&self) -> usize {
        self.len
    }

    /// Seal: code is never writable and executable at once.
    pub(crate) fn seal(&mut self, text: usize, ro: usize, memfd: bool) -> Result<(), String> {
        let base = self.base;
        // SAFETY: the two ranges are whole pages of the mapping.
        unsafe {
            if text > 0 && memfd {
                map_text_memfd(base, text)?;
            } else if text > 0 && libc::mprotect(base as *mut c_void, text, libc::PROT_READ | libc::PROT_EXEC) != 0 {
                return Err(format!("the system refused executable memory: {}", std::io::Error::last_os_error()));
            }
            if ro > 0 && libc::mprotect((base + text) as *mut c_void, ro, libc::PROT_READ) != 0 {
                return Err(format!("mprotect: {}", std::io::Error::last_os_error()));
            }
            sync_icache(base, text);
        }
        Ok(())
    }

    /// The memory goes back: a load that failed, or a retired range.
    pub(crate) fn release(&mut self) {
        // SAFETY: the range is the mapping `map` made, and no pointer into it has left the load
        // or is used.
        unsafe { libc::munmap(self.base as *mut c_void, self.len) };
    }

    /// Take every access away and keep the range: a stale pointer into it faults and no later
    /// mapping can land there.
    pub(crate) fn retire(&mut self) {
        // SAFETY: the range is the mapping `map` made.
        unsafe { libc::mmap(self.base as *mut c_void, self.len, libc::PROT_NONE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED | libc::MAP_NORESERVE, -1, 0) };
    }
}

/// The image's thread-locals in the static arena, when it has a place there.
pub(crate) struct Place(tls::arena::Place);

impl Place {
    pub(crate) fn enter(&self) {
        self.0.enter();
    }

    /// The template is in the arena already: nothing to do.
    pub(crate) fn publish(&mut self, _space: &Space, _plan: &Plan) {}

    /// Never give the place back: a thread may still run a destructor that uses it.
    pub(crate) fn keep(&mut self) {
        self.0.keep();
    }
}

/// Relocate `plan` into `space` against `rt` (and `libs`, the grant's libraries).
pub(crate) fn link(plan: &Plan, space: &mut Space, rt: &Runtime, libs: Option<&crate::Libraries>) -> Result<(Linked, Option<Place>), String> {
    // SAFETY: the mapping is `len` fresh, zeroed, writable bytes that only the load knows.
    let bytes = unsafe { std::slice::from_raw_parts_mut(space.base as *mut u8, space.len) };
    let mut live = Live(rt, None, libs);
    let linked = plan.write(space.base as u64, (space.base + plan.text) as u64, bytes, &mut live)?;
    Ok((linked, live.1.map(Place)))
}

/// The registered unwind tables of one image.
#[derive(Default)]
pub(crate) struct Unwind {
    eh_frames: Vec<usize>,
}

impl Unwind {
    pub(crate) fn register(space: &Space, tables: Tables) -> Result<Unwind, String> {
        let mut unwind = Unwind::default();
        for (at, _) in &tables.eh_frames {
            // SAFETY: a relocated `.eh_frame` with a zero terminator after it, alive until `remove`.
            unsafe { __register_frame((space.base + at) as *const u8) };
            unwind.eh_frames.push(space.base + at);
        }
        Ok(unwind)
    }

    pub(crate) fn remove(&mut self) {
        for frame in self.eh_frames.drain(..) {
            // SAFETY: the frames were registered by `register`.
            unsafe { __deregister_frame(frame as *const u8) };
        }
    }

    /// The tables of a pinned image stay registered for the life of the process.
    pub(crate) fn leak(&mut self) {}

    pub(crate) fn eh_targets(&self) -> (usize, Option<u32>) {
        (0, None)
    }

    pub(crate) fn eh_addresses(&self) -> &[u64] {
        &[]
    }
}
