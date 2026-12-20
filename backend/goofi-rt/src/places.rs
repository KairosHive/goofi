//! The places of an arena of thread-local room, and the one rule to give a place again. This
//! file is a module of the runtime library (Windows: the arena in the library's block,
//! `os::arena`) and of the loader in `goofi_build` (Linux: the arena in the host's own
//! thread-local block; macOS: a block for each thread behind one key). The size of the arena,
//! the room in front of a place and the largest alignment are the same on every system, so the
//! same images fit on each; an image that does not fit is refused with the same text. The
//! loader has no slower form of its own to give past the arena: on Windows a node's
//! thread-local access is an inline sequence (the TEB's array of blocks, indexed by
//! `_tls_index`), with no call that a loader could point at memory of its own.
//!
//! Each thread has its own copy of the arena. A place is a generation word and then the room of
//! one image's thread-locals. A thread's copy of a place is ready for an image when its word is
//! the image's generation; else the thread fills it from the image's template first.
//!
//! The rule:
//! - Every image takes a new generation, and none is used twice.
//! - A place goes back when its image goes: the loader dropped it and no code of the image can
//!   run any more (`holds`: no thread it started runs, and every destructor of its values ran).
//! - A place is given again whole, at its own offset, to an image whose template fits its room.
//!   Free places side by side join into one, the fewest that hold the image, and the last one
//!   grows into the room no image used yet; a place is never split and never starts later.
//!   So the offset of a generation word is never an offset where an image had data, and what
//!   a thread still holds of an image that is gone never reads as a generation.

/// Bytes of the arena in each thread.
pub(crate) const ARENA: usize = 16 * 1024;
/// Bytes in front of each place: its generation word.
const HEAD: usize = 8;
/// The largest alignment a place gets.
pub(crate) const ALIGN: usize = 16;

struct Slot {
    /// Where the room starts in the arena; the generation word is in front of it.
    at: usize,
    room: usize,
    free: bool,
}

/// The places of one arena, in the order of their offsets.
pub(crate) struct Places {
    slots: Vec<Slot>,
    generations: u64,
}

impl Places {
    pub(crate) const fn new() -> Places {
        Places { slots: Vec::new(), generations: 0 }
    }

    /// A place for `size` bytes aligned to `align`, a power of two: its offset and its
    /// generation, which counts from 1. None: no place has the room, or `align` is above
    /// [`ALIGN`].
    pub(crate) fn take(&mut self, size: usize, align: usize) -> Option<(usize, u64)> {
        if align > ALIGN {
            return None;
        }
        self.fit(size, align.max(HEAD), HEAD, ARENA)
    }

    fn fit(&mut self, size: usize, align: usize, head: usize, arena: usize) -> Option<(usize, u64)> {
        let fits = |s: &Slot| s.free && s.at.is_multiple_of(align);
        // A free place of about the size, the smallest; else room at the end; else the smallest
        // free place; else free places side by side, joined.
        let best = |slots: &[Slot], most: usize| slots.iter().enumerate().filter(|(_, s)| fits(s) && s.room >= size && s.room <= most).min_by_key(|(_, s)| s.room).map(|(i, _)| i);
        let end = self.slots.last().map_or(0, |s| s.at + s.room);
        let i = if let Some(i) = best(&self.slots, 2 * size + 64) {
            i
        } else if let Some(i) = self.last_free(align).filter(|&i| self.slots[i].at + size <= arena) {
            // The fewest places of the free run at the end that hold `size`; the whole run, grown
            // into the room no image used yet, when they all do not.
            let to = (i + 1..=self.slots.len()).find(|&to| self.slots[to - 1].at + self.slots[to - 1].room - self.slots[i].at >= size).unwrap_or(self.slots.len());
            self.join(i, to);
            self.slots[i].room = self.slots[i].room.max(size);
            i
        } else if (end + head).next_multiple_of(align) + size <= arena {
            self.slots.push(Slot { at: (end + head).next_multiple_of(align), room: size, free: true });
            self.slots.len() - 1
        } else if let Some(i) = best(&self.slots, usize::MAX) {
            i
        } else {
            let (i, to) = (0..self.slots.len()).filter(|&i| fits(&self.slots[i])).find_map(|i| {
                let run = self.slots[i..].iter().take_while(|s| s.free).count();
                (i + 1..=i + run).find(|&to| self.slots[to - 1].at + self.slots[to - 1].room - self.slots[i].at >= size).map(|to| (i, to))
            })?;
            self.join(i, to);
            i
        };
        self.slots[i].free = false;
        self.generations += 1;
        Some((self.slots[i].at, self.generations))
    }

    /// The first place of the free places at the end, when it has the alignment.
    fn last_free(&self, align: usize) -> Option<usize> {
        let run = self.slots.iter().rev().take_while(|s| s.free).count();
        Some(self.slots.len() - run).filter(|&i| run > 0 && self.slots[i].at.is_multiple_of(align))
    }

    /// Make places `i` up to `to` one place, at the offset of the first.
    fn join(&mut self, i: usize, to: usize) {
        self.slots[i].room = self.slots[to - 1].at + self.slots[to - 1].room - self.slots[i].at;
        self.slots.drain(i + 1..to);
    }

    /// The image of the place at `at` is gone, and no code of it can run.
    pub(crate) fn give(&mut self, at: usize) {
        if let Some(s) = self.slots.iter_mut().find(|s| s.at == at) {
            s.free = true;
        }
    }
}
