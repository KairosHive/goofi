//! Thread-local storage for an ELF object that declares its own (`.tdata`, `.tbss`): [`arena`],
//! a place at a fixed offset from the thread pointer, reached by the local-exec sequence the
//! linker writes in place of the call. Where no place is free: one allocation for each (thread,
//! object), made at the first access and filled from the object's template, reached through the
//! call the object makes for any thread-local: on x86-64 `__tls_get_addr`, which the linker points
//! at [`get_addr`]; on AArch64 a TLS descriptor, whose resolver is [`entry`].

use std::alloc::Layout;
use std::cell::Cell;
use std::ffi::c_void;
use std::sync::{Arc, Mutex, OnceLock};

/// The initial image of one object's thread-local block.
pub(crate) struct Template {
    pub bytes: Vec<u8>,
    pub align: usize,
}

/// Marks a `module` word as one of ours; glibc's own module ids are small counts.
pub(crate) const EMULATED: usize = 1 << 63;
/// Marks a `module` word whose offset is from the thread pointer: a place of [`arena`].
pub(crate) const STATIC: usize = 1 << 62;

/// The argument of `__tls_get_addr`: glibc's `tls_index`.
#[repr(C)]
pub(crate) struct Index {
    pub module: usize,
    pub offset: usize,
}

/// Every template ever registered, by key. A key is never reused: a thread that still holds a
/// block of an unloaded object holds it under a key no new object gets.
static TEMPLATES: Mutex<Vec<Arc<Template>>> = Mutex::new(Vec::new());

pub(crate) fn register(template: Template) -> usize {
    let mut all = TEMPLATES.lock().unwrap_or_else(|e| e.into_inner());
    all.push(Arc::new(template));
    all.len() - 1
}

struct Blocks(Vec<(*mut u8, Layout)>);

thread_local! {
    /// This thread's blocks. A plain pointer with no destructor: the blocks are freed by the
    /// pthread key below, which glibc runs AFTER every Rust thread-local destructor, so a node's
    /// destructor still finds its value.
    static BLOCKS: Cell<*mut Blocks> = const { Cell::new(std::ptr::null_mut()) };
}

unsafe extern "C" fn free_blocks(p: *mut c_void) {
    let blocks = Box::from_raw(p as *mut Blocks);
    for (ptr, layout) in &blocks.0 {
        if !ptr.is_null() {
            std::alloc::dealloc(*ptr, *layout);
        }
    }
}

fn cleanup_key() -> libc::pthread_key_t {
    static KEY: OnceLock<libc::pthread_key_t> = OnceLock::new();
    *KEY.get_or_init(|| {
        let mut key = 0;
        // SAFETY: a plain key with a destructor that takes back the box `block` stored.
        unsafe { libc::pthread_key_create(&mut key, Some(free_blocks)) };
        key
    })
}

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

type GetAddr = unsafe extern "C" fn(*const Index) -> *mut u8;

fn real() -> GetAddr {
    static REAL: OnceLock<usize> = OnceLock::new();
    let addr = *REAL.get_or_init(|| unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"__tls_get_addr".as_ptr()) as usize });
    assert!(addr != 0, "the C library exports no __tls_get_addr");
    // SAFETY: the address of glibc's `__tls_get_addr`, which has this signature.
    unsafe { std::mem::transmute::<usize, GetAddr>(addr) }
}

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
#[cfg(target_arch = "aarch64")]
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
#[cfg(target_arch = "aarch64")]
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
/// A place holds no pointer into the image, so the image can be unmapped (a thread-local with
/// a destructor pins it by the name that registers the destructor, as on every system). The
/// place of an image that is dropped and not pinned goes back, and a later image takes it by
/// the one rule of [`crate::places`]: a thread that saw the first image holds its bytes there
/// under a generation no other image has. A template that does not fit, an alignment above
/// [`ALIGN`], or an executable whose arena is not where this module expects: no place, and the
/// image keeps the emulated blocks above.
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
        places: Mutex<crate::places::Places>,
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
        Some(Arena { offset, image, places: Mutex::new(crate::places::Places::new()) })
    }

    /// One image's thread-local block in the arena.
    pub(crate) struct Place {
        at: usize,
        size: usize,
        generation: u64,
        kept: bool,
    }

    /// A place of `template.len()` bytes for an image, with `template` published: in the init
    /// image (every later thread) and in the calling thread. The answer's offset from the thread
    /// pointer is the same in every thread.
    pub(crate) fn place(template: &[u8], align: usize) -> Option<(Place, isize)> {
        let arena = arena()?;
        if align > ALIGN || template.is_empty() {
            return None;
        }
        let (at, generation) = arena.places.lock().unwrap_or_else(|e| e.into_inner()).take(template.len(), align.max(8), 8, SIZE)?;
        let place = Place { at, size: template.len(), generation: MARK | generation, kept: false };
        // SAFETY: the bytes of a place no other live image has, in the init image made writable.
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

        /// Never give the place back: a thread may still run a destructor that uses it.
        pub(crate) fn keep(&mut self) {
            self.kept = true;
        }
    }

    impl Drop for Place {
        fn drop(&mut self) {
            if let (false, Some(arena)) = (self.kept, arena()) {
                arena.places.lock().unwrap_or_else(|e| e.into_inner()).give(self.at);
            }
        }
    }
}
