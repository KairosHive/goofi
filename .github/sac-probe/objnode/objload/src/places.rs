//! The places of an arena of thread-local room, and the one rule to give a place again. This
//! file is a module of the loader (Linux: the arena in the host's own thread-local block,
//! `os::linux::tls::arena`; macOS: a block for each thread behind one key, `os::macos::tls`)
//! and of the runtime library (Windows: the arena in the library's block,
//! `probe_rt::os::arena`). The size of the arena, the room in front of a place and the largest
//! alignment are the same on every system, so the same images fit on each; an image that does
//! not fit is refused with the same text (`objload::image::NoPlace`), and the host answers it
//! with the call model of thread-locals (`image::load_or_call_model`). The loader has no slower
//! form of its own to give past the arena: on Windows a node's thread-local access is an inline
//! sequence (the TEB's array of blocks, indexed by `_tls_index`), with no call that a loader
//! could point at memory of its own.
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

#[cfg(test)]
mod tests {
    use super::{Places, ARENA};

    /// The first fit between the places taken, which splits free room: what the runtime
    /// library of Windows did before the rule. `taken` holds (offset, size).
    fn first_fit(taken: &mut Vec<(usize, usize)>, size: usize, head: usize) -> Option<usize> {
        taken.sort();
        let mut start = head.next_multiple_of(16);
        for t in taken.iter() {
            if start + size <= t.0 - head {
                break;
            }
            start = (t.0 + t.1 + head).next_multiple_of(16);
        }
        (start + size <= ARENA).then(|| {
            taken.push((start, size));
            start
        })
    }

    /// Images come and go in an order that `seed` chooses. Answers the first place given whose
    /// generation word lies where an image had data, as text; None when no place does. Checks
    /// on the way that no two live places share a byte and that every generation is new.
    fn run(seed: u64, head: usize, rule: bool) -> Option<String> {
        let (mut places, mut taken) = (Places::new(), Vec::<(usize, usize)>::new());
        let mut live: Vec<(usize, usize)> = Vec::new();
        let mut was_data = vec![false; ARENA];
        let (mut state, mut last) = (seed, 0);
        let mut next = move || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (state >> 33) as usize
        };
        for step in 0..4000 {
            if !live.is_empty() && next() % 5 < 2 {
                let (at, _) = live.swap_remove(next() % live.len());
                places.give(at);
                taken.retain(|t| t.0 != at);
                continue;
            }
            let size = [8, 16, 24, 40, 64, 100, 200, 520][next() % 8];
            let align = [8, 16][next() % 2];
            let at = if rule {
                let Some((at, generation)) = places.fit(size, align, head, ARENA) else { continue };
                assert!(generation > last, "seed {seed}, step {step}: generation {generation} after {last}");
                last = generation;
                at
            } else {
                let Some(at) = first_fit(&mut taken, size, head) else { continue };
                at
            };
            assert!(at >= head && at.is_multiple_of(align) && at + size <= ARENA, "seed {seed}, step {step}: place {at}+{size}");
            for &(other, len) in &live {
                assert!(at + size <= other - head || other + len <= at - head, "seed {seed}, step {step}: place {at}+{size} shares bytes with {other}+{len}");
            }
            if was_data[at - 8..at].contains(&true) {
                return Some(format!("seed {seed}, step {step}: the generation word of the place at {at} lies where an image had data"));
            }
            was_data[at..at + size].fill(true);
            live.push((at, size));
        }
        None
    }

    /// The rule: no generation word where an image had data, with the room in front of a place
    /// of every system. The broken variant, a first fit that splits free room, puts one there.
    #[test]
    fn a_generation_word_is_never_where_data_was() {
        for seed in 1..=5 {
            assert_eq!(run(seed, super::HEAD, true), None);
            assert!(run(seed, super::HEAD, false).is_some(), "seed {seed}: the first fit gave no such place");
        }
    }

    /// A place comes back: an image that is loaded and dropped again and again always finds
    /// one, also when it grows, and beside places that stay.
    #[test]
    fn a_place_is_given_again() {
        let mut places = Places::new();
        let stays = places.take(64, 8).unwrap();
        let mut seen = std::collections::HashSet::new();
        for round in 0..100_000 {
            let (at, generation) = places.take(40 + round / 500, 8).expect("a place");
            assert!(at != stays.0 && seen.insert(generation));
            places.give(at);
        }
        // Places that stay fill the arena: the limit is their sum.
        let mut count = 0;
        while places.take(8, 8).is_some() {
            count += 1;
        }
        assert!(count > 900, "{count}");
    }

    /// r16/L: the row `FITS` of the probe, as places: 170 images of 88 bytes stay and go, then
    /// images of 320 bytes stay (macOS: the GPU bundle). A free run at the end gives the fewest
    /// of its places that hold an image, so 42 stay (the 88-byte places joined four at a time);
    /// the broken variant joined the whole run into one place, and 1 stayed.
    #[test]
    fn a_free_run_gives_the_fewest_places() {
        let mut places = Places::new();
        let small: Vec<usize> = (0..170).map(|_| places.take(88, 8).expect("170 fit").0).collect();
        assert!(places.take(88, 8).is_none());
        for at in small {
            places.give(at);
        }
        let mut count = 0;
        while places.take(320, 8).is_some() {
            count += 1;
        }
        assert_eq!(count, 42);
        // Linux: the GPU bundle's 48 bytes take one 88-byte place each, and one more fits at the
        // end: 171, as the row reads there.
        let mut linux = Places::new();
        let small: Vec<usize> = (0..170).map(|_| linux.take(88, 8).expect("170 fit").0).collect();
        for at in small {
            linux.give(at);
        }
        let mut count = 0;
        while linux.take(48, 8).is_some() {
            count += 1;
        }
        assert_eq!(count, 171);
        // In an arena no image used: 49.
        let mut fresh = Places::new();
        let mut count = 0;
        while fresh.take(320, 8).is_some() {
            count += 1;
        }
        assert_eq!(count, 49);
    }
}
