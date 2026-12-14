//! One image and one load, on every system: check the processor, map, link, seal, register the
//! unwind tables. The system's part of each step is in `crate::os`.

use crate::holds::Held;
use crate::os::{self, Place, Runtime, Space, Unwind};
use crate::plan::Plan;
use crate::{Arch, Stats};
use std::collections::{HashMap, VecDeque};
use std::mem::ManuallyDrop;
use std::sync::Mutex;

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
    /// Keep the image mapped while the runtime holds it (`holds`). False is the broken variant
    /// of the hold fixtures: the image goes at its drop, whatever of it can still run.
    pub holds: bool,
}

impl Default for Options<'_> {
    fn default() -> Self {
        Options { unwind: true, memfd: false, far: false, libraries: None, holds: true }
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

/// One crate's objects, linked and mapped. Dropping it takes the memory away when no code of
/// it can run any more (`holds`), unless it is pinned.
pub struct Image {
    mapping: ManuallyDrop<Mapping>,
    exports: HashMap<String, u64>,
    stats: Stats,
    /// The runtime's record of the image, which counts its holds.
    held: Option<Held>,
    holds: bool,
    /// False until the load is whole: a failed load gives its memory back.
    whole: bool,
}

/// The bytes of address space that the ranges of unmapped images keep, at the most: the same
/// number on every system.
pub const RETIRED: usize = 256 << 20;

/// The retired ranges, oldest first, and their bytes.
///
/// Why a range is retired and not given back at once: when the last hold goes, no code of the
/// image can run (`holds`). An address of the image can still be kept by a defect of the host,
/// or by a system library that the node gave a callback under the `system` grant. While the
/// range is retired, such an address faults. Given back, the address can belong to another
/// image or to other memory of the process, and a use of it runs or reads that. The bound
/// keeps the ranges of the last images that went: a stale address faults until the images
/// unmapped after its own take [`RETIRED`] bytes. Without a bound the retired ranges fill the
/// address space that an image can use: on Windows, the window in reach of the runtime library.
struct Retired {
    spaces: VecDeque<Space>,
    bytes: usize,
    bound: usize,
}

static RETIRED_RANGES: Mutex<Retired> = Mutex::new(Retired { spaces: VecDeque::new(), bytes: 0, bound: RETIRED });

fn retired_ranges() -> std::sync::MutexGuard<'static, Retired> {
    RETIRED_RANGES.lock().unwrap_or_else(|e| e.into_inner())
}

/// The range of an unmapped image: no access, and kept until the ranges after it hold more than
/// the bound; then the oldest go back to the system.
fn retire(mut space: Space) {
    space.retire();
    let mut r = retired_ranges();
    r.bytes += space.bytes();
    r.spaces.push_back(space);
    while r.bytes > r.bound {
        let Some(mut oldest) = r.spaces.pop_front() else { break };
        r.bytes -= oldest.bytes();
        oldest.release();
    }
}

/// Set the bound of the retired ranges in bytes (`usize::MAX`: keep every range, the rule
/// before round 15 and the broken variant of its fixtures). Ranges past the new bound go now.
pub fn set_retired_bound(bound: usize) {
    let mut r = retired_ranges();
    r.bound = bound;
    while r.bytes > r.bound {
        let Some(mut oldest) = r.spaces.pop_front() else { break };
        r.bytes -= oldest.bytes();
        oldest.release();
    }
}

/// An image whose thread-locals, `size` bytes with alignment `align`, have no place in the arena
/// of `arena` bytes (`places`, a file of this loader). The refusal's text is the same on every
/// system; [`NoPlace::read`] reads it back, so a host knows this refusal from every other one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct NoPlace {
    pub size: usize,
    pub align: usize,
    pub arena: usize,
}

const NO_PLACE: [&str; 4] = ["the thread-local arena (", " bytes) has no room for the node's ", " bytes with alignment ", "; compile the node with `-Z tls-model=emulated`"];

impl std::fmt::Display for NoPlace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}{}{}{}{}{}{}", NO_PLACE[0], self.arena, NO_PLACE[1], self.size, NO_PLACE[2], self.align, NO_PLACE[3])
    }
}

impl NoPlace {
    /// The refusal of a load when it is this one.
    pub fn read(why: &str) -> Option<NoPlace> {
        let rest = why.strip_prefix(NO_PLACE[0])?.strip_suffix(NO_PLACE[3])?;
        let (arena, rest) = rest.split_once(NO_PLACE[1])?;
        let (size, align) = rest.split_once(NO_PLACE[2])?;
        Some(NoPlace { size: size.parse().ok()?, align: align.parse().ok()?, arena: arena.parse().ok()? })
    }
}

pub(crate) fn no_place(size: usize, align: usize, arena: usize) -> String {
    NoPlace { size, align, arena }.to_string()
}

/// The host's answer to a full arena, the same on every system: `load` the node as it was
/// built; when the arena has no place for it, `emulated` builds the node again with the call
/// model of thread-locals (`-Z tls-model=emulated`: each access is a call to the runtime
/// library, and no place is taken), and `load` loads that. The answer: what `load` gave, and
/// why the node uses the call model when it does. The next build of the node starts again from
/// its own model, so it goes back to the arena once the arena has room.
pub fn load_or_call_model<T, L, E>(native: &[&[u8]], mut load: L, emulated: E) -> Result<(T, Option<String>), String>
where
    L: FnMut(&[&[u8]]) -> Result<T, String>,
    E: FnOnce(&NoPlace) -> Result<Vec<Vec<u8>>, String>,
{
    let why = match load(native) {
        Ok(loaded) => return Ok((loaded, None)),
        Err(why) => why,
    };
    let Some(full) = NoPlace::read(&why) else { return Err(why) };
    let objects = emulated(&full).map_err(|e| format!("{full}; the build with the call model failed: {e}"))?;
    let slices: Vec<&[u8]> = objects.iter().map(|o| &**o).collect();
    let loaded = load(&slices)?;
    Ok((loaded, Some(format!("the node uses the call model of thread-locals: the thread-local arena ({} bytes) has no room for its {} bytes with alignment {}", full.arena, full.size, full.align))))
}

/// The refusal of a load that finds no room in reach for its image: the same text on every
/// system where a place can be out of reach.
pub(crate) fn no_room(bytes: usize) -> String {
    format!("no room in reach for an image of {bytes} bytes: {} images are mapped, {} bytes of ranges are retired", crate::trace::images(), retired().1)
}

/// A link's refusal, with a name of the runtime that the system's place for the image does not
/// reach answered as [`no_room`] for its `bytes`: one text on every system, whether the loader
/// chose the place (Windows) or the system did (Linux past its hints, macOS).
pub(crate) fn reached(why: String, bytes: usize) -> String {
    if why.contains(crate::plan::UNREACHED) { no_room(bytes) } else { why }
}

/// The retired ranges now: how many, and their bytes.
pub fn retired() -> (usize, usize) {
    let r = retired_ranges();
    (r.spaces.len(), r.bytes)
}

/// What an image has of the system: its memory, its unwind tables, its thread-local place.
struct Mapping {
    space: ManuallyDrop<Space>,
    unwind: Unwind,
    /// The storage of the image's own thread-locals, when it declares some.
    tls: Option<Place>,
}

/// The image goes: its thread-local place first (a thread made later copies no template of
/// it), then its names of frames, its unwind tables and its memory.
impl Drop for Mapping {
    fn drop(&mut self) {
        self.tls = None;
        crate::trace::unregister(self.space.range().0);
        self.unwind.remove();
        // SAFETY: taken once, here, and not used after.
        retire(unsafe { ManuallyDrop::take(&mut self.space) });
    }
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
        let mapping = ManuallyDrop::new(Mapping { space: ManuallyDrop::new(space), unwind: Unwind::default(), tls: None });
        let mut image = Image { mapping, exports: HashMap::new(), stats: Stats::default(), held: None, holds: options.holds, whole: false };
        let m = &mut *image.mapping;
        let (linked, place) = os::link(&plan, &mut m.space, rt, options.libraries).map_err(|why| reached(why, plan.size()))?;
        crate::profile::lap("relocate");
        m.tls = place;
        image.exports = linked.exports;
        image.stats = linked.stats;
        if options.unwind && image.stats.no_dwarf > 0 {
            return Err(format!("{} function(s) have no unwind information this loader can register: a panic through one could not be caught", image.stats.no_dwarf));
        }
        m.space.seal(plan.text, plan.ro, options.memfd)?;
        if let Some(place) = &mut m.tls {
            place.publish(&m.space, &plan);
        }
        if options.unwind {
            m.unwind = Unwind::register(&m.space, linked.tables)?;
        }
        let (base, len) = m.space.range();
        crate::trace::register(base, len, linked.functions);
        if image.stats.pinned.is_some() {
            // Code of this node can run that no hold counts: the image stays, and its storage.
            if let Some(place) = &mut m.tls {
                place.keep();
            }
        } else {
            image.held = Held::add(rt, (base, len), m.space.data());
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
        if let Some(p) = &self.mapping.tls {
            p.enter();
        }
    }

    /// Has the image thread-locals of its own: then they have a place in the arena
    /// (`crate::places`), on every system.
    pub fn tls_static(&self) -> bool {
        self.mapping.tls.is_some()
    }

    pub fn stats(&self) -> &Stats {
        &self.stats
    }

    /// The mapping (on macOS the code mapping): where it starts and how long it is.
    pub fn range(&self) -> (usize, usize) {
        self.mapping.space.range()
    }

    /// The writable data: where it starts and how long it is (macOS: a mapping of its own; the
    /// other systems: the one mapping).
    pub fn data(&self) -> (usize, usize) {
        self.mapping.space.data()
    }

    /// How many `catch` continuation addresses the objects name, and the error code of Windows
    /// if it did not take them.
    pub fn eh_targets(&self) -> (usize, Option<u32>) {
        self.mapping.unwind.eh_targets()
    }

    /// The `catch` continuation addresses themselves, for a registration by another process.
    pub fn eh_addresses(&self) -> &[u64] {
        self.mapping.unwind.eh_addresses()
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
            Some(held) if self.holds => held.drop_with(Box::new(mapping)),
            _ => drop(mapping),
        }
    }
}
