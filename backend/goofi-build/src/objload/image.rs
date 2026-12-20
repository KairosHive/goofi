//! One image and one load, on every system: check the processor, map, link, seal, register the
//! unwind tables. The system's part of each step is in `os`.

use crate::objload::holds::Held;
use crate::objload::os::{self, Place, Runtime, Space, Unwind};
use crate::objload::plan::Plan;
use crate::objload::{Arch, Stats};
use std::collections::{HashMap, VecDeque};
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicUsize, Ordering};
use goofi_supervisor::sync::Mutex;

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
    #[cfg_attr(not(windows), expect(dead_code, reason = "only the Windows unwinder reads it"))]
    pub pdata: (usize, usize),
}

/// The image after relocation: where the entry symbols are and what to register.
pub struct Linked {
    pub exports: HashMap<String, u64>,
    pub tables: Tables,
    pub stats: Stats,
}

/// The processor of this process.
pub(crate) fn here() -> Arch {
    if cfg!(target_arch = "aarch64") {
        Arch::Aarch64
    } else {
        Arch::X86_64
    }
}

/// One crate's objects, linked and mapped. Dropping it takes the memory away when no code of
/// it can run any more (`holds`), unless it is pinned.
pub struct Image {
    mapping: ManuallyDrop<Mapping>,
    exports: HashMap<String, u64>,
    stats: Stats,
    /// The runtime's record of the image, which counts its holds.
    held: Option<Held>,
    /// False until the load is whole: a failed load gives its memory back.
    whole: bool,
}

/// The bytes of address space that the ranges of unmapped images keep, at the most: the same
/// number on every system.
pub const RETIRED: usize = 256 << 20;

/// The retired ranges, oldest first, and their bytes.
///
/// Why a range is retired and not given back at once: when the last hold goes, no code of the
/// image can run (`holds`). An address of the image can still be kept by a defect of the host.
/// While the range is retired, such an address faults. Given back, the address can belong to another
/// image or to other memory of the process, and a use of it runs or reads that. The bound
/// keeps the ranges of the last images that went: a stale address faults until the images
/// unmapped after its own take [`RETIRED`] bytes. Without a bound the retired ranges fill the
/// address space that an image can use: on Windows, the window in reach of the runtime library.
struct Retired {
    spaces: VecDeque<Space>,
    bytes: usize,
}

static RETIRED_RANGES: Mutex<Retired> = Mutex::new(Retired { spaces: VecDeque::new(), bytes: 0 });

/// The range of an unmapped image: no access, and kept until the ranges after it hold more than
/// the bound; then the oldest go back to the system.
fn retire(mut space: Space) {
    space.retire();
    let mut r = RETIRED_RANGES.lock();
    r.bytes += space.bytes();
    r.spaces.push_back(space);
    while r.bytes > RETIRED {
        let Some(mut oldest) = r.spaces.pop_front() else { break };
        r.bytes -= oldest.bytes();
        oldest.release();
    }
}

/// The refusal of an image whose thread-locals, `size` bytes with alignment `align`, have no
/// place in the arena of `arena` bytes (`places`): the same text on every system.
pub(crate) fn no_place(size: usize, align: usize, arena: usize) -> String {
    format!("the thread-local arena ({arena} bytes) has no room for the node's {size} bytes with alignment {align}")
}

/// The images that are mapped now: a whole image counts until it is unmapped.
static MAPPED: AtomicUsize = AtomicUsize::new(0);

/// The refusal of a load that finds no room in reach for its image: the same text on every
/// system where a place can be out of reach.
pub(crate) fn no_room(bytes: usize) -> String {
    format!("no room in reach for an image of {bytes} bytes: {} images are mapped, {} bytes of ranges are retired", MAPPED.load(Ordering::Relaxed), RETIRED_RANGES.lock().bytes)
}

/// A link's refusal, with a name of the runtime that the system's place for the image does not
/// reach answered as [`no_room`] for its `bytes`: one text on every system, whether the loader
/// chose the place (Windows) or the system did (Linux past its hints, macOS).
pub(crate) fn reached(why: String, bytes: usize) -> String {
    if why.contains(crate::objload::plan::UNREACHED) { no_room(bytes) } else { why }
}

/// What an image has of the system: its memory, its unwind tables, its thread-local place.
struct Mapping {
    space: ManuallyDrop<Space>,
    unwind: Unwind,
    /// The storage of the image's own thread-locals, when it declares some.
    tls: Option<Place>,
}

/// The image goes: its thread-local place first (a thread made later copies no template of
/// it), then its unwind tables and its memory.
impl Drop for Mapping {
    fn drop(&mut self) {
        self.tls = None;
        MAPPED.fetch_sub(1, Ordering::Relaxed);
        self.unwind.remove();
        // SAFETY: taken once, here, and not used after.
        retire(unsafe { ManuallyDrop::take(&mut self.space) });
    }
}

// SAFETY: the image is immutable after `load`; what runs in it is the caller's contract.
unsafe impl Send for Image {}
unsafe impl Sync for Image {}

impl Image {
    /// Map and link `plan`, the objects of one crate that the capability gate has read
    /// (`caps::load`), against `rt`.
    pub(crate) fn load(plan: Plan, rt: &Runtime) -> Result<Image, String> {
        let here = here();
        if plan.arch != here {
            return Err(format!("the objects are for {:?}, this process is {here:?}", plan.arch));
        }
        let space = Space::map(rt, plan.text, plan.size())?;
        // From here a failure drops `image`, which gives the memory back.
        let mapping = ManuallyDrop::new(Mapping { space: ManuallyDrop::new(space), unwind: Unwind::default(), tls: None });
        let mut image = Image { mapping, exports: HashMap::new(), stats: Stats::default(), held: None, whole: false };
        let m = &mut *image.mapping;
        let (linked, place) = os::link(&plan, &mut m.space, rt).map_err(|why| reached(why, plan.size()))?;
        m.tls = place;
        image.exports = linked.exports;
        image.stats = linked.stats;
        if image.stats.no_dwarf > 0 {
            return Err(format!("{} function(s) have no unwind information this loader can register: a panic through one could not be caught", image.stats.no_dwarf));
        }
        m.space.seal(plan.text, plan.ro)?;
        if let Some(place) = &mut m.tls {
            place.publish();
        }
        m.unwind = Unwind::register(&m.space, linked.tables)?;
        MAPPED.fetch_add(1, Ordering::Relaxed);
        if image.stats.pinned.is_some() {
            // Code of this node can run that no hold counts: the image stays, and its storage.
            if let Some(place) = &mut m.tls {
                place.keep();
            }
        } else {
            image.held = Held::add(rt, m.space.range());
        }
        image.whole = true;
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
        if let Some(p) = &self.mapping.tls {
            p.enter();
        }
    }

    pub fn stats(&self) -> &Stats {
        &self.stats
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        let m = &mut *self.mapping;
        if !self.whole {
            m.tls = None;
            m.unwind.remove();
            m.space.release();
            return;
        }
        if self.stats.pinned.is_some() {
            m.unwind.leak();
            return;
        }
        // SAFETY: taken once, here, and not used after.
        let mapping = unsafe { ManuallyDrop::take(&mut self.mapping) };
        match self.held.take() {
            Some(held) => held.drop_with(Box::new(mapping)),
            None => drop(mapping),
        }
    }
}
