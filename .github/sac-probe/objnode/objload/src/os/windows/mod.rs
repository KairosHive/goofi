//! Windows: COFF objects, `VirtualAlloc` in a hole near the runtime library, the function
//! table of `RtlAddFunctionTable`, a place in the runtime library's thread-local arena. See
//! `crate::os` for what each item is.

use crate::image::{Linked, Tables};
use crate::link::Block;
use crate::plan::Plan;
use crate::{up, PAGE};
use std::ffi::{c_void, CString};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::null_mut;

mod bounded;
#[path = "../tally.rs"]
mod tally;
mod libraries;
mod tls;
pub use libraries::Libraries;
pub(crate) use bounded::checked;
pub(crate) use tally::refusals;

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
    fn GetFileInformationByHandleEx(file: *mut c_void, class: u32, info: *mut c_void, size: u32) -> i32;
    fn GetFileInformationByHandle(file: *mut c_void, info: *mut ByHandle) -> i32;
    fn DeviceIoControl(device: *mut c_void, code: u32, input: *mut c_void, in_len: u32, output: *mut c_void, out_len: u32, returned: *mut u32, overlapped: *mut c_void) -> i32;
}

/// FILE_BASIC_INFO: the four times of a file, in 100 ns since 1601.
#[repr(C)]
#[derive(Default)]
struct BasicInfo {
    creation: i64,
    access: i64,
    write: i64,
    change: i64,
    attributes: u32,
}

/// BY_HANDLE_FILE_INFORMATION.
#[repr(C)]
#[derive(Default)]
struct ByHandle {
    attributes: u32,
    creation: [u32; 2],
    access: [u32; 2],
    write: [u32; 2],
    volume: u32,
    size_high: u32,
    size_low: u32,
    links: u32,
    index_high: u32,
    index_low: u32,
}

/// What the key of the memo holds of `path`: its size, write time and change time, its volume
/// and file number, and the update sequence number of its last change. A program of the user
/// can set every time of a file (`SetFileInformationByHandle`); none can set the sequence
/// number, which the file system takes from the volume's change journal at the first change a
/// handle makes of each kind and at the handle's close. A volume without a journal (FAT, exFAT,
/// a journal that was deleted) has no such stamp: the inner `Err` says so, and the load is not kept.
///
/// What the stamp does not see: a second write through a handle that wrote before the loader
/// read the file, until that handle closes. A load in that time gives the image linked from
/// the bytes read before, which the gate judged; a load after the close is a miss.
pub(crate) fn identity(path: &std::path::Path) -> Result<Result<crate::cache::Identity, String>, String> {
    use std::os::windows::io::AsRawHandle;
    const FILE_BASIC_INFO: u32 = 0;
    const FSCTL_READ_FILE_USN_DATA: u32 = 0x0009_00eb;
    /// 100 ns from 1601 to 1970.
    const EPOCH: i64 = 116_444_736_000_000_000;
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let handle = file.as_raw_handle();
    let (mut basic, mut by_handle) = (BasicInfo::default(), ByHandle::default());
    // A USN record: its length, its version, the file numbers, then the sequence number.
    let mut record = [0u64; 128];
    let mut returned = 0u32;
    // SAFETY: `handle` is an open file; each call fills a buffer of the size it is given.
    let usn = unsafe {
        if GetFileInformationByHandleEx(handle, FILE_BASIC_INFO, &mut basic as *mut BasicInfo as *mut c_void, std::mem::size_of::<BasicInfo>() as u32) == 0 || GetFileInformationByHandle(handle, &mut by_handle) == 0 {
            return Err(format!("{}: os error {}", path.display(), GetLastError()));
        }
        if DeviceIoControl(handle, FSCTL_READ_FILE_USN_DATA, null_mut(), 0, record.as_mut_ptr() as *mut c_void, std::mem::size_of_val(&record) as u32, &mut returned, null_mut()) == 0 {
            return Ok(Err(format!("the volume answers no update sequence number (os error {})", GetLastError())));
        }
        let major = (record[0] >> 32) as u16;
        match major {
            2 if returned >= 32 => record[3] as i64,
            3 if returned >= 48 => record[5] as i64,
            _ => return Ok(Err(format!("a record of version {major} and {returned} bytes"))),
        }
    };
    if usn == 0 {
        return Ok(Err("the update sequence number is 0: the volume keeps no change journal".to_string()));
    }
    let size = (by_handle.size_high as u64) << 32 | by_handle.size_low as u64;
    let index = (by_handle.index_high as u64) << 32 | by_handle.index_low as u64;
    let at = |t: i64| std::time::UNIX_EPOCH + std::time::Duration::from_nanos((t - EPOCH).max(0) as u64 * 100);
    Ok(Ok(crate::cache::Identity {
        line: format!("{size}\twrite {}\tvolume {:08x} file {index:x} change {} usn {usn}", basic.write, by_handle.volume, basic.change),
        newest: at(basic.write).max(at(basic.change)),
    }))
}

pub const HERE: crate::System = crate::System::Windows;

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
    /// `vcruntime140.dll`, when the memory functions come from it (`open_memory`).
    memory: usize,
    hooks: crate::holds::Hooks,
}

/// The names `open_memory` takes from the C runtime library of Visual C++.
const MEMORY: [&str; 4] = ["memcpy", "memmove", "memset", "memcmp"];

impl Runtime {
    pub fn open<P: AsRef<Path>>(paths: &[P]) -> Result<Runtime, String> {
        // r7/H: bcryptprimitives.dll holds `ProcessPrng`, a base-list name (`getrandom`, and
        // std's own random keys); std's runtime library has it loaded already.
        let system = ["ucrtbase.dll", "kernel32.dll", "kernelbase.dll", "ws2_32.dll", "bcryptprimitives.dll"].iter().map(|name| {
            let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
            // SAFETY: a NUL-terminated name, searched in System32 alone.
            unsafe { LoadLibraryExW(wide.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) as usize }
        });
        let mut rt = Runtime { modules: Vec::new(), lookup: None, system: system.filter(|m| *m != 0).collect(), arena: None, memory: 0, hooks: Default::default() };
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
        rt.hooks = crate::holds::Hooks::of(&|name| rt.symbol(name));
        Ok(rt)
    }

    /// The runtime library's functions of the holds.
    pub(crate) fn hooks(&self) -> &crate::holds::Hooks {
        &self.hooks
    }

    /// `open`, with the memory functions (`memcpy`, `memmove`, `memset`, `memcmp`) taken from
    /// `vcruntime140.dll` of System32 and not from the copies the runtime library lends. A
    /// node built as a DLL with the dynamic C runtime calls these; run 24 shows that the
    /// copies of the static C runtime are slower on a copy of 16 KiB.
    pub fn open_memory<P: AsRef<Path>>(paths: &[P]) -> Result<Runtime, String> {
        let mut rt = Runtime::open(paths)?;
        let wide: Vec<u16> = "vcruntime140.dll".encode_utf16().chain(Some(0)).collect();
        // SAFETY: a NUL-terminated name, searched in System32 alone.
        rt.memory = unsafe { LoadLibraryExW(wide.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) as usize };
        match rt.memory {
            0 => Err(format!("vcruntime140.dll of System32: os error {}", unsafe { GetLastError() })),
            _ => Ok(rt),
        }
    }

    /// An export of the runtime libraries, by its exact name.
    pub fn symbol(&self, name: &str) -> Option<*const u8> {
        let c = CString::new(name).ok()?;
        // SAFETY: each base is a loaded module and `c` is NUL-terminated.
        self.modules.iter().map(|(base, _)| unsafe { GetProcAddress(*base as *mut c_void, c.as_ptr().cast()) }).find(|a| !a.is_null()).map(|a| a as *const u8)
    }

    /// r8/J: the address a C name of the loader's list binds to without the system grant:
    /// the runtime library's export, the C symbol it lends, or an export of the DLLs of
    /// Windows the runtime opened (ucrtbase, kernel32, ...). What `objhost names` checks.
    pub fn c_address(&self, name: &str) -> Option<usize> {
        self.find(name).map(|f| f.0 as usize)
    }

    pub(crate) fn find(&self, name: &str) -> Option<(u64, bool)> {
        // r8/K: a bounded name binds goofi's checked version, never the system's own.
        if let Some(addr) = crate::bounded::address(name) {
            return Some((addr, false));
        }
        if let Some(addr) = self.symbol(name) {
            return Some((addr as u64, true));
        }
        if !crate::system_symbol(name, crate::System::Windows) {
            return None;
        }
        let c = CString::new(name).ok()?;
        // SAFETY: the runtime library's lookup and GetProcAddress take a NUL-terminated name.
        unsafe {
            let mut addr = match self.memory != 0 && MEMORY.contains(&name) {
                true => GetProcAddress(self.memory as *mut c_void, c.as_ptr().cast()).cast_const(),
                false => std::ptr::null(),
            };
            if addr.is_null() {
                addr = self.lookup.map_or(std::ptr::null(), |f| f(c.as_ptr().cast()));
            }
            for module in &self.system {
                if addr.is_null() {
                    addr = GetProcAddress(*module as *mut c_void, c.as_ptr().cast());
                }
            }
            (!addr.is_null()).then_some((addr as u64, false))
        }
    }
}

/// Committed, zeroed, writable memory as near the runtime libraries as `image::windows`
/// allows, nearest window first, so that code calls the runtime directly and names its data
/// by a relative address. No window has a hole: the refusal of `image::no_room` (code of the
/// image names the runtime's data by a 32-bit relative address, which no other place reaches).
fn reserve(rt: &Runtime, len: usize, far: bool) -> Result<usize, String> {
    let arch = crate::image::here();
    let windows = crate::image::windows(arch, far);
    // SAFETY: VirtualQuery fills `region`; VirtualAlloc at a free address harms nothing.
    let mut region = |at: usize| unsafe {
        let mut region: Region = std::mem::zeroed();
        (VirtualQuery(at as *const c_void, &mut region, std::mem::size_of::<Region>()) != 0).then_some((region.base, region.size, region.state == MEM_FREE))
    };
    // SAFETY: as above.
    let mut take = |at: usize| unsafe { Some(VirtualAlloc(at as *mut c_void, len, MEM_COMMIT_RESERVE, PAGE_READWRITE) as usize).filter(|p| *p != 0) };
    for reach in windows {
        if let Some(p) = crate::image::reserve_within(&rt.modules, len, *reach, &mut region, &mut take) {
            return Ok(p);
        }
    }
    Err(crate::image::no_room(len))
}

/// PROCESS_DYNAMIC_EH_CONTINUATION_TARGET: flag 1 adds the address, flag 0 removes it.
#[repr(C)]
struct EhTarget {
    address: usize,
    flags: usize,
}

type SetEhTargets = unsafe extern "system" fn(process: *mut c_void, count: u16, targets: *mut EhTarget) -> i32;

/// Tell Windows the addresses where a `catch` in the image continues (`add`), or take them
/// back. With shadow stacks on, Windows ends a process that continues at an address in memory
/// no image owns unless the address is registered. The function is absent before Windows 10
/// 2004, which has no shadow stacks: `Ok` then. `Err` is the error code of Windows.
fn eh_targets(addresses: &[u64], add: bool) -> Result<(), u32> {
    if addresses.is_empty() {
        return Ok(());
    }
    // SAFETY: kernel32 is loaded in every process; the name is NUL-terminated; the function,
    // when present, has this signature and reads `count` records.
    unsafe {
        let name: Vec<u16> = "kernel32.dll".encode_utf16().chain(Some(0)).collect();
        let kernel32 = LoadLibraryExW(name.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        let set = GetProcAddress(kernel32, c"SetProcessDynamicEHContinuationTargets".as_ptr().cast());
        if set.is_null() {
            return Ok(());
        }
        let set = std::mem::transmute::<*mut c_void, SetEhTargets>(set);
        for chunk in addresses.chunks(u16::MAX as usize) {
            let mut targets: Vec<EhTarget> = chunk.iter().map(|a| EhTarget { address: *a as usize, flags: add as usize }).collect();
            if set(GetCurrentProcess(), targets.len() as u16, targets.as_mut_ptr()) == 0 {
                return Err(GetLastError());
            }
        }
    }
    Ok(())
}


/// The image's memory: one reservation, the text first.
pub(crate) struct Space {
    base: usize,
    len: usize,
}

impl Space {
    pub(crate) fn map(rt: &Runtime, _text: usize, size: usize, far: bool) -> Result<Space, String> {
        let len = up(size.max(PAGE), PAGE);
        if len != size {
            return Err("the objects hold no code or data".into());
        }
        Ok(Space { base: reserve(rt, len, far)?, len })
    }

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
        if memfd {
            return Err("a memfd behind the text is a form of Linux".into());
        }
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
    pub(crate) fn publish(&mut self, space: &Space, plan: &Plan) {
        self.0.publish(space.base + plan.tls().at);
    }

    pub(crate) fn keep(&mut self) {
        self.0.keep();
    }
}

/// The most alignment a node's thread-local data may ask for: what Windows gives a module's
/// per-thread block (a heap block), and so the runtime's arena.
const TLS_ALIGN: usize = 16;

/// The runtime, the grant's libraries, and the image's place in the arena once the link has
/// asked for one.
struct Live<'a>(&'a Runtime, Option<&'a crate::Libraries>, Option<Place>);

impl crate::link::Host for Live<'_> {
    fn granted(&mut self, name: &str) -> Option<Result<u64, String>> {
        let libs = self.1?;
        let system = crate::System::Windows;
        // A system name of a granted image comes from the grant's DLLs and nowhere else.
        if crate::caps::system_import(name, system) {
            return Some(libs.find(name).ok_or_else(|| libs.refusal(name)));
        }
        // r8/K: under the system grant a bounded name binds the system's own function from the
        // grant's DLLs, as before; with none of them it keeps the checked version.
        if crate::bounded::is_bounded(name, system) {
            return libs.find(name).map(Ok);
        }
        None
    }
    fn find(&mut self, name: &str) -> Option<(u64, bool)> {
        self.0.find(name)
    }
    fn forward(&mut self, which: usize, real: u64, _ours: u64) -> Option<u64> {
        crate::holds::forward(self.0, which, real)
    }
    /// The node's own thread-locals: a place in the runtime's arena.
    fn tls_block(&mut self, template: &[u8], _at: u64, align: usize) -> Result<Block, String> {
        if align > TLS_ALIGN {
            return Err(format!("the node's thread-local data asks for alignment {align}; Windows gives {TLS_ALIGN}"));
        }
        let arena = self.0.arena.as_ref().ok_or("the node declares thread-local data of its own and the runtime library has no thread-local arena (`goofi_rt_tls_arena`)")?;
        let place = arena.reserve(template.len(), align)?;
        let block = Block::Index(arena.index, place.block_offset());
        self.2 = Some(Place(place));
        Ok(block)
    }
}

/// Relocate `plan` into `space` against `rt` (and `libs`, the grant's libraries).
pub(crate) fn link(plan: &Plan, space: &mut Space, rt: &Runtime, libs: Option<&crate::Libraries>) -> Result<(Linked, Option<Place>), String> {
    // SAFETY: the reservation is `len` fresh bytes, committed, zeroed and writable, that only
    // the load knows.
    let image = unsafe { std::slice::from_raw_parts_mut(space.base as *mut u8, space.len) };
    let mut live = Live(rt, libs, None);
    let linked = plan.write(space.base as u64, (space.base + plan.text) as u64, image, &mut live)?;
    Ok((linked, live.2))
}

/// The registered unwind table of one image and its `catch` continuation addresses.
#[derive(Default)]
pub(crate) struct Unwind {
    /// Address of the registered function table, or 0.
    table: usize,
    /// The registered `catch` continuation addresses, and the error of Windows if it refused.
    ehcont: (Vec<u64>, Option<u32>),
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
        // A refusal is kept, not returned: a process without shadow stacks needs none of it.
        let refused = eh_targets(&tables.ehcont, true).err();
        unwind.ehcont = (tables.ehcont, refused);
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
        if self.ehcont.1.is_none() {
            let _ = eh_targets(&self.ehcont.0, false);
        }
    }

    /// The table of a pinned image stays registered for the life of the process.
    pub(crate) fn leak(&mut self) {}

    pub(crate) fn eh_targets(&self) -> (usize, Option<u32>) {
        (self.ehcont.0.len(), self.ehcont.1)
    }

    pub(crate) fn eh_addresses(&self) -> &[u64] {
        &self.ehcont.0
    }
}
