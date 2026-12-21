//! One image and one load, on every system: check the processor, map, link, seal, register the
//! unwind tables. The system's part of each step is in `os`.
use crate::objload::os::{self, Runtime, Space};
use crate::objload::plan::Plan;
use crate::objload::Arch;
use std::collections::HashMap;

/// What a link gives the system's unwinder: each system reads the form its unwinder takes.
#[derive(Default)]
pub struct Tables {
    /// The offset in the image of each section of call frame records, each followed by a zero
    /// word (libgcc registers a section).
    pub eh_frames: Vec<usize>,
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
    /// Mach-O: functions that have compact unwind info and no FDE this loader can write.
    pub no_dwarf: usize,
}

/// The processor of this process.
pub(crate) fn here() -> Arch {
    if cfg!(target_arch = "aarch64") {
        Arch::Aarch64
    } else {
        Arch::X86_64
    }
}

/// One crate's objects, linked and mapped for the life of the process: goofi keeps every image
/// it loads, so nothing takes one away.
pub struct Image {
    exports: HashMap<String, u64>,
}

/// The refusal of a load that finds no room in reach for its image: the same text on every
/// system where a place can be out of reach.
pub(crate) fn no_room(bytes: usize) -> String {
    format!("no room in reach of the runtime library for an image of {bytes} bytes")
}

impl Image {
    /// Map and link `plan`, the objects of one crate, against `rt`. A load that fails gives
    /// its memory back.
    pub(crate) fn load(plan: Plan, rt: &Runtime) -> Result<Image, String> {
        let here = here();
        if plan.arch != here {
            return Err(format!("the objects are for {:?}, this process is {here:?}", plan.arch));
        }
        let mut space = Space::map(rt, plan.text, plan.size())?;
        let linked = (|| {
            // A name of the runtime that the place does not reach is a fact of the place.
            let linked = os::link(&plan, &mut space, rt).map_err(|why| if why.contains(crate::objload::plan::UNREACHED) { no_room(plan.size()) } else { why })?;
            if linked.no_dwarf > 0 {
                return Err(format!("{} function(s) have no unwind information this loader can register: a panic through one could not be caught", linked.no_dwarf));
            }
            space.seal(plan.text, plan.ro)?;
            os::register(&space, linked.tables)?;
            Ok(linked.exports)
        })();
        match linked {
            Ok(exports) => Ok(Image { exports }),
            Err(why) => {
                space.release();
                Err(why)
            }
        }
    }

    /// The address of a global symbol the image defines.
    pub fn symbol(&self, name: &str) -> Option<*const u8> {
        self.exports.get(name).map(|a| *a as *const u8)
    }
}
