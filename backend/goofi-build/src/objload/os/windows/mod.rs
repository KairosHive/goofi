//! Windows: COFF objects, `VirtualAlloc` in a hole near the runtime library, the function
//! table of `RtlAddFunctionTable`, a place in the runtime library's thread-local arena. See
//! `os` for what each item is.

use crate::objload::image::{Linked, Tables};
use crate::objload::link::Block;
use crate::objload::plan::Plan;
use crate::objload::{up, Arch, PAGE};
use std::ffi::{c_void, CString};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::null_mut;

mod bounded;
#[path = "../tally.rs"]
mod tally;
mod tls;

const MEM_COMMIT_RESERVE: u32 = 0x3000;
const MEM_DECOMMIT: u32 = 0x4000;
const MEM_RELEASE: u32 = 0x8000;
const MEM_FREE: u32 = 0x1_0000;
const PAGE_READONLY: u32 = 0x02;
const PAGE_READWRITE: u32 = 0x04;
const PAGE_EXECUTE_READ: u32 = 0x20;
const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 0x8;
const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x800;

/// MEMORY_BASIC_INFORMATION for a 64-bit process.
#[repr(C)]
struct Region {
    base: usize,
    allocation_base: usize,
    allocation_protect: u32,
    partition: u16,
    size: usize,
    state: u32,
    protect: u32,
    kind: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    fn GetLastError() -> u32;
    fn VirtualAlloc(addr: *mut c_void, len: usize, kind: u32, protect: u32) -> *mut c_void;
    fn VirtualProtect(addr: *mut c_void, len: usize, protect: u32, old: *mut u32) -> i32;
    fn VirtualFree(addr: *mut c_void, len: usize, kind: u32) -> i32;
    fn VirtualQuery(addr: *const c_void, info: *mut Region, len: usize) -> usize;
    fn FlushInstructionCache(process: *mut c_void, addr: *const c_void, len: usize) -> i32;
    fn GetCurrentProcess() -> *mut c_void;
    fn RtlAddFunctionTable(table: *const c_void, count: u32, base: u64) -> u8;
    fn RtlDeleteFunctionTable(table: *const c_void) -> u8;
}

/// The system this build of the loader runs on.
pub const HERE: crate::objload::System = crate::objload::System::Windows;

/// The signed libraries a node object may take symbols from. They stay loaded.
pub struct Runtime {
    /// Base and size of each library.
    modules: Vec<(usize, usize)>,
    /// `goofi_rt_c_symbol`: the runtime library's own table of the C symbols it lends.
    lookup: Option<unsafe extern "C" fn(*const u8) -> *const c_void>,
    /// Libraries of Windows itself, loaded from System32 alone: the C runtime for the math
    /// functions, and those that hold the system functions std's inline code calls (Winsock
    /// for `closesocket`).
    system: Vec<usize>,
    /// The runtime library's thread-local arena, when it has one.
    arena: Option<tls::Arena>,
    hooks: crate::objload::holds::Hooks,
}

impl Runtime {
    pub fn open<P: AsRef<Path>>(paths: &[P]) -> Result<Runtime, String> {
        // bcryptprimitives.dll holds `ProcessPrng`, a base-list name (`getrandom`, and
        // std's own random keys); std's runtime library has it loaded already.
        let system = ["ucrtbase.dll", "kernel32.dll", "kernelbase.dll", "ws2_32.dll", "bcryptprimitives.dll"].iter().map(|name| {
            let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
            // SAFETY: a NUL-terminated name, searched in System32 alone.
            unsafe { LoadLibraryExW(wide.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) as usize }
        });
        let mut rt = Runtime { modules: Vec::new(), lookup: None, system: system.filter(|m| *m != 0).collect(), arena: None, hooks: Default::default() };
        for path in paths {
            let full = std::path::absolute(path.as_ref()).map_err(|e| e.to_string())?;
            let wide: Vec<u16> = full.as_os_str().encode_wide().chain(Some(0)).collect();
            // SAFETY: `wide` is a NUL-terminated path. The module handle of a library loaded
            // as code is its base address, and the PE header at the base gives its size.
            unsafe {
                let module = LoadLibraryExW(wide.as_ptr(), null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH);
                if module.is_null() {
                    return Err(format!("LoadLibraryExW({}): os error {}", full.display(), GetLastError()));
                }
                let base = module as usize;
                let header = base + ((base + 0x3c) as *const u32).read_unaligned() as usize;
                let size = ((header + 0x50) as *const u32).read_unaligned() as usize;
                rt.modules.push((base, size));
                let lookup = GetProcAddress(module, c"goofi_rt_c_symbol".as_ptr().cast());
                if !lookup.is_null() {
                    rt.lookup = Some(std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*const u8) -> *const c_void>(lookup));
                }
                if rt.arena.is_none() {
                    rt.arena = tls::Arena::open(base, &|name| GetProcAddress(module, name.as_ptr().cast()) as usize)?;
                }
            }
        }
        rt.hooks = crate::objload::holds::Hooks::of(&|name| rt.symbol(name));
        Ok(rt)
    }

    /// The runtime library's functions of the holds.
    pub(crate) fn hooks(&self) -> &crate::objload::holds::Hooks {
        &self.hooks
    }

    /// An export of the runtime libraries, by its exact name.
    pub fn symbol(&self, name: &str) -> Option<*const u8> {
        let c = CString::new(name).ok()?;
        // SAFETY: each base is a loaded module and `c` is NUL-terminated.
        self.modules.iter().map(|(base, _)| unsafe { GetProcAddress(*base as *mut c_void, c.as_ptr().cast()) }).find(|a| !a.is_null()).map(|a| a as *const u8)
    }

    /// The address of `name`, and whether a runtime library defines it: goofi's checked version
    /// of a bounded name, an export of a runtime library, or a C name of the loader's list from
    /// the table the runtime library lends, then from the libraries of Windows.
    pub(crate) fn find(&self, name: &str) -> Option<(u64, bool)> {
        // A bounded name binds goofi's checked version, never the system's own.
        if let Some(addr) = bounded::checked(name) {
            return Some((addr, false));
        }
        if let Some(addr) = self.symbol(name) {
            return Some((addr as u64, true));
        }
        if !crate::objload::system_symbol(name, crate::objload::System::Windows) {
            return None;
        }
        let c = CString::new(name).ok()?;
        // SAFETY: the runtime library's lookup and GetProcAddress take a NUL-terminated name.
        unsafe {
            let mut addr = self.lookup.map_or(std::ptr::null(), |f| f(c.as_ptr().cast()));
            for module in &self.system {
                if addr.is_null() {
                    addr = GetProcAddress(*module as *mut c_void, c.as_ptr().cast());
                }
            }
            (!addr.is_null()).then_some((addr as u64, false))
        }
    }
}

/// The distances from the runtime libraries at which an image is placed, nearest first: the
/// reach of a call, so that every call into the runtime is direct, then the reach of a 32-bit
/// relative data address (`rel32` on x86-64; on ARM64 `ADRP` reaches 4 GiB and the loader keeps
/// the same bound). On ARM64 the first is 128 MiB: an image placed only within the second calls
/// every runtime function through a veneer.
fn windows(arch: Arch) -> &'static [usize] {
    match arch {
        Arch::X86_64 => &[0x7000_0000],
        Arch::Aarch64 => &[0x0780_0000, 0x7000_0000],
    }
}

/// The first address, in steps of the allocation grain from the low end, at which `len` bytes
/// are free and lie within `reach` of every byte of every module (`(base, size)`). `region`
/// answers the region that holds an address: its base, its size and whether it is free; `take`
/// claims `len` bytes at an address and answers where it got them.
fn reserve_within(modules: &[(usize, usize)], len: usize, reach: usize, region: &mut dyn FnMut(usize) -> Option<(usize, usize, bool)>, take: &mut dyn FnMut(usize) -> Option<usize>) -> Option<usize> {
    const GRAIN: usize = 0x1_0000;
    let low = modules.iter().map(|m| m.0).min()?;
    let high = modules.iter().map(|m| m.0 + m.1).max()?;
    let last = (low + reach).saturating_sub(len);
    let mut at = up(high.saturating_sub(reach).max(GRAIN), GRAIN);
    while at < last {
        let (base, size, free) = region(at)?;
        let end = base + size;
        if free && at + len <= end {
            if let Some(p) = take(at) {
                return Some(p);
            }
        }
        at = up(end.max(at + GRAIN), GRAIN);
    }
    None
}

/// Committed, zeroed, writable memory as near the runtime libraries as [`windows`] allows,
/// nearest window first, so that code calls the runtime directly and names its data by a
/// relative address. No window has a hole: the refusal of `image::no_room` (code of the image
/// names the runtime's data by a 32-bit relative address, which no other place reaches).
fn reserve(rt: &Runtime, len: usize) -> Result<usize, String> {
    // SAFETY: VirtualQuery fills `region`; VirtualAlloc at a free address harms nothing.
    let mut region = |at: usize| unsafe {
        let mut region: Region = std::mem::zeroed();
        (VirtualQuery(at as *const c_void, &mut region, std::mem::size_of::<Region>()) != 0).then_some((region.base, region.size, region.state == MEM_FREE))
    };
    // SAFETY: as above.
    let mut take = |at: usize| unsafe { Some(VirtualAlloc(at as *mut c_void, len, MEM_COMMIT_RESERVE, PAGE_READWRITE) as usize).filter(|p| *p != 0) };
    for reach in windows(crate::objload::image::here()) {
        if let Some(p) = reserve_within(&rt.modules, len, *reach, &mut region, &mut take) {
            return Ok(p);
        }
    }
    Err(crate::objload::image::no_room(len))
}

/// The image's memory: one reservation, the text first.
pub(crate) struct Space {
    base: usize,
    len: usize,
}

impl Space {
    pub(crate) fn map(rt: &Runtime, _text: usize, size: usize) -> Result<Space, String> {
        let len = up(size.max(PAGE), PAGE);
        if len != size {
            return Err("the objects hold no code or data".into());
        }
        Ok(Space { base: reserve(rt, len)?, len })
    }

    pub(crate) fn range(&self) -> (usize, usize) {
        (self.base, self.len)
    }

    /// The bytes of address space the image takes.
    pub(crate) fn bytes(&self) -> usize {
        self.len
    }

    /// Seal: code is never writable and executable at once.
    pub(crate) fn seal(&mut self, text: usize, ro: usize) -> Result<(), String> {
        let base = self.base;
        // SAFETY: the two ranges are whole pages of the reservation.
        unsafe {
            let mut old = 0u32;
            let mut protect = |at: usize, size: usize, how: u32| size == 0 || VirtualProtect((base + at) as *mut c_void, size, how, &mut old) != 0;
            if !protect(0, text, PAGE_EXECUTE_READ) || !protect(text, ro, PAGE_READONLY) {
                return Err(format!("VirtualProtect: os error {}", GetLastError()));
            }
            FlushInstructionCache(GetCurrentProcess(), base as *const c_void, text);
        }
        Ok(())
    }

    /// The memory goes back: a load that failed, or a retired range.
    pub(crate) fn release(&mut self) {
        // SAFETY: the reservation `map` made, and no pointer into it has left the load or is used.
        unsafe { VirtualFree(self.base as *mut c_void, 0, MEM_RELEASE) };
    }

    /// The pages go away and the address range stays reserved: a stale pointer faults and
    /// nothing lands there.
    pub(crate) fn retire(&mut self) {
        // SAFETY: the range is the reservation `map` made.
        unsafe { VirtualFree(self.base as *mut c_void, self.len, MEM_DECOMMIT) };
    }
}

/// The image's place in the runtime library's thread-local arena. It goes back when the image
/// is dropped, unless it is kept.
pub(crate) struct Place(tls::Place);

impl Place {
    pub(crate) fn enter(&self) {
        self.0.enter();
    }

    /// Every thread made from now on starts with the template; this one gets it now.
    pub(crate) fn publish(&mut self) {
        self.0.publish();
    }

    pub(crate) fn keep(&mut self) {
        self.0.keep();
    }
}

/// The most alignment a node's thread-local data may ask for: what Windows gives a module's
/// per-thread block (a heap block), and so the runtime's arena.
const TLS_ALIGN: usize = 16;

/// The runtime, and the image's place in the arena once the link has asked for one.
struct Live<'a>(&'a Runtime, Option<Place>);

impl crate::objload::link::Host for Live<'_> {
    fn find(&mut self, name: &str) -> Option<(u64, bool)> {
        self.0.find(name)
    }
    fn forward(&mut self, which: usize, real: u64) -> Option<u64> {
        crate::objload::holds::forward(self.0, which, real)
    }
    /// The node's own thread-locals: a place in the runtime's arena.
    fn tls_block(&mut self, template: &[u8], at: u64, align: usize) -> Result<Block, String> {
        if align > TLS_ALIGN {
            return Err(format!("the node's thread-local data asks for alignment {align}; Windows gives {TLS_ALIGN}"));
        }
        let arena = self.0.arena.as_ref().ok_or("the node declares thread-local data of its own and the runtime library has no thread-local arena (`goofi_rt_tls_arena`)")?;
        let place = arena.reserve(at as usize, template.len(), align)?;
        let block = Block::Index(arena.index, place.block_offset());
        self.1 = Some(Place(place));
        Ok(block)
    }
}

/// Relocate `plan` into `space` against `rt`.
pub(crate) fn link(plan: &Plan, space: &mut Space, rt: &Runtime) -> Result<(Linked, Option<Place>), String> {
    // SAFETY: the reservation is `len` fresh bytes, committed, zeroed and writable, that only
    // the load knows.
    let image = unsafe { std::slice::from_raw_parts_mut(space.base as *mut u8, space.len) };
    let mut live = Live(rt, None);
    let linked = plan.write(space.base as u64, (space.base + plan.text) as u64, image, &mut live)?;
    Ok((linked, live.1))
}

/// The registered unwind table of one image.
#[derive(Default)]
pub(crate) struct Unwind {
    /// Address of the registered function table, or 0.
    table: usize,
}

impl Unwind {
    pub(crate) fn register(space: &Space, tables: Tables) -> Result<Unwind, String> {
        let mut unwind = Unwind::default();
        if tables.pdata.1 > 0 {
            let table = space.base + tables.pdata.0;
            // SAFETY: the sorted function table of the image, alive until `remove`.
            if unsafe { RtlAddFunctionTable(table as *const c_void, tables.pdata.1 as u32, space.base as u64) } == 0 {
                return Err("RtlAddFunctionTable refused the unwind table".into());
            }
            unwind.table = table;
        }
        Ok(unwind)
    }

    pub(crate) fn remove(&mut self) {
        // SAFETY: the table is what `register` gave Windows.
        unsafe {
            if self.table != 0 {
                RtlDeleteFunctionTable(self.table as *const c_void);
                self.table = 0;
            }
        }
    }

    /// The table of a pinned image stays registered for the life of the process.
    pub(crate) fn leak(&mut self) {}
}
