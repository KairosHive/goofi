//! One image and one load, on every system: check the processor, map, link, seal, register the
//! unwind tables. The system's part of each step is in `crate::os`.

use crate::os::{self, Place, Runtime, Space, Unwind};
use crate::plan::Plan;
use crate::{Arch, Stats};
use std::collections::HashMap;

/// What a link gives the system's unwinder: each system reads the form its unwinder takes.
#[derive(Default)]
pub struct Tables {
    /// Offset and size of each section of call frame records in the image, each followed by
    /// a zero word (libgcc registers a section).
    pub eh_frames: Vec<(usize, usize)>,
    /// The offset in the image of each FDE of those sections (libunwind registers an FDE).
    pub fdes: Vec<usize>,
    /// FDEs written from compact unwind encodings, with absolute addresses (a CIE first), and
    /// the offset of each FDE in it. They live outside the image.
    pub synthetic: (Vec<u8>, Vec<usize>),
    /// Where the sorted function table is in the image, and how many entries it has (Windows).
    pub pdata: (usize, usize),
    /// The addresses where a `catch` continues (Windows, `.gehcont$y`).
    pub ehcont: Vec<u64>,
}

/// The image after relocation: where the entry symbols are and what to register.
pub struct Linked {
    pub exports: HashMap<String, u64>,
    pub tables: Tables,
    /// Every function of the objects, local ones too: its address, size and name, for the
    /// names of node frames in a backtrace (`trace`).
    pub functions: crate::trace::Functions,
    pub stats: Stats,
}

/// How to load.
#[derive(Clone, Copy)]
pub struct Options<'a> {
    /// Register the unwind tables. False is the broken variant of the panic fixture, where a
    /// panic in the image cannot unwind.
    pub unwind: bool,
    /// Linux: back the text with a sealed memfd, so that no anonymous page is ever made
    /// executable (what SELinux `deny_execmem` refuses). The address is the same.
    pub memfd: bool,
    /// Windows: the placement before round 5, within 1.75 GiB of the runtime and no nearer by
    /// intent. The bench's broken variant of the placement; nothing else uses it.
    pub far: bool,
    /// The grant's libraries: the system names come from them and from no other place.
    pub libraries: Option<&'a crate::Libraries>,
}

impl Default for Options<'_> {
    fn default() -> Self {
        Options { unwind: true, memfd: false, far: false, libraries: None }
    }
}

/// The processor of this process.
pub(crate) fn here() -> Arch {
    if cfg!(target_arch = "aarch64") {
        Arch::Aarch64
    } else {
        Arch::X86_64
    }
}

/// Windows: the distances from the runtime libraries at which an image is placed, nearest first: the
/// reach of a call, so that every call into the runtime is direct, then the reach of a 32-bit
/// relative data address (`rel32` on x86-64, and the bound this loader has always used on ARM64,
/// where `ADRP` reaches 4 GiB). On ARM64 the first is 128 MiB: an image placed only within the
/// second calls every runtime function through a veneer. `far` keeps the widest alone: the
/// placement before round 5, which the bench keeps as its broken variant.
pub fn windows(arch: Arch, far: bool) -> &'static [usize] {
    let all: &'static [usize] = match arch {
        Arch::X86_64 => &[0x7000_0000],
        Arch::Aarch64 => &[0x0780_0000, 0x7000_0000],
    };
    if far { &all[all.len() - 1..] } else { all }
}

/// The first address, in steps of the allocation grain from the low end, at which `len` bytes
/// are free and lie within `reach` of every byte of every module (`(base, size)`). `region`
/// answers the region that holds an address: its base, its size and whether it is free; `take`
/// claims `len` bytes at an address and answers where it got them.
pub fn reserve_within(
    modules: &[(usize, usize)],
    len: usize,
    reach: usize,
    region: &mut dyn FnMut(usize) -> Option<(usize, usize, bool)>,
    take: &mut dyn FnMut(usize) -> Option<usize>,
) -> Option<usize> {
    const GRAIN: usize = 0x1_0000;
    let low = modules.iter().map(|m| m.0).min()?;
    let high = modules.iter().map(|m| m.0 + m.1).max()?;
    let last = (low + reach).saturating_sub(len);
    let mut at = crate::up(high.saturating_sub(reach).max(GRAIN), GRAIN);
    while at < last {
        let (base, size, free) = region(at)?;
        let end = base + size;
        if free && at + len <= end {
            if let Some(p) = take(at) {
                return Some(p);
            }
        }
        at = crate::up(end.max(at + GRAIN), GRAIN);
    }
    None
}

/// The runtime's count of the threads an image started (feature `counted-threads` of the
/// runtime): its id, and the runtime's `goofi_rt_image_live` and `_remove`.
type Counted = (u64, extern "C" fn(u64) -> usize, extern "C" fn(u64));

/// An image whose one reason to stay mapped is a thread it may start, counted by the runtime
/// (`goofi_rt_image_add`) when the runtime counts threads: then it is unmapped once its
/// threads have ended, instead of never.
fn counted(plan: &Plan, rt: &Runtime, base: usize, len: usize) -> Option<Counted> {
    let mut reasons = plan.undefined().filter_map(crate::outlives);
    if plan.tls_size() > 0 || !reasons.all(|r| r.starts_with("it can start a thread")) {
        return None;
    }
    let (add, live, remove) = (rt.symbol("goofi_rt_image_add")?, rt.symbol("goofi_rt_image_live")?, rt.symbol("goofi_rt_image_remove")?);
    // SAFETY: the runtime's three functions of `hook::threads`, with these C signatures.
    unsafe {
        let add = std::mem::transmute::<*const u8, extern "C" fn(usize, usize) -> u64>(add);
        Some((add(base, len), std::mem::transmute::<*const u8, extern "C" fn(u64) -> usize>(live), std::mem::transmute::<*const u8, extern "C" fn(u64)>(remove)))
    }
}

/// One crate's objects, linked and mapped. Dropping it takes the memory away, unless it is
/// pinned.
pub struct Image {
    space: Space,
    unwind: Unwind,
    exports: HashMap<String, u64>,
    stats: Stats,
    counted: Option<Counted>,
    /// The storage of the image's own thread-locals, when it declares some.
    tls: Option<Place>,
    /// False until the load is whole: a failed load gives its memory back.
    whole: bool,
}

// SAFETY: the image is immutable after `load`; what runs in it is the caller's contract.
unsafe impl Send for Image {}
unsafe impl Sync for Image {}

impl Image {
    /// Link `objects`, the relocatable objects of one crate, against `rt`.
    pub fn load(objects: &[&[u8]], rt: &Runtime) -> Result<Image, String> {
        Image::load_options(objects, rt, Options::default())
    }

    /// [`Image::load`], with the unwind tables registered or (`unwind` false) left out.
    pub fn load_with(objects: &[&[u8]], rt: &Runtime, unwind: bool) -> Result<Image, String> {
        Image::load_options(objects, rt, Options { unwind, ..Options::default() })
    }

    /// [`Image::load`] with the system grant: the system names come from `libs`.
    pub fn load_granted(objects: &[&[u8]], rt: &Runtime, libs: &crate::Libraries) -> Result<Image, String> {
        Image::load_options(objects, rt, Options { libraries: Some(libs), ..Options::default() })
    }

    /// [`Image::load`] with the text backed by a memfd (see [`Options::memfd`]).
    pub fn load_memfd(objects: &[&[u8]], rt: &Runtime) -> Result<Image, String> {
        Image::load_options(objects, rt, Options { memfd: true, ..Options::default() })
    }

    /// [`Image::load`] at the far placement (see [`Options::far`]).
    pub fn load_far(objects: &[&[u8]], rt: &Runtime) -> Result<Image, String> {
        Image::load_options(objects, rt, Options { far: true, ..Options::default() })
    }

    /// [`Image::load`] with every option. No capability check: `caps::load` does that.
    pub fn load_options(objects: &[&[u8]], rt: &Runtime, options: Options) -> Result<Image, String> {
        Image::load_plan(Plan::new(objects)?, rt, options)
    }

    /// r8/M: map and link a plan that the capability gate has read (`caps::load`): one parse
    /// for the check and the link.
    pub(crate) fn load_plan(plan: Plan, rt: &Runtime, options: Options) -> Result<Image, String> {
        let here = here();
        if plan.arch != here {
            return Err(format!("the objects are for {:?}, this process is {here:?}", plan.arch));
        }
        let space = Space::map(rt, plan.text, plan.size(), options.far)?;
        crate::profile::lap("map");
        // From here a failure drops `image`, which gives the memory back.
        let mut image = Image { space, unwind: Unwind::default(), exports: HashMap::new(), stats: Stats::default(), counted: None, tls: None, whole: false };
        let (linked, place) = os::link(&plan, &mut image.space, rt, options.libraries)?;
        crate::profile::lap("relocate");
        image.tls = place;
        image.exports = linked.exports;
        image.stats = linked.stats;
        if options.unwind && image.stats.no_dwarf > 0 {
            return Err(format!("{} function(s) have no unwind information this loader can register: a panic through one could not be caught", image.stats.no_dwarf));
        }
        image.space.seal(plan.text, plan.ro, options.memfd)?;
        if let Some(place) = &mut image.tls {
            place.publish(&image.space, &plan);
        }
        if options.unwind {
            image.unwind = Unwind::register(&image.space, linked.tables)?;
        }
        let (base, len) = image.space.range();
        crate::trace::register(base, len, linked.functions);
        image.counted = image.stats.pinned.as_ref().and_then(|_| counted(&plan, rt, base, len));
        if image.counted.is_some() {
            image.stats.pinned = None;
        }
        if let (Some(place), Some(_)) = (&mut image.tls, &image.stats.pinned) {
            // A thread may run a destructor of this node at its exit: the storage stays.
            place.keep();
        }
        image.whole = true;
        crate::profile::lap("protect");
        Ok(image)
    }

    /// The address of a global symbol the image defines.
    pub fn symbol(&self, name: &str) -> Option<*const u8> {
        self.exports.get(name).map(|a| *a as *const u8)
    }

    /// Make the node's thread-local data of the calling thread ready: once on each thread
    /// that existed before `load` (the loading thread and every thread made later are ready
    /// already), before node code runs on it. One comparison when it is ready.
    pub fn enter(&self) {
        if let Some(p) = &self.tls {
            p.enter();
        }
    }

    /// Does the image reach its own thread-locals at a fixed offset from the thread pointer
    /// (the local-exec form of ELF), rather than through a call.
    pub fn tls_static(&self) -> bool {
        self.tls.as_ref().is_some_and(Place::is_static)
    }

    pub fn stats(&self) -> &Stats {
        &self.stats
    }

    /// The mapping (on macOS the code mapping): where it starts and how long it is.
    pub fn range(&self) -> (usize, usize) {
        self.space.range()
    }

    /// How many `catch` continuation addresses the objects name, and the error code of Windows
    /// if it did not take them.
    pub fn eh_targets(&self) -> (usize, Option<u32>) {
        self.unwind.eh_targets()
    }

    /// The `catch` continuation addresses themselves, for a registration by another process.
    pub fn eh_addresses(&self) -> &[u64] {
        self.unwind.eh_addresses()
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        if !self.whole {
            self.unwind.remove();
            self.space.release();
            return;
        }
        if self.stats.pinned.is_some() {
            self.unwind.leak();
            return;
        }
        if let Some((id, live, remove)) = self.counted {
            // A thread the image started still runs: the image stays, as a pinned one does.
            if live(id) > 0 {
                // Its thread-local place stays as well: that thread can read it.
                if let Some(place) = &mut self.tls {
                    place.keep();
                }
                self.unwind.leak();
                return;
            }
            remove(id);
        }
        crate::trace::unregister(self.space.range().0);
        self.unwind.remove();
        self.space.retire();
    }
}
