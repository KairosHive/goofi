//! Windows. A node's `thread_local!` compiles to an inline sequence: read the module's
//! `_tls_index`, read the thread's array of per-module blocks from the TEB (`gs:[0x58]` on x64,
//! `[x18, #0x58]` on ARM64), index it, add the variable's `SECREL` offset. No function of the
//! system is called, so nothing can redirect it to memory a loader keeps. What CAN be chosen is
//! the index and the offset: the runtime library has a block of its own, made by Windows for
//! every thread, and reserves an arena in it (`goofi_rt_tls_arena`). The image's `_tls_index`
//! holds the runtime's index and each `SECREL` names a place in the arena, so the node's own
//! instructions read the runtime's block, at the cost of a library's thread-local.
//!
//! The initial values: Windows copies the runtime's template, not the node's, into each new
//! block. The runtime keeps a list of the images' places and templates; its TLS callback copies
//! them into the block of each thread made later (before the thread's start routine runs), the
//! loader copies them for the loading thread, and [`Place::enter`] for a thread that existed
//! before the load. A generation word in front of each place tells a ready place from a stale
//! one, so a place can be given to another image when its image is gone.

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
