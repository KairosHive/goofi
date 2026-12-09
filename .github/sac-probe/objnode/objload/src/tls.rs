//! Thread-local storage for an object that declares its own. The operating system gives a
//! thread-local block only to a library its loader mapped, so each system's form is kept here,
//! at the instruction cost of a library's thread-local:
//! - Linux (`.tdata`, `.tbss`): [`arena`], a place at a fixed offset from the thread pointer,
//!   reached by the local-exec sequence the linker writes in place of the call. Where no place
//!   is free: one allocation for each (thread, object), made at the first access and filled
//!   from the object's template, reached through the call the object makes for any
//!   thread-local: on x86-64 `__tls_get_addr`, which the linker points at [`get_addr`]; on
//!   AArch64 a TLS descriptor, whose resolver is [`entry`].
//! - Windows (`.tls$`): [`win`], a place in the runtime library's own block.
//! - macOS (`__thread_vars`): [`mac`], descriptors whose thunk is the loader's.

#[cfg(target_os = "linux")]
use std::alloc::Layout;
#[cfg(target_os = "linux")]
use std::cell::Cell;
#[cfg(target_os = "linux")]
use std::ffi::c_void;
#[cfg(target_os = "linux")]
use std::sync::{Arc, Mutex, OnceLock};

#[cfg(target_os = "linux")]
/// The initial image of one object's thread-local block.
pub(crate) struct Template {
    pub bytes: Vec<u8>,
    pub align: usize,
}

#[cfg(target_os = "linux")]
/// Marks a `module` word as one of ours; glibc's own module ids are small counts.
pub(crate) const EMULATED: usize = 1 << 63;
#[cfg(target_os = "linux")]
/// Marks a `module` word whose offset is from the thread pointer: a place of [`arena`].
pub(crate) const STATIC: usize = 1 << 62;

#[cfg(target_os = "linux")]
/// The argument of `__tls_get_addr`: glibc's `tls_index`.
#[repr(C)]
pub(crate) struct Index {
    pub module: usize,
    pub offset: usize,
}

#[cfg(target_os = "linux")]
/// Every template ever registered, by key. A key is never reused: a thread that still holds a
/// block of an unloaded object holds it under a key no new object gets.
static TEMPLATES: Mutex<Vec<Arc<Template>>> = Mutex::new(Vec::new());

#[cfg(target_os = "linux")]
pub(crate) fn register(template: Template) -> usize {
    let mut all = TEMPLATES.lock().unwrap_or_else(|e| e.into_inner());
    all.push(Arc::new(template));
    all.len() - 1
}

#[cfg(target_os = "linux")]
struct Blocks(Vec<(*mut u8, Layout)>);

#[cfg(target_os = "linux")]
thread_local! {
    /// This thread's blocks. A plain pointer with no destructor: the blocks are freed by the
    /// pthread key below, which glibc runs AFTER every Rust thread-local destructor, so a node's
    /// destructor still finds its value.
    static BLOCKS: Cell<*mut Blocks> = const { Cell::new(std::ptr::null_mut()) };
}

#[cfg(target_os = "linux")]
unsafe extern "C" fn free_blocks(p: *mut c_void) {
    let blocks = Box::from_raw(p as *mut Blocks);
    for (ptr, layout) in &blocks.0 {
        if !ptr.is_null() {
            std::alloc::dealloc(*ptr, *layout);
        }
    }
}

#[cfg(target_os = "linux")]
fn cleanup_key() -> libc::pthread_key_t {
    static KEY: OnceLock<libc::pthread_key_t> = OnceLock::new();
    *KEY.get_or_init(|| {
        let mut key = 0;
        // SAFETY: a plain key with a destructor that takes back the box `block` stored.
        unsafe { libc::pthread_key_create(&mut key, Some(free_blocks)) };
        key
    })
}

#[cfg(target_os = "linux")]
#[cold]
unsafe fn make(blocks: &mut Blocks, key: usize) -> *mut u8 {
    let template = TEMPLATES.lock().unwrap_or_else(|e| e.into_inner())[key].clone();
    let layout = Layout::from_size_align(template.bytes.len().max(1), template.align.max(16)).expect("a thread-local layout");
    let ptr = std::alloc::alloc(layout);
    assert!(!ptr.is_null(), "out of memory for a node's thread-local block");
    std::ptr::copy_nonoverlapping(template.bytes.as_ptr(), ptr, template.bytes.len());
    if blocks.0.len() <= key {
        blocks.0.resize(key + 1, (std::ptr::null_mut(), layout));
    }
    blocks.0[key] = (ptr, layout);
    ptr
}

#[cfg(target_os = "linux")]
unsafe fn block(key: usize) -> *mut u8 {
    let mut blocks = BLOCKS.get();
    if blocks.is_null() {
        blocks = Box::into_raw(Box::new(Blocks(Vec::new())));
        BLOCKS.set(blocks);
        libc::pthread_setspecific(cleanup_key(), blocks as *const c_void);
    }
    let blocks = &mut *blocks;
    match blocks.0.get(key) {
        Some((ptr, _)) if !ptr.is_null() => *ptr,
        _ => make(blocks, key),
    }
}

#[cfg(target_os = "linux")]
type GetAddr = unsafe extern "C" fn(*const Index) -> *mut u8;

#[cfg(target_os = "linux")]
fn real() -> GetAddr {
    static REAL: OnceLock<usize> = OnceLock::new();
    let addr = *REAL.get_or_init(|| unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"__tls_get_addr".as_ptr()) as usize });
    assert!(addr != 0, "the C library exports no __tls_get_addr");
    // SAFETY: the address of glibc's `__tls_get_addr`, which has this signature.
    unsafe { std::mem::transmute::<usize, GetAddr>(addr) }
}

#[cfg(target_os = "linux")]
/// What a node object's `__tls_get_addr` resolves to: glibc's own for a thread-local of a real
/// library (the runtime's std), the emulated block for one the object declares.
///
/// # Safety
/// `ti` is a pair the linker wrote.
pub(crate) unsafe extern "C" fn get_addr(ti: *const Index) -> *mut u8 {
    let index = &*ti;
    if index.module & STATIC != 0 {
        return (arena::tp() as isize).wrapping_add(index.offset as isize) as *mut u8;
    }
    if index.module & EMULATED == 0 {
        return real()(ti);
    }
    block(index.module & !EMULATED).add(index.offset)
}

#[cfg(target_os = "linux")]
/// The function a thread-local access of a node object calls.
pub(crate) fn entry() -> usize {
    #[cfg(target_arch = "x86_64")]
    return get_addr as *const () as usize;
    #[cfg(target_arch = "aarch64")]
    {
        extern "C" {
            fn objload_tlsdesc();
        }
        objload_tlsdesc as *const () as usize
    }
}

/// The TLS descriptor's answer: the variable's offset from the thread pointer.
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
#[no_mangle]
unsafe extern "C" fn objload_tlsdesc_offset(ti: *const Index) -> isize {
    let tp: usize;
    std::arch::asm!("mrs {}, tpidr_el0", out(reg) tp, options(nomem, nostack, preserves_flags));
    (get_addr(ti) as usize).wrapping_sub(tp) as isize
}

// The resolver of a TLS descriptor (AArch64 ELF ABI): x0 holds the descriptor, whose second
// word is our pair; the answer is the offset from the thread pointer in x0. Every other register
// and the flags are preserved, as the caller assumes. The descriptor's Rust function may clobber
// the caller-saved registers and the high halves of v8 to v15, so all of them are saved here.
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
std::arch::global_asm!(
    ".globl objload_tlsdesc",
    ".p2align 2",
    "objload_tlsdesc:",
    "sub sp, sp, #688",
    "stp x1, x2, [sp, #0]",
    "stp x3, x4, [sp, #16]",
    "stp x5, x6, [sp, #32]",
    "stp x7, x8, [sp, #48]",
    "stp x9, x10, [sp, #64]",
    "stp x11, x12, [sp, #80]",
    "stp x13, x14, [sp, #96]",
    "stp x15, x16, [sp, #112]",
    "stp x17, x18, [sp, #128]",
    "stp x29, x30, [sp, #144]",
    "mrs x1, nzcv",
    "str x1, [sp, #160]",
    "stp q0, q1, [sp, #176]",
    "stp q2, q3, [sp, #208]",
    "stp q4, q5, [sp, #240]",
    "stp q6, q7, [sp, #272]",
    "stp q8, q9, [sp, #304]",
    "stp q10, q11, [sp, #336]",
    "stp q12, q13, [sp, #368]",
    "stp q14, q15, [sp, #400]",
    "stp q16, q17, [sp, #432]",
    "stp q18, q19, [sp, #464]",
    "stp q20, q21, [sp, #496]",
    "stp q22, q23, [sp, #528]",
    "stp q24, q25, [sp, #560]",
    "stp q26, q27, [sp, #592]",
    "stp q28, q29, [sp, #624]",
    "stp q30, q31, [sp, #656]",
    "add x29, sp, #144",
    "ldr x0, [x0, #8]",
    "bl objload_tlsdesc_offset",
    "ldp q30, q31, [sp, #656]",
    "ldp q28, q29, [sp, #624]",
    "ldp q26, q27, [sp, #592]",
    "ldp q24, q25, [sp, #560]",
    "ldp q22, q23, [sp, #528]",
    "ldp q20, q21, [sp, #496]",
    "ldp q18, q19, [sp, #464]",
    "ldp q16, q17, [sp, #432]",
    "ldp q14, q15, [sp, #400]",
    "ldp q12, q13, [sp, #368]",
    "ldp q10, q11, [sp, #336]",
    "ldp q8, q9, [sp, #304]",
    "ldp q6, q7, [sp, #272]",
    "ldp q4, q5, [sp, #240]",
    "ldp q2, q3, [sp, #208]",
    "ldp q0, q1, [sp, #176]",
    "ldr x1, [sp, #160]",
    "msr nzcv, x1",
    "ldp x29, x30, [sp, #144]",
    "ldp x17, x18, [sp, #128]",
    "ldp x15, x16, [sp, #112]",
    "ldp x13, x14, [sp, #96]",
    "ldp x11, x12, [sp, #80]",
    "ldp x9, x10, [sp, #64]",
    "ldp x7, x8, [sp, #48]",
    "ldp x5, x6, [sp, #32]",
    "ldp x3, x4, [sp, #16]",
    "ldp x1, x2, [sp, #0]",
    "add sp, sp, #688",
    "ret",
);

#[cfg(target_os = "linux")]
/// Where a thread-local of a real library lives, as glibc's pair: the module id and the offset
/// in that module's block. `addr` is the variable's address in the calling thread.
pub(crate) fn locate(addr: usize) -> Option<(usize, usize)> {
    struct Find {
        addr: usize,
        found: Option<(usize, usize)>,
    }
    unsafe extern "C" fn visit(info: *mut libc::dl_phdr_info, _size: usize, data: *mut c_void) -> i32 {
        let find = &mut *(data as *mut Find);
        let info = &*info;
        let block = info.dlpi_tls_data as usize;
        if block == 0 {
            return 0;
        }
        for i in 0..info.dlpi_phnum as usize {
            let ph = &*info.dlpi_phdr.add(i);
            if ph.p_type == libc::PT_TLS && find.addr >= block && find.addr < block + ph.p_memsz as usize {
                find.found = Some((info.dlpi_tls_modid, find.addr - block));
                return 1;
            }
        }
        0
    }
    let mut find = Find { addr, found: None };
    // SAFETY: `visit` reads what glibc hands it for the call.
    unsafe { libc::dl_iterate_phdr(Some(visit), &mut find as *mut Find as *mut c_void) };
    find.found
}

/// Linux, the static form: a place in an arena that is part of the host executable's own
/// thread-local block, so it lies at one fixed offset from the thread pointer in every thread.
/// The linker then rewrites the node's call sequence to the local-exec form, as `ld` does when
/// it links an executable: `mov %fs:0, %rax` on x86-64, `movz`/`movk x0` on AArch64, and the
/// variables' offsets become offsets from the thread pointer. No call is left.
///
/// The initial values reach every thread so:
/// - A thread made after the load: glibc copies the executable's TLS init image into each new
///   thread's block (`_dl_allocate_tls_init`), and the place's template is written INTO that
///   image. Nothing runs at thread start.
/// - The loading thread: filled at publish.
/// - A thread that existed before the load: [`Place::enter`], one comparison of the place's
///   generation word, before node code runs on it.
///
/// A place is never released: an ELF image with its own thread-locals stays mapped (a
/// destructor can run at any thread's exit). A template that does not fit, an alignment above
/// [`ALIGN`], or an executable whose arena is not where this module expects: no place, and the
/// image keeps the emulated blocks above.
#[cfg(target_os = "linux")]
pub(crate) mod arena {
    use std::cell::UnsafeCell;
    use std::ffi::c_void;
    use std::sync::{Mutex, OnceLock};

    /// Bytes of the arena in each thread.
    pub const SIZE: usize = 16 * 1024;
    /// The largest alignment a place gets.
    pub const ALIGN: usize = 64;
    /// The generation word before each place: the place's number with this mark. The arena's
    /// first image is `FILL` bytes, so a thread that never saw the place reads no generation.
    const MARK: u64 = 0x6f62_6a6c_0000_0000;
    const FILL: u8 = 0x5a;

    #[repr(C, align(64))]
    struct Block(UnsafeCell<[u8; SIZE]>);

    thread_local! {
        // Not zero, so that it is in `.tdata`: an init image glibc copies, which can be written.
        static ARENA: Block = const { Block(UnsafeCell::new([FILL; SIZE])) };
    }

    fn here() -> *mut u8 {
        ARENA.with(|b| b.0.get() as *mut u8)
    }

    pub(crate) fn tp() -> usize {
        let tp: usize;
        // SAFETY: reads the thread pointer register.
        #[cfg(target_arch = "x86_64")]
        unsafe {
            std::arch::asm!("mov {}, fs:0", out(reg) tp, options(nostack, readonly, preserves_flags))
        };
        #[cfg(target_arch = "aarch64")]
        unsafe {
            std::arch::asm!("mrs {}, tpidr_el0", out(reg) tp, options(nomem, nostack, preserves_flags))
        };
        tp
    }

    struct Arena {
        /// The arena's offset from the thread pointer, the same in every thread.
        offset: isize,
        /// The arena's bytes in the executable's TLS init image.
        image: usize,
        /// The first free byte.
        next: Mutex<(usize, u64)>,
    }

    fn arena() -> Option<&'static Arena> {
        static ARENA_INFO: OnceLock<Option<Arena>> = OnceLock::new();
        ARENA_INFO.get_or_init(open).as_ref()
    }

    /// Find the arena's init image and check that its offset is fixed; None leaves the
    /// emulated form.
    fn open() -> Option<Arena> {
        let at = here() as usize;
        let offset = at.wrapping_sub(tp()) as isize;
        // A second thread must find it at the same offset: the executable's static block.
        let other = std::thread::spawn(|| (here() as usize).wrapping_sub(tp()) as isize).join().ok()?;
        if other != offset {
            return None;
        }
        struct Find {
            at: usize,
            image: Option<usize>,
        }
        unsafe extern "C" fn visit(info: *mut libc::dl_phdr_info, _size: usize, data: *mut c_void) -> i32 {
            let find = &mut *(data as *mut Find);
            let info = &*info;
            let block = info.dlpi_tls_data as usize;
            for i in 0..info.dlpi_phnum as usize {
                let ph = &*info.dlpi_phdr.add(i);
                // The arena must lie in the part of the block the init image holds.
                if block != 0 && ph.p_type == libc::PT_TLS && find.at >= block && find.at + SIZE <= block + ph.p_filesz as usize {
                    find.image = Some(info.dlpi_addr as usize + ph.p_vaddr as usize + (find.at - block));
                    return 1;
                }
            }
            0
        }
        let mut find = Find { at, image: None };
        // SAFETY: `visit` reads what glibc hands it for the call.
        unsafe { libc::dl_iterate_phdr(Some(visit), &mut find as *mut Find as *mut c_void) };
        let image = find.image?;
        // The init image is in a read-only (RELRO) page of the executable: make it writable.
        let page = 4096.max(unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize);
        let lo = image & !(page - 1);
        let hi = (image + SIZE).next_multiple_of(page);
        // SAFETY: pages of this process's executable that hold its TLS init image.
        if unsafe { libc::mprotect(lo as *mut c_void, hi - lo, libc::PROT_READ | libc::PROT_WRITE) } != 0 {
            return None;
        }
        Some(Arena { offset, image, next: Mutex::new((0, 0)) })
    }

    /// One image's thread-local block in the arena.
    pub(crate) struct Place {
        at: usize,
        size: usize,
        generation: u64,
    }

    /// A place of `template.len()` bytes for an image, with `template` published: in the init
    /// image (every later thread) and in the calling thread. The answer's offset from the thread
    /// pointer is the same in every thread.
    pub(crate) fn place(template: &[u8], align: usize) -> Option<(Place, isize)> {
        let arena = arena()?;
        if align > ALIGN || template.is_empty() {
            return None;
        }
        let mut next = arena.next.lock().unwrap_or_else(|e| e.into_inner());
        let at = (next.0 + 8).next_multiple_of(align.max(8));
        if at + template.len() > SIZE {
            return None;
        }
        next.0 = at + template.len();
        next.1 += 1;
        let place = Place { at, size: template.len(), generation: MARK | next.1 };
        drop(next);
        // SAFETY: the bytes of a place no other image has, in the init image made writable.
        unsafe {
            let image = arena.image as *mut u8;
            // Generation 0 first, the data, then the generation: a thread whose block glibc copies
            // in between finds no generation and is filled by `enter`.
            (image.add(at - 8) as *mut u64).write_unaligned(0);
            std::ptr::copy_nonoverlapping(template.as_ptr(), image.add(at), template.len());
            std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
            (image.add(at - 8) as *mut u64).write_unaligned(place.generation);
        }
        place.enter();
        Some((place, arena.offset + at as isize))
    }

    impl Place {
        /// Make this place ready on the calling thread: a copy of the template unless its
        /// generation word is there.
        pub(crate) fn enter(&self) {
            let Some(arena) = arena() else { return };
            let block = here();
            // SAFETY: this thread's arena, and the init image's bytes of the same place.
            unsafe {
                let word = block.add(self.at - 8) as *mut u64;
                if word.read_unaligned() == self.generation {
                    return;
                }
                std::ptr::copy_nonoverlapping((arena.image as *const u8).add(self.at), block.add(self.at), self.size);
                word.write_unaligned(self.generation);
            }
        }
    }
}

/// Windows. A node's `thread_local!` compiles to an inline sequence: read the module's
/// `_tls_index`, read the thread's array of per-module blocks from the TEB (`gs:[0x58]` on x64,
/// `[x18, #0x58]` on ARM64), index it, add the variable's `SECREL` offset. No function of the
/// system is called, so nothing can redirect it to memory a loader keeps. What CAN be chosen is
/// the index and the offset: the runtime library has a block of its own, made by Windows for
/// every thread, and reserves an arena in it (`goofi_rt_tls_arena`). The image's `_tls_index`
/// holds the runtime's index and each `SECREL` names a place in the arena, so the node's own
/// instructions read the runtime's block, at the cost of a library's thread-local.
///
/// The initial values: Windows copies the runtime's template, not the node's, into each new
/// block. The runtime keeps a list of the images' places and templates; its TLS callback copies
/// them into the block of each thread made later (before the thread's start routine runs), the
/// loader copies them for the loading thread, and [`Place::enter`] for a thread that existed
/// before the load. A generation word in front of each place tells a ready place from a stale
/// one, so a place can be given to another image when its image is gone.
#[cfg(windows)]
pub(crate) mod win {
    use std::ffi::CStr;

    type ArenaFn = unsafe extern "C" fn() -> *mut u8;
    type SizeFn = unsafe extern "C" fn() -> usize;
    type ReserveFn = unsafe extern "C" fn(size: usize, align: usize, gen: *mut u64) -> isize;
    type PublishFn = unsafe extern "C" fn(at: usize, template: *const u8, size: usize, gen: u64);
    type ReleaseFn = unsafe extern "C" fn(at: usize);

    /// The runtime library's arena: its functions, and where the arena lies in the block.
    #[derive(Clone, Copy)]
    pub(crate) struct Arena {
        /// The runtime library's TLS index: what Windows wrote to its `_tls_index`.
        pub index: u32,
        /// The arena's offset in the runtime's per-thread block.
        offset: usize,
        size: usize,
        reserve: ReserveFn,
        publish: PublishFn,
        enter: PublishFn,
        release: ReleaseFn,
    }

    /// The calling thread's array of per-module TLS blocks (`TEB.ThreadLocalStoragePointer`).
    unsafe fn blocks() -> *const *mut u8 {
        let array: *const *mut u8;
        #[cfg(target_arch = "x86_64")]
        std::arch::asm!("mov {}, gs:[0x58]", out(reg) array, options(nostack, readonly, preserves_flags));
        #[cfg(target_arch = "aarch64")]
        std::arch::asm!("ldr {}, [x18, #0x58]", out(reg) array, options(nostack, readonly, preserves_flags));
        array
    }

    impl Arena {
        /// The arena of the runtime library at `base`, when it exports one. `export` answers an
        /// export of that library by name (0: none).
        ///
        /// # Safety
        /// `base` is the base of a loaded PE image of this process.
        pub unsafe fn open(base: usize, export: &dyn Fn(&CStr) -> usize) -> Result<Option<Arena>, String> {
            let f = |name: &CStr| -> Result<usize, String> {
                match export(name) {
                    0 => Err(format!("the runtime library has `goofi_rt_tls_arena` and lacks `{}`", name.to_string_lossy())),
                    a => Ok(a),
                }
            };
            let arena = export(c"goofi_rt_tls_arena");
            if arena == 0 {
                return Ok(None);
            }
            // IMAGE_TLS_DIRECTORY64 of the library: data directory 9 of a PE32+ optional header.
            let header = base + ((base + 0x3c) as *const u32).read_unaligned() as usize;
            let optional = header + 24;
            if (optional as *const u16).read_unaligned() != 0x20b {
                return Err("the runtime library is not a PE32+ image".into());
            }
            let (rva, len) = (((optional + 112 + 9 * 8) as *const u32).read_unaligned() as usize, ((optional + 116 + 9 * 8) as *const u32).read_unaligned() as usize);
            if rva == 0 || len < 40 {
                return Err("the runtime library exports an arena and has no TLS directory".into());
            }
            let dir = (base + rva) as *const u64;
            let (start, end, index_at) = (dir.read_unaligned() as usize, dir.add(1).read_unaligned() as usize, dir.add(2).read_unaligned() as usize);
            let zero_fill = (dir.add(4) as *const u32).read_unaligned() as usize;
            let index = (index_at as *const u32).read_volatile();
            // The arena's place in this thread's block; the same in every thread's block.
            let block = *blocks().add(index as usize) as usize;
            let here = std::mem::transmute::<usize, ArenaFn>(arena)() as usize;
            let size = std::mem::transmute::<usize, SizeFn>(f(c"goofi_rt_tls_arena_size")?)();
            let offset = here.wrapping_sub(block);
            if block == 0 || here < block || offset + size > end - start + zero_fill {
                return Err(format!("the runtime library's arena ({size} bytes at {offset:#x}) is not inside its thread-local block ({} bytes)", end - start + zero_fill));
            }
            Ok(Some(Arena {
                index,
                offset,
                size,
                reserve: std::mem::transmute::<usize, ReserveFn>(f(c"goofi_rt_tls_reserve")?),
                publish: std::mem::transmute::<usize, PublishFn>(f(c"goofi_rt_tls_publish")?),
                enter: std::mem::transmute::<usize, PublishFn>(f(c"goofi_rt_tls_enter")?),
                release: std::mem::transmute::<usize, ReleaseFn>(f(c"goofi_rt_tls_release")?),
            }))
        }

        /// A place for `size` bytes of thread-local data with alignment `align`.
        pub fn reserve(&self, size: usize, align: usize) -> Result<Place, String> {
            let mut gen = 0;
            // SAFETY: the runtime's allocator of arena places.
            let at = unsafe { (self.reserve)(size, align, &mut gen) };
            if at < 0 {
                return Err(format!("the runtime library's thread-local arena ({} bytes) has no room for the node's {size} bytes; compile the node with `-Z tls-model=emulated`", self.size));
            }
            Ok(Place { arena: *self, at: at as usize, size, gen, template: 0, kept: false })
        }
    }

    /// One image's place in the arena. Dropping it gives the place back.
    pub(crate) struct Place {
        arena: Arena,
        at: usize,
        size: usize,
        gen: u64,
        template: usize,
        kept: bool,
    }

    impl Place {
        /// The offset of the place in the runtime's per-thread block: the `SECREL` base.
        pub fn block_offset(&self) -> u64 {
            (self.arena.offset + self.at) as u64
        }

        /// The template is in the image at `template`: from now on every new thread gets it,
        /// and the calling thread has it now.
        pub fn publish(&mut self, template: usize) {
            self.template = template;
            // SAFETY: `template` is `size` bytes of the mapped image, which outlives the place.
            unsafe { (self.arena.publish)(self.at, template as *const u8, self.size, self.gen) };
        }

        pub fn enter(&self) {
            // SAFETY: as `publish`.
            unsafe { (self.arena.enter)(self.at, self.template as *const u8, self.size, self.gen) };
        }

        /// Never give the place back: a thread may still run a destructor that uses it.
        pub fn keep(&mut self) {
            self.kept = true;
        }
    }

    impl Drop for Place {
        fn drop(&mut self) {
            if !self.kept {
                // SAFETY: the place `reserve` gave, of an image no code runs in any more.
                unsafe { (self.arena.release)(self.at) };
            }
        }
    }

    // A plain address: the place is used by the image that owns it.
    unsafe impl Send for Place {}
    unsafe impl Sync for Place {}
}

/// macOS. A node's `thread_local!` compiles to a call through a descriptor of `__thread_vars`:
/// `desc->thunk(desc)` answers the variable's address for the calling thread (`TLVP`
/// relocations; on x86-64 `callq *(%rdi)`, on ARM64 `blr`). dyld fills the descriptors of an
/// image it maps: the thunk `tlv_get_addr`, a pthread key of the image, the variable's offset
/// in the image's per-thread block, which `tlv_get_addr` makes at a thread's first access from
/// the image's template and frees through the key's destructor at the thread's exit.
///
/// The loader does the same for an image it maps ([`Key`]): a pthread key of the image's own,
/// and [`thunk`], which has the instructions of dyld's fast path (read the key's slot of the
/// thread's TSD, add the offset) and, on a null slot, makes the block from the image's template.
/// So a node's thread-local costs what a library's costs, a thread that existed before the load
/// gets its block at its first access, and a block is freed when its thread ends. The TSD read
/// is checked against `pthread_getspecific` when a key is made; if they ever differ, the
/// descriptors get the thunk that always asks `pthread_getspecific`.
///
/// Order at thread exit: a node's thread-local destructor runs in std's list, which dyld's
/// terminator key runs (`_tlv_atexit`); that key is made when libSystem starts, so libpthread,
/// which cleans the keys in ascending order, runs it before the key of any image, dyld's or
/// this loader's, frees a block.
#[cfg(target_os = "macos")]
pub(crate) mod mac {
    use std::ffi::c_void;
    use std::sync::Mutex;

    /// One image's thread-local blocks.
    struct Entry {
        key: libc::pthread_key_t,
        template: usize,
        data: usize,
        size: usize,
        align: usize,
        /// Every block made and not freed: (the address the thunk answers from, the allocation).
        blocks: Vec<(usize, usize)>,
    }

    static ENTRIES: Mutex<Vec<Entry>> = Mutex::new(Vec::new());

    fn entries() -> std::sync::MutexGuard<'static, Vec<Entry>> {
        ENTRIES.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A descriptor as the loader writes it: thunk, key, offset (each 8 bytes).
    #[repr(C)]
    struct Desc {
        thunk: usize,
        key: usize,
        offset: usize,
    }

    extern "C" {
        fn objload_tlv_thunk();
        fn objload_tlv_slow_entry();
        fn objload_tsd_read(key: usize) -> usize;
    }

    /// The thunk's slow path: this thread has no block of the image yet (or the fast path is
    /// not used). Make it from the template, then answer the variable's address.
    #[no_mangle]
    unsafe extern "C" fn objload_tlv_slow(desc: *const Desc) -> *mut u8 {
        let desc = &*desc;
        let key = desc.key as libc::pthread_key_t;
        let mut block = libc::pthread_getspecific(key) as usize;
        if block == 0 {
            let mut all = entries();
            let Some(e) = all.iter_mut().find(|e| e.key == key) else {
                // The image is gone: no node code can run here.
                std::process::abort();
            };
            let align = e.align.max(16);
            let mut base: *mut c_void = std::ptr::null_mut();
            if libc::posix_memalign(&mut base, align, e.size.max(1)) != 0 {
                std::process::abort();
            }
            std::ptr::copy_nonoverlapping(e.template as *const u8, base as *mut u8, e.data);
            std::ptr::write_bytes((base as *mut u8).add(e.data), 0, e.size - e.data);
            block = base as usize;
            e.blocks.push((block, block));
            drop(all);
            libc::pthread_setspecific(key, block as *const c_void);
        }
        (block + desc.offset) as *mut u8
    }

    /// The key's destructor: the thread ends, its block goes.
    unsafe extern "C" fn destroy(block: *mut c_void) {
        let mut all = entries();
        for e in all.iter_mut() {
            if let Some(i) = e.blocks.iter().position(|b| b.0 == block as usize) {
                let (_, base) = e.blocks.swap_remove(i);
                libc::free(base as *mut c_void);
                return;
            }
        }
    }

    /// The pthread key of one image, and its thunk.
    pub(crate) struct Key {
        key: libc::pthread_key_t,
        thunk: usize,
        kept: bool,
    }

    impl Key {
        /// A key for an image whose template is `data` initial bytes at `template` followed by
        /// zeroes up to `size`, with alignment `align`.
        pub fn new(template: usize, data: usize, size: usize, align: usize) -> Result<Key, String> {
            let mut key = 0;
            // SAFETY: a key with this module's destructor; the checks write and clear its own slot.
            unsafe {
                if libc::pthread_key_create(&mut key, Some(destroy)) != 0 {
                    return Err(format!("pthread_key_create: {}", std::io::Error::last_os_error()));
                }
                // The fast path reads the TSD slot the way dyld's thunk does: check it once.
                let probe = &key as *const _ as usize;
                libc::pthread_setspecific(key, probe as *const c_void);
                let fast = objload_tsd_read(key as usize) == probe && libc::pthread_getspecific(key) as usize == probe;
                libc::pthread_setspecific(key, std::ptr::null());
                let thunk = if fast { objload_tlv_thunk as *const () as usize } else { objload_tlv_slow_entry as *const () as usize };
                entries().push(Entry { key, template, data, size, align, blocks: Vec::new() });
                Ok(Key { key, thunk, kept: false })
            }
        }

        pub fn thunk(&self) -> usize {
            self.thunk
        }

        pub fn key(&self) -> usize {
            self.key as usize
        }

        /// Never delete the key: a thread may still run a destructor of the image.
        pub fn keep(&mut self) {
            self.kept = true;
        }
    }

    impl Drop for Key {
        fn drop(&mut self) {
            if self.kept {
                return;
            }
            // SAFETY: libpthread's key delete clears the key's slot in every thread
            // (`pthread_key_delete` in libpthread's `pthread_tsd.c`), so no thread finds a block
            // after this; the blocks are freed here, as no code of the image runs any more.
            unsafe {
                libc::pthread_key_delete(self.key);
                let mut all = entries();
                if let Some(i) = all.iter().position(|e| e.key == self.key) {
                    for (_, base) in all.swap_remove(i).blocks {
                        libc::free(base as *mut c_void);
                    }
                }
            }
        }
    }

    // ARM64: the TLV calling convention (LLVM `CSR_Darwin_AArch64_TLS`) lets the thunk change
    // x0, x16, x17 and lr alone; the slow path saves every other register a call may change.
    #[cfg(target_arch = "aarch64")]
    std::arch::global_asm!(
        ".globl _objload_tlv_thunk",
        ".p2align 2",
        "_objload_tlv_thunk:",
        "ldr x16, [x0, #8]",
        "mrs x17, tpidrro_el0",
        "and x17, x17, #-8",
        "ldr x17, [x17, x16, lsl #3]",
        "cbz x17, Lobjload_tlv_slow",
        "ldr x16, [x0, #16]",
        "add x0, x17, x16",
        "ret",
        ".globl _objload_tsd_read",
        ".p2align 2",
        "_objload_tsd_read:",
        "mrs x17, tpidrro_el0",
        "and x17, x17, #-8",
        "ldr x0, [x17, x0, lsl #3]",
        "ret",
        ".globl _objload_tlv_slow_entry",
        ".p2align 2",
        "_objload_tlv_slow_entry:",
        "Lobjload_tlv_slow:",
        "stp x29, x30, [sp, #-16]!",
        "mov x29, sp",
        "sub sp, sp, #640",
        "stp x1, x2, [sp, #0]",
        "stp x3, x4, [sp, #16]",
        "stp x5, x6, [sp, #32]",
        "stp x7, x8, [sp, #48]",
        "stp x9, x10, [sp, #64]",
        "stp x11, x12, [sp, #80]",
        "stp x13, x14, [sp, #96]",
        "str x15, [sp, #112]",
        "stp q0, q1, [sp, #128]",
        "stp q2, q3, [sp, #160]",
        "stp q4, q5, [sp, #192]",
        "stp q6, q7, [sp, #224]",
        "stp q8, q9, [sp, #256]",
        "stp q10, q11, [sp, #288]",
        "stp q12, q13, [sp, #320]",
        "stp q14, q15, [sp, #352]",
        "stp q16, q17, [sp, #384]",
        "stp q18, q19, [sp, #416]",
        "stp q20, q21, [sp, #448]",
        "stp q22, q23, [sp, #480]",
        "stp q24, q25, [sp, #512]",
        "stp q26, q27, [sp, #544]",
        "stp q28, q29, [sp, #576]",
        "stp q30, q31, [sp, #608]",
        "bl _objload_tlv_slow",
        "ldp q30, q31, [sp, #608]",
        "ldp q28, q29, [sp, #576]",
        "ldp q26, q27, [sp, #544]",
        "ldp q24, q25, [sp, #512]",
        "ldp q22, q23, [sp, #480]",
        "ldp q20, q21, [sp, #448]",
        "ldp q18, q19, [sp, #416]",
        "ldp q16, q17, [sp, #384]",
        "ldp q14, q15, [sp, #352]",
        "ldp q12, q13, [sp, #320]",
        "ldp q10, q11, [sp, #288]",
        "ldp q8, q9, [sp, #256]",
        "ldp q6, q7, [sp, #224]",
        "ldp q4, q5, [sp, #192]",
        "ldp q2, q3, [sp, #160]",
        "ldp q0, q1, [sp, #128]",
        "ldr x15, [sp, #112]",
        "ldp x13, x14, [sp, #96]",
        "ldp x11, x12, [sp, #80]",
        "ldp x9, x10, [sp, #64]",
        "ldp x7, x8, [sp, #48]",
        "ldp x5, x6, [sp, #32]",
        "ldp x3, x4, [sp, #16]",
        "ldp x1, x2, [sp, #0]",
        "mov sp, x29",
        "ldp x29, x30, [sp], #16",
        "ret",
    );

    // x86-64: the TLV calling convention (LLVM `CSR_64_TLS_Darwin`) lets the thunk change rax,
    // rdi and the flags; the slow path saves the other argument registers and every xmm
    // register, as dyld's own slow path does.
    #[cfg(target_arch = "x86_64")]
    std::arch::global_asm!(
        ".globl _objload_tlv_thunk",
        ".p2align 4",
        "_objload_tlv_thunk:",
        "movq 8(%rdi), %rax",
        "movq %gs:(,%rax,8), %rax",
        "testq %rax, %rax",
        "je Lobjload_tlv_slow",
        "addq 16(%rdi), %rax",
        "retq",
        ".globl _objload_tsd_read",
        ".p2align 4",
        "_objload_tsd_read:",
        "movq %gs:(,%rdi,8), %rax",
        "retq",
        ".globl _objload_tlv_slow_entry",
        ".p2align 4",
        "_objload_tlv_slow_entry:",
        "Lobjload_tlv_slow:",
        "pushq %rbp",
        "movq %rsp, %rbp",
        "subq $320, %rsp",
        "andq $-16, %rsp",
        "movq %rdi, 0(%rsp)",
        "movq %rsi, 8(%rsp)",
        "movq %rdx, 16(%rsp)",
        "movq %rcx, 24(%rsp)",
        "movq %r8, 32(%rsp)",
        "movq %r9, 40(%rsp)",
        "movq %r10, 48(%rsp)",
        "movq %r11, 56(%rsp)",
        "movdqu %xmm0, 64(%rsp)",
        "movdqu %xmm1, 80(%rsp)",
        "movdqu %xmm2, 96(%rsp)",
        "movdqu %xmm3, 112(%rsp)",
        "movdqu %xmm4, 128(%rsp)",
        "movdqu %xmm5, 144(%rsp)",
        "movdqu %xmm6, 160(%rsp)",
        "movdqu %xmm7, 176(%rsp)",
        "movdqu %xmm8, 192(%rsp)",
        "movdqu %xmm9, 208(%rsp)",
        "movdqu %xmm10, 224(%rsp)",
        "movdqu %xmm11, 240(%rsp)",
        "movdqu %xmm12, 256(%rsp)",
        "movdqu %xmm13, 272(%rsp)",
        "movdqu %xmm14, 288(%rsp)",
        "movdqu %xmm15, 304(%rsp)",
        "callq _objload_tlv_slow",
        "movdqu 304(%rsp), %xmm15",
        "movdqu 288(%rsp), %xmm14",
        "movdqu 272(%rsp), %xmm13",
        "movdqu 256(%rsp), %xmm12",
        "movdqu 240(%rsp), %xmm11",
        "movdqu 224(%rsp), %xmm10",
        "movdqu 208(%rsp), %xmm9",
        "movdqu 192(%rsp), %xmm8",
        "movdqu 176(%rsp), %xmm7",
        "movdqu 160(%rsp), %xmm6",
        "movdqu 144(%rsp), %xmm5",
        "movdqu 128(%rsp), %xmm4",
        "movdqu 112(%rsp), %xmm3",
        "movdqu 96(%rsp), %xmm2",
        "movdqu 80(%rsp), %xmm1",
        "movdqu 64(%rsp), %xmm0",
        "movq 56(%rsp), %r11",
        "movq 48(%rsp), %r10",
        "movq 40(%rsp), %r9",
        "movq 32(%rsp), %r8",
        "movq 24(%rsp), %rcx",
        "movq 16(%rsp), %rdx",
        "movq 8(%rsp), %rsi",
        "movq 0(%rsp), %rdi",
        "movq %rbp, %rsp",
        "popq %rbp",
        "retq",
        options(att_syntax)
    );
}
