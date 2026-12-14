//! The one pipeline from the objects of a crate to the bytes of its image, for every format:
//! bind the names ([`Plan::new`]: one duplicate rule), keep what the entries reach (one reach
//! graph), lay the kept sections out (one layout), and apply the relocations for an address
//! ([`Plan::write`]: one loop, one patch for each fix).
//!
//! `Plan` is plain byte work and builds on every system: a test links the objects of any
//! format and processor against made-up addresses. Memory, page protection and the unwinder's
//! registry are the system's part (`crate::os`).
//!
//! One image is one crate: the objects of its codegen units, linked together, in three zones:
//! text (with the far jumps), read-only data (with the unwind tables, the thread-local template,
//! the pointer slots and the thread-local descriptors), writable data.

use std::collections::HashMap;

use crate::frames::{self, Record};
use crate::image::{Linked, Tables};
use crate::link::{Block, Host, Var};
use crate::model::{self, Def, Fix, Format, Kind, Object, Own, Reloc, Section, Symbol, Target, FUNC, GLOBAL, HIDDEN, KEEP, NAMELESS, NO, PART, REPEAT, RETAIN, SELECTORS, WEAK};
use crate::reach::{Graph, Via};
use crate::{a64, up, Arch, Buf, Map, Stats};

/// One far jump: on x86-64 `jmp *2(%rip); ud2; .quad target`, on AArch64 `ldr x16, #8; br
/// x16; .quad target`. A call out of reach, or an unwind handler of the runtime, goes through
/// one.
const STUB: usize = 16;

/// The words of a refusal of a name of the runtime that the image's place does not reach: a
/// fact of where the system put the image, not of its objects. `image::load_plan` answers it
/// with the one refusal of no room in reach (`image::no_room`), on every system.
pub(crate) const UNREACHED: &str = "of the runtime is out of reach of the image";
/// The prefix of an emulated-TLS control record (`-Z tls-model=emulated`).
pub const EMUTLS: &str = "__emutls_v.";
/// A control record the image makes for a runtime thread-local an emulated-TLS object names:
/// size 0, align 0 (the mark no compiled record has), slot 0, and the runtime's handle of the
/// variable: its descriptor, or a pointer to the three words after it (the bridge function,
/// the module, the offset).
const BRIDGE: usize = 56;
/// The runtime function a bridge calls with the pair of the variable.
pub const BRIDGE_FN: &str = "goofi_rt_tls_bridge";
/// The module word of a pair whose offset is from the thread pointer (see `tls::STATIC`).
pub const TLS_STATIC: u64 = 1 << 62;
/// The function a thread-local access of ELF calls; the host answers it (`Host::tls_entry`).
const TLS_ENTRY: &str = "__tls_get_addr";
/// One thread-local descriptor of a `Vars` section: thunk, key, offset.
const VAR: usize = 24;

/// What a symbol a relocation names is, once the objects are seen together.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Bound {
    Unset,
    /// In section `.1` of object `.0`, at offset `.2`.
    Here(u32, u32, u64),
    /// Outside the image: an index into the names to resolve.
    Outside(u32),
    /// A pointer slot of the image, by its number: the address of what the slot points at is
    /// not the symbol's.
    Cell(u32),
    Own(Own),
    Absolute,
}

impl Bound {
    /// What a name is whose definition is `def` of object `o`.
    fn of(o: usize, def: Def) -> Bound {
        match def {
            Def::At(section, at) => Bound::Here(o as u32, section, at),
            _ => Bound::Absolute,
        }
    }
}

struct Outside<'a> {
    /// As the objects spell it.
    name: &'a str,
    /// Every reference to it is weak: it may be absent, and is then null.
    weak: bool,
}

/// The thread-local template of the image: where it is in the image, the size of a thread's
/// block, its alignment. Size 0: the objects declare no thread-local data.
#[derive(Clone, Copy, Debug, Default)]
pub struct Template {
    pub at: usize,
    pub size: usize,
    pub align: usize,
}

/// Give `key` the next number of `map`, once.
fn add<K: std::hash::Hash + Eq>(map: &mut Map<K, usize>, key: K) -> usize {
    let n = map.len();
    *map.entry(key).or_insert(n)
}

/// One function table entry, relative to the image base: x86-64 begin, end, unwind info (12
/// bytes); ARM64 begin and unwind info or packed unwind data (8 bytes).
fn table_entry(arch: Arch) -> usize {
    match arch {
        Arch::X86_64 => 12,
        Arch::Aarch64 => 8,
    }
}

/// The objects with every name bound and every kept section placed: what the image needs
/// before memory exists.
pub struct Plan<'a> {
    pub format: Format,
    pub arch: Arch,
    objects: Vec<Object<'a>>,
    /// The number of each object's section 0 among all sections.
    first: Vec<usize>,
    /// Every kept section, as (object, section), in the objects' order.
    kept: Vec<(u32, u32)>,
    /// The relocations of the kept sections in one list, and each section's part of it
    /// (start, count) by its number.
    relocs: Vec<Reloc>,
    spans: Vec<(u32, u32)>,
    /// Every global definition, name to (object, symbol): the first one, which is the copy a
    /// linker keeps of a definition that may repeat.
    globals: Map<&'a str, (u32, u32)>,
    /// What each symbol a kept relocation names is, by object and symbol.
    /// What each name that no object defines is, in the order the relocations bind them
    /// (`Symbol::note` holds the place).
    bound: Vec<Bound>,
    outside: Vec<Outside<'a>>,
    /// The pointer slots: of a symbol's address, or (`true`) of its thread-local descriptor's.
    got: Map<(Bound, bool), usize>,
    /// ELF: a thread-local's descriptor: on x86-64 the pair `__tls_get_addr` takes (16 bytes),
    /// on AArch64 a TLS descriptor and its pair (32 bytes).
    pairs: Map<Bound, usize>,
    /// The outside names a far jump may be needed for.
    far: Map<u32, usize>,
    /// Each runtime thread-local an emulated-TLS object names, by its outside index.
    bridges: Map<u32, usize>,
    /// The kept records of each split call frame section of an object with an address space,
    /// by section number.
    moved: Vec<(usize, Vec<Moved>)>,
    local_dynamic: bool,
    pub text: usize,
    pub ro: usize,
    pub rw: usize,
    stubs_at: usize,
    /// The joined function table: its offset and its entries.
    table: (usize, usize),
    tls: Template,
    /// The cell of the block's TLS index, when an object names it.
    index_at: Option<usize>,
    got_at: usize,
    pairs_at: usize,
    ld_at: usize,
    bridges_at: usize,
    /// Loadable sections that no entry reaches, left out.
    dropped: usize,
}

/// The definition the plan noted for the name of `s`: its object and what it is.
fn noted(objects: &[Object], s: &Symbol) -> Option<(usize, Def)> {
    let (o2, i2) = s.note.get();
    (o2 != 0 && o2 != NO).then(|| (o2 as usize - 1, objects[o2 as usize - 1].symbols[i2 as usize].def()))
}

/// The first definition among the objects of the name of `s`, a global or undefined symbol: its
/// object and what it is. The name is looked up once; the symbol keeps the answer.
fn definer(objects: &[Object], globals: &Map<&str, (u32, u32)>, s: &Symbol) -> Option<(usize, Def)> {
    if s.note.get().0 == 0 {
        s.note.set(globals.get(s.name).map_or((NO, 0), |&(o2, i2)| (o2 + 1, i2)));
    }
    noted(objects, s)
}

/// The section that defines what symbol `sym` of object `o` names, if the image holds it: its
/// own for a local, the first definition for a global, the name in an import cell, and for a
/// name nothing defines its fallback.
fn home(objects: &[Object], first: &[usize], globals: &Map<&str, (u32, u32)>, o: usize, mut sym: usize) -> Option<usize> {
    for _ in 0..8 {
        let s = objects[o].symbols.get(sym)?;
        if let Some((o2, Def::At(section, _))) = noted(objects, s) {
            return Some(first[o2] + section as usize);
        }
        let format = objects[o].format;
        let named = |name: &str| globals.get(name).map(|&(o2, i2)| (o2 as usize, objects[o2 as usize].symbols[i2 as usize].def()));
        let (o2, def) = match s.def() {
            Def::At(..) if !s.is(GLOBAL) => (o, s.def()),
            Def::None => return None,
            Def::Absolute if !s.is(GLOBAL) => return None,
            _ => match definer(objects, globals, s).or_else(|| format.cell(s.name).and_then(named)) {
                Some(found) => found,
                None if s.alt != NO => {
                    sym = s.alt as usize;
                    continue;
                }
                None => return None,
            },
        };
        return match def {
            Def::At(section, _) => Some(first[o2] + section as usize),
            _ => None,
        };
    }
    None
}

/// A kept call frame record: its old start, its length, its new start.
type Moved = (usize, usize, usize);

/// A call frame section this loader splits: its number, its records, its relocations, and the
/// section of each record's function.
type Frames = (usize, Vec<Record>, Vec<Reloc>, Vec<Option<usize>>);

/// The reach graph of `objects` (see `crate::reach`), and what the mark and the write need of
/// the call frame sections.
struct Reach {
    graph: Graph,
    /// For each section: are its relocations plain edges, which the mark reads when it keeps
    /// the section (not a call frame section this loader splits).
    plain: Vec<bool>,
    frames: Vec<Frames>,
    /// The relocations read so far in one list, and each section's part of it (start, count).
    read: Vec<Reloc>,
    spans: Vec<(u32, u32)>,
}

/// The rules, the same for every format (a reader gives the facts):
/// - Roots: a section that defines an entry (a global name that is not hidden and that
///   `reach::entry` takes, at its first definition); a section or a symbol the object marks as
///   kept (`RETAIN`, `KEEP`, a name of `includes`); a section that names the runtime build tag.
/// - A relocation keeps its target. A member of a group follows its leader.
/// - A call frame section is no root and keeps nothing by itself. An FDE follows its function
///   (the target of the relocation at its function pointer, or the address the pointer holds
///   in an object with an address space); a kept function keeps what its FDE names (the LSDA)
///   and what the FDE's CIE names (the personality). A section whose records cannot be read
///   is kept whole. A compact unwind entry follows its function the same way.
///
/// `explain`: also record which section names each outside name (`why`), and read every
/// relocation as an edge now. Without it the edges of plain relocations are left to the mark,
/// which reads them only for a kept section.
fn graph(objects: &[Object], first: &[usize], globals: &Map<&str, (u32, u32)>, tagged: &[bool], explain: bool) -> Result<Reach, String> {
    let n = first.last().map_or(0, |f| f + objects.last().map_or(0, |o| o.sections.len()));
    let mut reach = Reach { graph: if explain { Graph::explaining(n) } else { Graph::new(n) }, plain: vec![true; n], frames: Vec::new(), read: Vec::new(), spans: vec![(0, 0); n] };
    let home = |o: usize, target: Target| match target {
        Target::Section(s) => Some(first[o] + s as usize),
        Target::Symbol(i) => home(objects, first, globals, o, i as usize),
    };
    // The relocation records of the sections the mark can keep.
    let mut most = 0;
    for (o, object) in objects.iter().enumerate() {
        let (base, format) = (first[o], object.format);
        // An outside name a relocation names: undefined here and in every object.
        let outside = |target: Target| -> Option<&str> {
            let Target::Symbol(i) = target else { return None };
            let s = &object.symbols[i as usize];
            (s.def() == Def::Undefined && !s.name.is_empty()).then(|| crate::caps::undecorate(s.name, format.system()))
        };
        for &(leader, member) in &object.groups {
            reach.graph.link(base + leader as usize, base + member as usize, Via::Group);
        }
        for (i, s) in object.symbols.iter().enumerate() {
            let Def::At(section, _) = s.def() else { continue };
            if s.is(GLOBAL) && !s.is(HIDDEN) && crate::reach::entry(format.c_name(s.name)) && globals.get(s.name) == Some(&(o as u32, i as u32)) {
                reach.graph.entry(base + section as usize);
            } else if s.is(KEEP) {
                reach.graph.root(base + section as usize);
            }
        }
        for name in &object.includes {
            if let Some(&(o2, i2)) = globals.get(name.as_str()) {
                if let Def::At(section, _) = objects[o2 as usize].symbols[i2 as usize].def() {
                    reach.graph.root(first[o2 as usize] + section as usize);
                }
            }
        }
        for (i, s) in object.sections.iter().enumerate().filter(|(_, s)| s.kind != Kind::Skip) {
            let g = base + i;
            most += s.rel.1;
            if s.flags & RETAIN != 0 {
                reach.graph.root(g);
            }
            let data = s.data.as_deref().unwrap_or(&[]);
            let records = match (s.kind == Kind::Frames).then(|| frames::records(data)) {
                Some(Ok(records)) => Some(records),
                // In an object with an address space the pointers of the records must be read.
                Some(Err(why)) if object.spaced() => return Err(why),
                Some(Err(_)) => {
                    reach.graph.root(g);
                    None
                }
                None => None,
            };
            let Some(records) = records else {
                // The plain relocations: read now to explain, or for the roots of an object
                // that names the build tag (a section that names it is a root).
                if explain || tagged[o] {
                    let start = reach.read.len();
                    object.relocs(i, &mut reach.read)?;
                    reach.spans[g] = (start as u32, (reach.read.len() - start) as u32);
                    for r in &reach.read[start..] {
                        match home(o, r.target) {
                            Some(t) if explain => reach.graph.edge(g, t),
                            Some(_) => {}
                            None => {
                                if let Some(name) = outside(r.target) {
                                    if crate::reach::loader_reads(name) {
                                        reach.graph.root(g);
                                    }
                                    reach.graph.ask(g, name);
                                }
                            }
                        }
                    }
                }
                continue;
            };
            // A call frame section: an FDE keeps nothing by itself; its function keeps what
            // the FDE and its CIE name.
            reach.plain[g] = false;
            let mut list = Vec::new();
            object.relocs(i, &mut list)?;
            let mut by: Vec<(u32, u32)> = list.iter().enumerate().filter(|(_, q)| q.fix != Fix::Minus).map(|(k, q)| (q.at, k as u32)).collect();
            by.sort_by_key(|q| q.0);
            // The target of the first relocation at an offset of the section.
            let named = |at: usize| by.get(by.partition_point(|q| (q.0 as usize) < at)).filter(|q| q.0 as usize == at).map(|q| list[q.1 as usize].target);
            // Where a pointer of a record points: its relocation's target, or in an object
            // with an address space the address it holds.
            let aim = |at: usize, wide: bool| match named(at) {
                Some(target) => home(o, target),
                None => object.locate((s.addr + at as u64).wrapping_add(frames::read(data, at, wide)? as u64)).map(|(t, _)| base + t),
            };
            let mut cies: Map<usize, frames::Cie> = Map::default();
            // The function of each FDE, and the LSDA its pointer holds with no relocation.
            let mut funcs = Vec::with_capacity(records.len());
            for rec in &records {
                let (Some(c), true) = (rec.cie, object.spaced()) else {
                    if object.spaced() {
                        cies.insert(rec.start, frames::cie(&data[rec.start..rec.start + rec.len])?);
                    }
                    funcs.push(rec.cie.and_then(|_| named(rec.start + 8)).and_then(|target| home(o, target)));
                    continue;
                };
                let (func, lsda) = frames::pointers(data, rec, &cies[&c]);
                let f = aim(func.0, func.1);
                if let (Some(f), Some((at, wide))) = (f, lsda.filter(|l| named(l.0).is_none())) {
                    if let Some(t) = aim(at, wide) {
                        reach.graph.link(f, t, Via::Unwind);
                    }
                }
                funcs.push(f);
            }
            for r in list.iter().filter(|r| r.fix != Fix::Minus) {
                let target = home(o, r.target);
                let name = if target.is_none() { outside(r.target) } else { None };
                if name.is_some_and(crate::reach::loader_reads) {
                    reach.graph.root(g);
                }
                let Some(k) = records.partition_point(|q| q.start <= r.at as usize).checked_sub(1).filter(|k| (r.at as usize) < records[*k].start + records[*k].len) else { continue };
                let mut keep = |f: usize| match (target, name) {
                    (Some(t), _) => reach.graph.link(f, t, Via::Unwind),
                    (None, Some(name)) => reach.graph.ask(f, name),
                    (None, None) => {}
                };
                match records[k].cie {
                    Some(_) if r.at as usize == records[k].start + 8 => {}
                    Some(_) => {
                        if let Some(f) = funcs[k] {
                            keep(f);
                        }
                    }
                    // A CIE's relocation (the personality): kept by every function whose FDE
                    // uses it.
                    None => {
                        for (q, f) in records.iter().zip(&funcs) {
                            if let (true, Some(f)) = (q.cie == Some(records[k].start), f) {
                                keep(*f);
                            }
                        }
                    }
                }
            }
            reach.frames.push((g, records, list, funcs));
        }
        // A compact unwind entry (32 bytes: function, length, encoding, personality, LSDA)
        // follows its function, which keeps the personality and the LSDA.
        if let Some(c) = object.compact {
            let mut list = Vec::new();
            object.relocs(c as usize, &mut list)?;
            for r in list.iter().filter(|r| r.at.is_multiple_of(32)) {
                let Some(f) = home(o, r.target) else { continue };
                for q in list.iter().filter(|q| q.at == r.at + 16 || q.at == r.at + 24) {
                    match (home(o, q.target), outside(q.target)) {
                        (Some(t), _) => reach.graph.link(f, t, Via::Unwind),
                        (None, Some(name)) => reach.graph.ask(f, name),
                        (None, None) => {}
                    }
                }
            }
        }
    }
    // Room for all of them in the one list now, when the system has it: a list that grows is
    // copied at each step, into memory the system hands out anew.
    let _ = reach.read.try_reserve(most.saturating_sub(reach.read.len()));
    Ok(reach)
}

/// The objects, the number of each one's section 0, the global definitions, and for each
/// object whether it names the runtime build tag.
type Parsed<'a> = (Vec<Object<'a>>, Vec<usize>, Map<&'a str, (u32, u32)>, Vec<bool>);

/// The one rule on code that runs with no call, for every format: the object is refused.
fn no_constructor(object: Object) -> Result<Object, String> {
    match object.runs {
        Some(s) => Err(format!("the object has section `{}`: code that runs at load or exit is refused", object.sections[s as usize].title())),
        None => Ok(object),
    }
}

/// The threads that read the objects `files`: 2 MiB of objects pay for a thread.
pub fn readers(files: &[&[u8]]) -> usize {
    crate::many::threads(files.len(), files.iter().map(|f| f.len()).sum(), 2 << 20)
}

/// Read the objects and bind the global names. The one duplicate rule: a name defined twice
/// is refused, as a linker refuses it (two crates that claim one symbol, or one crate given
/// twice), unless one of the two definitions may repeat; then the first is the one kept.
fn parse_all<'a>(files: &[&'a [u8]], threads: usize) -> Result<Parsed<'a>, String> {
    // Each object alone, so on more than one thread when the objects are many. Of two objects
    // that fail, the first in the order of the files is told.
    let read = crate::many::each(files.len(), threads, |i| model::read(files[i]).and_then(no_constructor));
    let objects = read.into_iter().collect::<Result<Vec<_>, _>>()?;
    crate::profile::lap("parse");
    let head = objects.first().ok_or("no object")?;
    if objects.iter().any(|o| o.arch != head.arch || o.format != head.format) {
        return Err("the objects are for two processors".into());
    }
    let format = head.format;
    let (mut first, mut n) = (Vec::with_capacity(objects.len()), 0);
    let mut globals: Map<&str, (u32, u32)> = Map::default();
    let mut tagged = vec![false; objects.len()];
    for (o, object) in objects.iter().enumerate() {
        first.push(n);
        n += object.sections.len();
        for (i, s) in object.symbols.iter().enumerate() {
            match s.def() {
                Def::Undefined => tagged[o] |= crate::reach::loader_reads(format.c_name(s.name)),
                Def::At(..) | Def::Absolute if s.is(GLOBAL) => {
                    let (o2, i2) = *globals.entry(s.name).or_insert((o as u32, i as u32));
                    if (o2, i2) != (o as u32, i as u32) && !s.is(REPEAT) && !objects[o2 as usize].symbols[i2 as usize].is(REPEAT) {
                        return Err(format!("the symbol `{}` is defined twice (objects {o2} and {o})", crate::caps::readable(s.name)));
                    }
                    s.note.set((o2 + 1, i2));
                }
                _ => {}
            }
        }
    }
    crate::profile::lap("symbols");
    Ok((objects, first, globals, tagged))
}

/// The reach graph of a node's objects, read for a person (`reach::Why`): what the load path
/// builds and drops, with the name of each section and the outside names it asks.
pub fn why(files: &[&[u8]]) -> Result<crate::reach::Why, String> {
    let (objects, first, globals, tagged) = parse_all(files, readers(files))?;
    let reach = graph(&objects, &first, &globals, &tagged, true)?;
    let mut labels = Vec::new();
    for (o, object) in objects.iter().enumerate() {
        // The named symbols of each section, in one pass.
        let mut by: Vec<Vec<(&Symbol, u64)>> = vec![Vec::new(); object.sections.len()];
        for y in object.symbols.iter().filter(|y| !y.is(NAMELESS)) {
            if let (Def::At(section, at), true) = (y.def(), !y.name.is_empty()) {
                by[section as usize].push((y, at));
            }
        }
        for (s, own) in object.sections.iter().zip(&by) {
            let symbol = own.iter().min_by_key(|(y, at)| (*at, y.is(PART), !y.is(FUNC), !y.is(GLOBAL))).map(|(y, _)| object.format.c_name(y.name).to_string());
            let mut starts: Vec<u64> = own.iter().filter(|(y, _)| y.is(FUNC) && !y.is(PART)).map(|y| y.1).collect();
            starts.sort_unstable();
            starts.dedup();
            labels.push(crate::reach::Label { object: o, section: s.title(), symbol, functions: starts.len(), code: s.kind == Kind::Text });
        }
    }
    Ok(crate::reach::Why::new(reach.graph, labels))
}

impl<'a> Plan<'a> {
    pub fn new(files: &[&'a [u8]]) -> Result<Plan<'a>, String> {
        Plan::read_on(files, readers(files))
    }

    /// The plan, with the objects read on `threads` threads: the plan is the same for any
    /// number of them.
    pub fn read_on(files: &[&'a [u8]], threads: usize) -> Result<Plan<'a>, String> {
        let (objects, first, globals, tagged) = parse_all(files, threads)?;
        let (format, arch) = (objects[0].format, objects[0].arch);
        let mut plan = Plan {
            format,
            arch,
            objects,
            first,
            kept: Vec::new(),
            relocs: Vec::new(),
            spans: Vec::new(),
            globals,
            bound: Vec::new(),
            outside: Vec::new(),
            got: Map::default(),
            pairs: Map::default(),
            far: Map::default(),
            bridges: Map::default(),
            moved: Vec::new(),
            local_dynamic: false,
            text: 0,
            ro: 0,
            rw: 0,
            stubs_at: 0,
            table: (0, 0),
            tls: Template::default(),
            index_at: None,
            got_at: 0,
            pairs_at: 0,
            ld_at: 0,
            bridges_at: 0,
            dropped: 0,
        };
        plan.collect(&tagged)?;
        crate::profile::lap("mark");
        let index = plan.bind()?;
        plan.place(index)?;
        crate::profile::lap("place");
        Ok(plan)
    }

    /// The relocations of kept section `g`.
    fn relocs(&self, g: usize) -> &[Reloc] {
        let (start, n) = self.spans[g];
        &self.relocs[start as usize..][..n as usize]
    }

    /// Keep the sections the entries reach and their relocations, leave the others out
    /// (`Kind::Skip`: no memory, no symbol, no import), and take the records of dropped
    /// functions out of each call frame section.
    fn collect(&mut self, tagged: &[bool]) -> Result<(), String> {
        let Reach { graph, plain, frames, mut read, mut spans } = graph(&self.objects, &self.first, &self.globals, tagged, false)?;
        let (objects, first, globals) = (&self.objects, &self.first, &self.globals);
        let owner = |g: usize| -> (usize, usize) {
            let o = first.partition_point(|f| *f <= g) - 1;
            (o, g - first[o])
        };
        let mut failed = None;
        let kept = graph.mark_with(|g, out| {
            let (o, i) = owner(g);
            let s = &objects[o].sections[i];
            if !plain[g] || s.kind == Kind::Skip {
                return;
            }
            if spans[g].1 == 0 && s.rel.1 > 0 {
                let start = read.len();
                if let Err(e) = objects[o].relocs(i, &mut read) {
                    failed.get_or_insert(e);
                }
                spans[g] = (start as u32, (read.len() - start) as u32);
            }
            out.extend(read[spans[g].0 as usize..][..spans[g].1 as usize].iter().filter_map(|r| match r.target {
                Target::Section(t) => Some(first[o] + t as usize),
                Target::Symbol(t) => home(objects, first, globals, o, t as usize),
            }));
        });
        if let Some(e) = failed {
            return Err(e);
        }
        // Each call frame section: the FDEs of kept functions and the CIEs they use, in their
        // order, with the relocations of those records.
        for (g, records, mut list, funcs) in frames {
            let (o, i) = owner(g);
            let live: Vec<bool> = records.iter().zip(&funcs).map(|(r, f)| r.cie.is_some() && f.is_some_and(|f| kept[f])).collect();
            let keep = |k: usize| live[k] || (records[k].cie.is_none() && records.iter().zip(&live).any(|(r, l)| *l && r.cie == Some(records[k].start)));
            let s = &mut self.objects[o].sections[i];
            let old = s.data.as_deref().unwrap_or(&[]);
            let mut new = Vec::with_capacity(old.len());
            let mut moved: Vec<Moved> = Vec::new();
            for r in records.iter().enumerate().filter(|(k, _)| keep(*k)).map(|(_, r)| r) {
                let at = new.len();
                new.extend_from_slice(&old[r.start..r.start + r.len]);
                if let Some(c) = r.cie {
                    let cie_at = moved.iter().find(|m| m.0 == c).map(|m| m.2).ok_or("an FDE before its CIE")?;
                    new[at + 4..at + 8].copy_from_slice(&((at + 4 - cie_at) as u32).to_le_bytes());
                }
                moved.push((r.start, r.len, at));
            }
            if !live.contains(&true) {
                s.kind = Kind::Skip;
                continue;
            }
            list.retain_mut(|q| {
                let m = moved.partition_point(|m| m.0 <= q.at as usize).checked_sub(1).map(|k| moved[k]).filter(|m| (q.at as usize) < m.0 + m.1);
                if let Some(m) = m {
                    q.at = q.at - m.0 as u32 + m.2 as u32;
                }
                m.is_some()
            });
            s.size = new.len();
            s.data = Some(new.into());
            spans[g] = (read.len() as u32, list.len() as u32);
            read.append(&mut list);
            if self.format == Format::Macho {
                self.moved.push((g, moved));
            }
        }
        for (o, object) in self.objects.iter_mut().enumerate() {
            for (i, s) in object.sections.iter_mut().enumerate() {
                let g = first[o] + i;
                if s.kind != Kind::Skip && plain[g] && !kept[g] {
                    s.kind = Kind::Skip;
                    self.dropped += 1;
                }
                if s.kind == Kind::Skip {
                    spans[g] = (0, 0);
                } else {
                    self.kept.push((o as u32, i as u32));
                }
            }
        }
        (self.relocs, self.spans) = (read, spans);
        Ok(())
    }

    /// What symbol `sym` of object `o` is: its own definition for a local, the first definition
    /// among the objects for a global, else a name the image answers itself, a pointer cell,
    /// or a name to find outside. A fallback is bound with its symbol.
    fn bind_symbol(&mut self, index: &mut Map<&'a str, u32>, o: usize, sym: usize) -> Result<Bound, String> {
        let s = &self.objects[o].symbols[sym];
        match s.note.get() {
            (0, _) => match s.def() {
                Def::None => return Err("a relocation names no symbol".into()),
                Def::At(..) | Def::Absolute if !s.is(GLOBAL) => return Ok(Bound::of(o, s.def())),
                _ => {}
            },
            (NO, n @ 1..) => return Ok(self.bound[n as usize - 1]),
            _ => {}
        }
        let defined = |plan: &Plan, name: &str| plan.globals.get(name).map(|&(o2, i2)| Bound::of(o2 as usize, plan.objects[o2 as usize].symbols[i2 as usize].def()));
        if let Some((o2, def)) = definer(&self.objects, &self.globals, s) {
            return Ok(Bound::of(o2, def));
        }
        let (name, alt, weak) = (s.name, s.alt, s.is(WEAK));
        let mut outside = |plan: &mut Plan<'a>, name: &'a str| {
            let n = *index.entry(name).or_insert(plan.outside.len() as u32);
            if n as usize == plan.outside.len() {
                plan.outside.push(Outside { name, weak });
                if plan.c_of(name).starts_with(EMUTLS) {
                    add(&mut plan.bridges, n);
                }
            }
            // A name is weak only when every reference to it is weak.
            plan.outside[n as usize].weak &= weak;
            Bound::Outside(n)
        };
        let bound = match (self.format.own(name), self.format.cell(name)) {
            (Some(own), _) => Bound::Own(own),
            // A cell of a name the image defines holds its address; of another, what the
            // name is outside.
            (None, Some(inner)) => {
                let to = defined(self, inner).unwrap_or_else(|| outside(self, name));
                Bound::Cell(add(&mut self.got, (to, false)) as u32)
            }
            (None, None) => outside(self, name),
        };
        self.bound.push(bound);
        let place = u32::try_from(self.bound.len()).map_err(|_| "the objects name more than 4 billion outside symbols")?;
        self.objects[o].symbols[sym].note.set((NO, place));
        if alt != NO && matches!(bound, Bound::Outside(_)) {
            self.bind_symbol(index, o, alt as usize)?;
        }
        Ok(bound)
    }

    /// The C name of an outside name: without the format's decoration, and for a cell the
    /// name in it.
    fn c_of(&self, name: &'a str) -> &'a str {
        self.format.c_name(self.format.cell(name).unwrap_or(name))
    }

    /// Bind every symbol a kept relocation names, in the order of the relocations, and count
    /// what the relocations need beside the sections: a pointer slot for each symbol reached
    /// through one, a descriptor for each thread-local, a far jump for each outside name a
    /// call may not reach. Answers whether a relocation names the TLS index cell.
    fn bind(&mut self) -> Result<bool, String> {
        let mut index: Map<&'a str, u32> = Map::default();
        let mut cell = false;
        let (relocs, spans) = (std::mem::take(&mut self.relocs), std::mem::take(&mut self.spans));
        for o in 0..self.objects.len() {
            let sections = self.first[o]..self.first[o] + self.objects[o].sections.len();
            for r in spans[sections].iter().flat_map(|&(start, n)| &relocs[start as usize..][..n as usize]) {
                let bound = match r.target {
                    Target::Section(s) => Bound::Here(o as u32, s, 0),
                    Target::Symbol(i) => self.bind_symbol(&mut index, o, i as usize)?,
                };
                match r.fix {
                    Fix::Got32 | Fix::GotPage | Fix::GotLo12 => _ = add(&mut self.got, (bound, false)),
                    Fix::TlvGot32 | Fix::TlvPage | Fix::TlvLo12 => _ = add(&mut self.got, (bound, true)),
                    Fix::TlsLd => self.local_dynamic = true,
                    Fix::TlsGd | Fix::TlsDescPage | Fix::TlsDescLo12 if bound == Bound::Own(Own::TlsBase) => self.local_dynamic = true,
                    Fix::TlsGd | Fix::TlsDescPage | Fix::TlsDescLo12 => _ = add(&mut self.pairs, bound),
                    _ => {}
                }
                cell |= bound == Bound::Own(Own::TlsIndex);
                if matches!(r.fix, Fix::Call32 | Fix::Call26) || r.far {
                    // The name, and the fallbacks it may take.
                    let (mut bound, mut target) = (bound, r.target);
                    while let (Bound::Outside(n), Target::Symbol(i)) = (bound, target) {
                        add(&mut self.far, n);
                        let alt = self.objects[o].symbols[i as usize].alt;
                        if alt == NO {
                            break;
                        }
                        (bound, target) = (self.bound(o, Target::Symbol(alt)), Target::Symbol(alt));
                    }
                }
            }
        }
        (self.relocs, self.spans) = (relocs, spans);
        Ok(cell)
    }

    /// The one layout: three zones, each from its own grain, so every section reaches every
    /// other and a protection covers one zone alone. Text: the code, then the far jumps.
    /// Read-only: the constants and the call frame sections, the function tables side by side
    /// (the system takes one sorted table), the thread-local template (every thread-local
    /// section side by side, as a linker joins them), the TLS index cell, the pointer slots,
    /// the thread-local descriptors, the bridges. Writable: the data.
    fn place(&mut self, index: bool) -> Result<(), String> {
        let grain = self.format.grain(self.arch);
        let pair = if self.arch == Arch::X86_64 { 16 } else { 32 };
        // Each section's offset in its part, then the parts' places.
        let (mut text, mut ro, mut table, mut tls, mut rw) = (0, 0, 0, 0, 0);
        let (mut table_align, mut tls_align) = (4, 1);
        for &(o, i) in &self.kept {
            let s = &mut self.objects[o as usize].sections[i as usize];
            let cursor = match s.kind {
                Kind::Skip => continue,
                Kind::Text => &mut text,
                Kind::Ro | Kind::Frames => &mut ro,
                Kind::Table => {
                    table_align = table_align.max(s.align);
                    &mut table
                }
                // A thread-local section's place is its offset in the block.
                Kind::Tls => {
                    tls_align = tls_align.max(s.align);
                    &mut tls
                }
                Kind::Rw | Kind::Vars => &mut rw,
            };
            s.at = up(*cursor, s.align);
            // The unwinder reads call frame records up to a zero length word: leave one.
            *cursor = s.at + s.size + if s.kind == Kind::Frames { 8 } else { 0 };
        }
        self.stubs_at = up(text, 16);
        self.text = up(self.stubs_at + self.far.len() * STUB, grain);
        let table_at = up(self.text + ro, table_align);
        self.table = (table_at, table / table_entry(self.arch));
        if table != self.table.1 * table_entry(self.arch) {
            return Err("the unwind sections do not pack into one table".into());
        }
        self.tls = Template { at: up(table_at + table, tls_align), size: tls, align: tls_align };
        let mut cursor = self.tls.at + tls;
        if index {
            self.index_at = Some(up(cursor, 4));
            cursor = up(cursor, 4) + 4;
        }
        self.got_at = up(cursor, 8);
        self.pairs_at = self.got_at + self.got.len() * 8;
        self.ld_at = self.pairs_at + self.pairs.len() * pair;
        self.bridges_at = self.ld_at + if self.local_dynamic { pair } else { 0 };
        self.ro = up(self.bridges_at + self.bridges.len() * BRIDGE, grain) - self.text;
        self.rw = up(rw, grain);
        for &(o, i) in &self.kept {
            let s = &mut self.objects[o as usize].sections[i as usize];
            s.at += match s.kind {
                Kind::Ro | Kind::Frames => self.text,
                Kind::Table => table_at,
                Kind::Rw | Kind::Vars => self.text + self.ro,
                _ => 0,
            };
        }
        if self.text + self.ro + self.rw >= 1 << 31 {
            return Err("the image is larger than 2 GiB".into());
        }
        Ok(())
    }

    /// The thread-local template of the image (size 0: the objects declare none).
    pub fn tls(&self) -> Template {
        self.tls
    }

    /// Bytes of thread-local storage the objects declare for each thread.
    pub fn tls_size(&self) -> usize {
        self.tls.size
    }

    /// r16/L: what the thread-local template holds: each kept thread-local section, as the
    /// name of a symbol at its start (else its title), and its bytes. A name of a section or of
    /// a mapping (`.tls$`, `$d`) names no variable.
    pub fn tls_parts(&self) -> Vec<(String, usize)> {
        self.kept
            .iter()
            .map(|&(o, i)| (&self.objects[o as usize], i))
            .filter(|(object, i)| object.sections[*i as usize].kind == Kind::Tls)
            .map(|(object, i)| {
                let s = &object.sections[i as usize];
                let name = object.symbols.iter().find(|y| y.def() == Def::At(i, 0) && !y.name.is_empty() && !y.name.starts_with(['.', '$'])).map_or_else(|| s.title(), |y| y.name.to_string());
                (name, s.size)
            })
            .collect()
    }

    /// Bytes of the whole image.
    pub fn size(&self) -> usize {
        (self.text + self.ro + self.rw).max(self.format.grain(self.arch))
    }

    /// The names the objects take from outside, as they spell them, in the order of their
    /// first use.
    pub fn undefined(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.outside.iter().map(|o| o.name)
    }

    /// The names the objects take from outside, without the weak references that bind to null
    /// (`Format::null_weak`, `caps::null_weak`): what the capability gate reads.
    pub fn asked(&self) -> impl Iterator<Item = &'a str> + '_ {
        let (format, system) = (self.format, self.format.system());
        self.outside.iter().filter(move |o| !(o.weak && format.null_weak() && crate::caps::null_weak(o.name, system))).map(|o| o.name)
    }

    /// Write the image into `image`, which is zeroed and `size()` bytes long: the text for
    /// address `text_base`, the rest (everything from offset `self.text`) for `data_base`.
    pub fn write(&self, text_base: u64, data_base: u64, image: &mut [u8], host: &mut dyn Host) -> Result<Linked, String> {
        if image.len() != self.size() {
            return Err("the image buffer has the wrong length".into());
        }
        let stats = Stats { text: self.text, ro: self.ro, rw: self.rw, dropped: self.dropped, got_slots: self.got.len(), tls: self.tls.size, ..Stats::default() };
        let mut link = Link { plan: self, bases: (text_base, data_base), buf: Buf(image), host, stats, values: vec![None; self.outside.len()], block: None, stubs: Map::default(), rewritten: Default::default(), minus: None };
        link.copy()?;
        // The template must be whole before the host takes it: what relocates it goes first.
        link.fix(true)?;
        link.thread_locals()?;
        link.slots()?;
        link.fix(false)?;
        link.stats.stubs = link.stubs.len();
        link.selectors()?;
        link.finish()
    }

    /// The kept sections, each with its object's number, in the objects' order.
    fn sections(&self) -> impl Iterator<Item = (usize, &Section<'a>)> + '_ {
        self.kept.iter().map(|&(o, i)| (o as usize, &self.objects[o as usize].sections[i as usize]))
    }

    /// What a relocation's target is: every symbol a kept relocation names is bound.
    fn bound(&self, o: usize, target: Target) -> Bound {
        match target {
            Target::Section(s) => Bound::Here(o as u32, s, 0),
            Target::Symbol(i) => {
                let s = &self.objects[o].symbols[i as usize];
                // A global definition has its note from the first; a local has none.
                match s.note.get() {
                    (0, _) => match s.def() {
                        Def::At(..) | Def::Absolute if !s.is(GLOBAL) => Bound::of(o, s.def()),
                        _ => Bound::Unset,
                    },
                    (NO, 0) => Bound::Unset,
                    (NO, n) => self.bound[n as usize - 1],
                    (o2, i2) => Bound::of(o2 as usize - 1, self.objects[o2 as usize - 1].symbols[i2 as usize].def()),
                }
            }
        }
    }

    /// The image offset of a section's bytes.
    fn at(&self, s: &Section) -> usize {
        if s.kind == Kind::Tls { self.tls.at + s.at } else { s.at }
    }
}

/// The address a relocation's target has.
#[derive(Clone, Copy)]
enum Value {
    Inside(u64),
    /// The outside name, and its address.
    Outside(u32, u64),
}

impl Value {
    fn addr(self) -> u64 {
        match self {
            Value::Inside(a) | Value::Outside(_, a) => a,
        }
    }
}

/// One write of a plan for an address.
struct Link<'p, 'a, 'h> {
    plan: &'p Plan<'a>,
    bases: (u64, u64),
    buf: Buf<'h>,
    host: &'h mut dyn Host,
    stats: Stats,
    /// The address of each outside name, once a relocation needed it. `Ok(None)`: nothing has
    /// it; what refuses a name is kept until a relocation needs it and has no fallback.
    values: Vec<Option<Result<Option<u64>, String>>>,
    block: Option<Block>,
    stubs: Map<u32, u64>,
    /// The sites of rewritten thread-local sequences: no relocation applies there.
    rewritten: std::collections::HashSet<usize, std::hash::BuildHasherDefault<crate::Fx>>,
    /// The value a `Minus` holds for the relocation after it.
    minus: Option<u64>,
}

impl<'a> Link<'_, 'a, '_> {
    /// The address of image offset `off`.
    fn addr(&self, off: usize) -> u64 {
        if off < self.plan.text { self.bases.0 + off as u64 } else { self.bases.1 + (off - self.plan.text) as u64 }
    }

    fn name(&self, o: usize, target: Target) -> String {
        match target {
            Target::Symbol(i) => self.plan.objects[o].symbols[i as usize].name.to_string(),
            Target::Section(s) => self.plan.objects[o].sections[s as usize].title(),
        }
    }

    fn copy(&mut self) -> Result<(), String> {
        let plan = self.plan;
        let mut last = None;
        for (o, s) in plan.sections() {
            if let Some(data) = &s.data {
                self.buf.put(plan.at(s), data)?;
            }
            // A section counts once, however many of its atoms are kept.
            if last.replace((o, s.origin)) != Some((o, s.origin)) {
                self.stats.sections += 1;
            }
        }
        Ok(())
    }

    /// The address of an outside name, found once: a bridge the image makes, null for an
    /// optional hook that no list names, the host's thread-local entry, or the name's address
    /// in the runtime, the grant's libraries or the C list (`link::outside`).
    fn outside(&mut self, n: u32) -> Result<Option<u64>, String> {
        if let Some(found) = &self.values[n as usize] {
            return found.clone();
        }
        let plan = self.plan;
        let Outside { name, weak } = plan.outside[n as usize];
        let (c, system) = (plan.c_of(name), plan.format.system());
        let found = if let Some(slot) = plan.bridges.get(&n) {
            Ok(Some(self.addr(plan.bridges_at + slot * BRIDGE)))
        } else if weak && plan.format.null_weak() && crate::caps::null_weak(name, system) {
            Ok(None)
        } else if let Some(entry) = (c == TLS_ENTRY).then(|| self.host.tls_entry()).flatten() {
            Ok(Some(entry))
        } else {
            crate::link::outside(c, weak, system, self.host, &mut self.stats)
        };
        self.values[n as usize] = Some(found.clone());
        found
    }

    /// The address of what symbol or section `target` of object `o` names, which is `bound`. A
    /// name nothing has takes its fallback; a weak one without is null.
    fn value(&mut self, o: usize, mut target: Target, mut bound: Bound) -> Result<Value, String> {
        let plan = self.plan;
        for _ in 0..8 {
            return Ok(match bound {
                Bound::Here(o2, s2, at) => {
                    let s = &plan.objects[o2 as usize].sections[s2 as usize];
                    match s.kind {
                        Kind::Skip => return Err(format!("`{}` is in section `{}`, which is not loaded", self.name(o, target), s.title())),
                        // Its address here would be the template's, not the thread's.
                        Kind::Tls => return Err(format!("`{}` is a thread-local, used as an address", self.name(o, target))),
                        _ => Value::Inside(self.addr(s.at) + at),
                    }
                }
                Bound::Cell(slot) => Value::Inside(self.addr(plan.got_at + slot as usize * 8)),
                Bound::Own(Own::Base) => Value::Inside(self.bases.0),
                Bound::Own(Own::TlsIndex) => Value::Inside(self.addr(plan.index_at.ok_or("the TLS index cell has no place")?)),
                Bound::Own(Own::TlsBase) => Value::Inside(self.addr(plan.ld_at)),
                Bound::Absolute => return Err(format!("a relocation against the absolute symbol `{}`", self.name(o, target))),
                Bound::Unset => return Err("a relocation names a symbol the plan did not bind".into()),
                Bound::Outside(n) => {
                    let alt = match target {
                        Target::Symbol(i) => plan.objects[o].symbols[i as usize].alt,
                        Target::Section(_) => NO,
                    };
                    match self.outside(n) {
                        Ok(Some(addr)) => Value::Outside(n, addr),
                        _ if alt != NO => {
                            target = Target::Symbol(alt);
                            bound = plan.bound(o, target);
                            continue;
                        }
                        Ok(None) if plan.outside[n as usize].weak => Value::Inside(0),
                        Ok(None) => return Err(crate::link::missing(plan.c_of(plan.outside[n as usize].name))),
                        Err(why) => return Err(why),
                    }
                }
            });
        }
        Err("a chain of fallbacks that does not end".into())
    }

    /// The offset of a thread-local of this image in its block, or None.
    fn thread_local(&self, bound: Bound) -> Option<u64> {
        let Bound::Here(o, s, at) = bound else { return None };
        let s = &self.plan.objects[o as usize].sections[s as usize];
        (s.kind == Kind::Tls).then(|| s.at as u64 + at)
    }

    /// Ask the host for the image's thread-local block, and write what names it: the index
    /// cell, the key of each descriptor.
    fn thread_locals(&mut self) -> Result<(), String> {
        let plan = self.plan;
        let vars = plan.sections().any(|(_, s)| s.kind == Kind::Vars && s.size > 0);
        if plan.tls.size > 0 || vars {
            let (at, size) = (plan.tls.at, plan.tls.size);
            self.block = Some(self.host.tls_block(&self.buf.0[at..at + size], self.addr(at), plan.tls.align)?);
        }
        if let (Some(at), Some(Block::Index(index, _))) = (plan.index_at, self.block) {
            self.buf.w32(at, index)?;
        }
        for (_, s) in plan.sections().filter(|(_, s)| s.kind == Kind::Vars) {
            let Some(Block::Key(thunk, key, _)) = self.block else { return Err(self.no_block()) };
            for d in (0..s.size).step_by(VAR) {
                self.buf.w64(s.at + d, thunk)?;
                self.buf.w64(s.at + d + 8, key)?;
            }
        }
        Ok(())
    }

    fn no_block(&self) -> String {
        "a thread-local access in an image that has no thread-local block".into()
    }

    /// The module word of the image's own block in a pair, and the offset of the block from
    /// what the code adds a variable's offset to: the thread pointer for a fixed block, the
    /// runtime's block for an indexed one, else the block itself.
    fn own(&self) -> Result<(u64, i64), String> {
        match self.block {
            Some(Block::Fixed(offset)) => Ok((TLS_STATIC, offset)),
            Some(Block::Index(_, offset)) => Ok((0, offset as i64)),
            Some(Block::Key(_, _, offset)) => Ok((0, offset as i64)),
            None => Err(self.no_block()),
        }
    }

    /// Fill the pointer slots, the thread-local descriptors and the bridges.
    fn slots(&mut self) -> Result<(), String> {
        let plan = self.plan;
        let c_name = |n: u32| plan.c_of(plan.outside[n as usize].name);
        for (&(bound, tlv), &slot) in &plan.got {
            let v = match bound {
                Bound::Outside(n) if tlv => match self.host.thread_local(c_name(n)) {
                    Some(Var::Descriptor(d)) => d,
                    _ => return Err(format!("`{}` is not a thread-local of the runtime library", c_name(n))),
                },
                Bound::Outside(n) => match self.outside(n)? {
                    Some(addr) => addr,
                    None if plan.outside[n as usize].weak => 0,
                    None => return Err(crate::link::missing(c_name(n))),
                },
                Bound::Here(o, s, at) => {
                    let s = &plan.objects[o as usize].sections[s as usize];
                    match s.kind {
                        Kind::Tls => return Err(format!("`{}`: initial-exec thread-local access is not supported", s.title())),
                        Kind::Skip => return Err(format!("a pointer slot for `{}`, which is not loaded", s.title())),
                        _ => {}
                    }
                    self.addr(s.at) + at
                }
                _ => return Err("a pointer slot for a name of the image".into()),
            };
            self.buf.w64(plan.got_at + slot * 8, v)?;
        }
        let pair = if plan.arch == Arch::X86_64 { 16 } else { 32 };
        let entry = if plan.pairs.is_empty() && !plan.local_dynamic { 0 } else { self.host.tls_entry().unwrap_or(0) };
        let mut list: Vec<(usize, u64, u64)> = Vec::with_capacity(plan.pairs.len() + 1);
        for (&bound, &slot) in &plan.pairs {
            let (module, offset) = match (self.thread_local(bound), bound) {
                (Some(at), _) => {
                    let (module, base) = self.own()?;
                    (module, (base as u64).wrapping_add(at))
                }
                // A thread-local of the runtime library (std's own): the system's pair for it.
                (None, Bound::Outside(n)) => match self.host.thread_local(c_name(n)) {
                    Some(Var::Pair(module, offset)) => {
                        self.stats.from_runtime += 1;
                        (module, offset)
                    }
                    _ => return Err(format!("`{}` is not a thread-local of the runtime library", c_name(n))),
                },
                (None, _) => return Err("a thread-local access to a symbol that is not thread-local data".into()),
            };
            list.push((plan.pairs_at + slot * pair, module, offset));
        }
        if plan.local_dynamic {
            list.push((plan.ld_at, self.own()?.0, 0));
        }
        for (at, module, offset) in list {
            let at = if plan.arch == Arch::X86_64 {
                at
            } else {
                // A TLS descriptor: the resolver, and its argument (the pair after it).
                self.buf.w64(at, entry)?;
                self.buf.w64(at + 8, self.addr(at) + 16)?;
                at + 16
            };
            self.buf.w64(at, module)?;
            self.buf.w64(at + 8, offset)?;
        }
        // An emulated-TLS object reaches std's thread-locals through control records; the
        // runtime's std uses native TLS, so each record bridges to the runtime's own handle.
        for (&n, &slot) in &plan.bridges {
            let c = c_name(n);
            let var = &c[EMUTLS.len()..];
            let at = plan.bridges_at + slot * BRIDGE;
            match self.host.thread_local(var) {
                Some(Var::Descriptor(d)) => self.buf.w64(at + 24, d)?,
                Some(Var::Pair(module, offset)) => {
                    let Some((bridge, true)) = self.host.find(BRIDGE_FN) else { return Err(format!("the runtime library has no `{BRIDGE_FN}` for an emulated-TLS object")) };
                    self.buf.w64(at + 24, self.addr(at) + 32)?;
                    self.buf.w64(at + 32, bridge)?;
                    self.buf.w64(at + 40, module)?;
                    self.buf.w64(at + 48, offset)?;
                }
                None => return Err(format!("`{c}`: `{var}` is not a thread-local of the runtime library")),
            }
            self.stats.from_runtime += 1;
        }
        Ok(())
    }

    /// The one relocation loop: every relocation of every kept section, in the objects' order;
    /// `template` picks the thread-local template's sections or all the others.
    fn fix(&mut self, template: bool) -> Result<(), String> {
        let plan = self.plan;
        for &(o, i) in &plan.kept {
            let (o, i) = (o as usize, i as usize);
            let s = &plan.objects[o].sections[i];
            if (s.kind == Kind::Tls) != template {
                continue;
            }
            let list = plan.relocs(plan.first[o] + i);
            self.stats.relocations += list.len();
            for (k, r) in list.iter().enumerate() {
                // A thread's block is a copy: a value that depends on its place would be wrong
                // in every copy.
                if template && r.fix != Fix::Abs64 {
                    return Err(format!("relocation {:?} in a thread-local template", r.fix));
                }
                let width = if matches!(r.fix, Fix::Abs64 | Fix::Rel64 | Fix::TlsOff64) { 8 } else { 4 };
                if r.at as usize + width > s.size || s.data.is_none() {
                    return Err(format!("a relocation of `{}` is outside the section", s.title()));
                }
                let site = plan.at(s) + r.at as usize;
                if !self.rewritten.contains(&site) {
                    self.patch(o, s, list, k, site)?;
                }
            }
        }
        Ok(())
    }

    /// The far jump to outside name `n` at `addr`: written once.
    fn far(&mut self, o: usize, target: Target, value: Value) -> Result<u64, String> {
        let Value::Outside(n, addr) = value else { return Err(format!("`{}` is out of reach inside the image", self.name(o, target))) };
        if let Some(at) = self.stubs.get(&n) {
            return Ok(*at);
        }
        let slot = self.plan.far.get(&n).ok_or("a far jump the plan did not count")?;
        let at = self.plan.stubs_at + slot * STUB;
        self.buf.put(at, crate::far_jump(self.plan.arch))?;
        self.buf.w64(at + 8, addr)?;
        self.stubs.insert(n, self.addr(at));
        Ok(self.addr(at))
    }

    /// Apply relocation `k` of `list`, the relocations of section `section` of object `o`, at
    /// image offset `site`: one patch for each fix.
    fn patch(&mut self, o: usize, section: &Section, list: &[Reloc], k: usize, site: usize) -> Result<(), String> {
        let plan = self.plan;
        let r = list[k];
        let bound = plan.bound(o, r.target);
        let p = self.addr(site);
        let (pc, a) = (p as i64, r.addend);
        let name = |link: &Self| link.name(o, r.target);
        macro_rules! fits {
            ($v:expr, $what:expr) => {
                i32::try_from($v).map(|v| v as u32).map_err(|_| format!("`{}` is out of 32-bit reach ({})", name(self), $what))?
            };
        }
        macro_rules! insn {
            ($f:expr, $what:expr) => {{
                let old = self.buf.r32(site)?;
                let f: &dyn Fn(u32) -> Option<u32> = &$f;
                let new = f(old).ok_or_else(|| format!("`{}` is out of reach of the instruction ({})", name(self), $what))?;
                self.buf.w32(site, new)?
            }};
        }
        // The address of the target's pointer slot, of its thread-local descriptor.
        let got = |link: &Self, tlv: bool| plan.got.get(&(bound, tlv)).map(|slot| link.addr(plan.got_at + slot * 8)).ok_or("a pointer slot the plan did not count");
        let pair = |link: &Self| {
            let len = if plan.arch == Arch::X86_64 { 16 } else { 32 };
            if bound == Bound::Own(Own::TlsBase) { Ok(link.addr(plan.ld_at)) } else { plan.pairs.get(&bound).map(|slot| link.addr(plan.pairs_at + slot * len)).ok_or("a thread-local descriptor the plan did not count") }
        };
        let fixed = match self.block {
            Some(Block::Fixed(offset)) => Some(offset),
            _ => None,
        };
        match r.fix {
            Fix::Minus => self.minus = Some(self.value(o, r.target, bound)?.addr()),
            Fix::Abs64 => {
                let v = (self.value(o, r.target, bound)?.addr() as i64).wrapping_add(a);
                self.buf.w64(site, (v as u64).wrapping_sub(self.minus.take().unwrap_or(0)))?;
            }
            Fix::Abs32 => {
                let s = self.value(o, r.target, bound)?.addr();
                let v = match self.minus.take() {
                    // A difference of two addresses: with or without a sign.
                    Some(m) => {
                        let d = (s as i64).wrapping_add(a).wrapping_sub(m as i64);
                        i32::try_from(d).map(|d| d as u32).or_else(|_| u32::try_from(d)).map_err(|_| format!("`{}`: a 32-bit difference out of range", name(self)))?
                    }
                    // The target must fit; the addend adds in the field's 32 bits.
                    None => u32::try_from(s).map_err(|_| format!("`{}` does not fit 32 bits: compile the node as position-independent code", name(self)))?.wrapping_add(a as u32),
                };
                self.buf.w32(site, v)?;
            }
            Fix::Abs32S => {
                let v = self.value(o, r.target, bound)?.addr() as i64 + a;
                self.buf.w32(site, fits!(v, "absolute: compile the node as position-independent code"))?;
            }
            Fix::Image32 => {
                let s = match self.value(o, r.target, bound)? {
                    Value::Inside(s) => s,
                    // The system wants it relative to the image base: a far jump in the image.
                    value @ Value::Outside(..) if r.far => self.far(o, r.target, value)?,
                    Value::Outside(..) => return Err(format!("`{}` is outside the image and section `{}` wants a 32-bit address of it", name(self), section.title())),
                };
                let at = s.wrapping_sub(self.bases.0);
                let at = u32::try_from(at).map_err(|_| format!("`{}` does not fit a 32-bit address ({at:#x})", name(self)))?;
                self.buf.w32(site, at.wrapping_add(a as u32))?;
            }
            Fix::Rel64 => {
                let v = (self.value(o, r.target, bound)?.addr() as i64).wrapping_add(a).wrapping_sub(pc);
                self.buf.w64(site, v as u64)?;
            }
            Fix::Rel32 => {
                let value = self.value(o, r.target, bound)?;
                let v = value.addr() as i64 + a - pc;
                if let (Value::Outside(..), Err(_)) = (value, i32::try_from(v)) {
                    return Err(format!("`{}` {UNREACHED}: more than 2 GiB away, and not a call target", name(self)));
                }
                self.buf.w32(site, fits!(v, "pc-relative"))?;
            }
            Fix::Call32 => {
                let value = self.value(o, r.target, bound)?;
                let mut s = value.addr() as i64;
                if i32::try_from(s + a - pc).is_err() {
                    // A call to a function more than 2 GiB away goes through a far jump.
                    s = self.far(o, r.target, value)? as i64;
                }
                self.buf.w32(site, fits!(s + a - pc, "pc-relative"))?;
            }
            Fix::Got32 | Fix::TlvGot32 => {
                let v = got(self, r.fix == Fix::TlvGot32)? as i64 + a - pc;
                self.buf.w32(site, fits!(v, "offset table"))?;
            }
            Fix::Call26 => {
                let value = self.value(o, r.target, bound)?;
                let mut s = value.addr() as i64;
                if a64::branch26(0, s + a - pc).is_none() {
                    // A call more than 128 MiB away goes through a veneer.
                    s = self.far(o, r.target, value)? as i64;
                }
                insn!(|i| a64::branch26(i, s + a - pc), "branch");
            }
            Fix::Page21 => {
                let value = self.value(o, r.target, bound)?;
                let s = (value.addr() as i64 + a) as u64;
                if let (Value::Outside(..), None) = (value, a64::adrp(0, s, p)) {
                    return Err(format!("`{}` {UNREACHED}: more than 4 GiB away", name(self)));
                }
                insn!(|i| a64::adrp(i, s, p), "page address");
            }
            Fix::Adr21 => {
                let s = self.value(o, r.target, bound)?.addr() as i64 + a;
                insn!(|i| a64::adr(i, s - pc), "adr");
            }
            Fix::Lo12 => {
                let s = (self.value(o, r.target, bound)?.addr() as i64 + a) as u64;
                insn!(|i| a64::lo12(i, s), "low 12 bits, misaligned");
            }
            Fix::Br19 => {
                let s = self.value(o, r.target, bound)?.addr() as i64 + a;
                insn!(|i| a64::imm19(i, s - pc), "19-bit branch");
            }
            Fix::Br14 => {
                let s = self.value(o, r.target, bound)?.addr() as i64 + a;
                insn!(|i| a64::imm14(i, s - pc), "14-bit branch");
            }
            Fix::GotPage | Fix::TlvPage => {
                let s = got(self, r.fix == Fix::TlvPage)?;
                insn!(|i| a64::adrp(i, s, p), "offset table");
            }
            Fix::GotLo12 | Fix::TlvLo12 => {
                let s = got(self, r.fix == Fix::TlvLo12)?;
                insn!(|i| a64::lo12(i, s), "offset table");
            }
            // The static form when the block has a fixed place: an access is rewritten to the
            // local-exec form where its sequence is the standard one; the pair of another
            // gives the same address through the call.
            Fix::TlsGd | Fix::TlsLd if fixed.is_some() && self.x64_le(o, list, k, site, fixed.unwrap_or(0))? => {}
            Fix::TlsGd => self.buf.w32(site, fits!(pair(self)? as i64 + a - pc, "thread-local pair"))?,
            Fix::TlsLd => self.buf.w32(site, fits!(self.addr(plan.ld_at) as i64 + a - pc, "thread-local pair"))?,
            Fix::TlsDescPage if fixed.is_some() && self.a64_le(o, list, k, site, fixed.unwrap_or(0))? => {}
            Fix::TlsDescPage => {
                let s = (pair(self)? as i64 + a) as u64;
                insn!(|i| a64::adrp(i, s, p), "thread-local descriptor");
            }
            Fix::TlsDescLo12 => {
                let s = (pair(self)? as i64 + a) as u64;
                insn!(|i| a64::lo12(i, s), "thread-local descriptor");
            }
            Fix::TlsDescCall => {}
            Fix::TlsOff64 | Fix::TlsOff32 | Fix::TlsOffHi12 | Fix::TlsOffLo12 => {
                let at = self.thread_local(bound).ok_or_else(|| format!("`{}` is not a thread-local of this image", name(self)))?;
                let v = at as i64 + a + self.own()?.1;
                match r.fix {
                    Fix::TlsOff64 => self.buf.w64(site, v as u64)?,
                    // An offset in the runtime's block has no sign; one from the thread pointer has.
                    Fix::TlsOff32 if matches!(self.block, Some(Block::Index(..))) => self.buf.w32(site, u32::try_from(v).map_err(|_| "a thread-local offset beyond 4 GiB")?)?,
                    Fix::TlsOff32 => self.buf.w32(site, fits!(v, "thread-local offset"))?,
                    Fix::TlsOffHi12 => {
                        let new = a64::hi12(self.buf.r32(site)?, v as u64).ok_or_else(|| format!("the thread-local `{}` lies beyond 16 MiB in the block", name(self)))?;
                        self.buf.w32(site, new)?
                    }
                    _ => {
                        let new = a64::lo12(self.buf.r32(site)?, v as u64).ok_or_else(|| format!("the thread-local `{}` is misaligned for its load", name(self)))?;
                        self.buf.w32(site, new)?
                    }
                }
            }
        }
        Ok(())
    }

    /// Is relocation `q` a call of the host's thread-local entry.
    fn tls_call(&self, o: usize, q: &Reloc) -> bool {
        matches!(q.fix, Fix::Call32) && matches!(self.plan.bound(o, q.target), Bound::Outside(n) if self.plan.c_of(self.plan.outside[n as usize].name) == TLS_ENTRY)
    }

    /// x86-64: rewrite a general-dynamic (`lea x@tlsgd(%rip),%rdi` with prefixes, `call
    /// __tls_get_addr`, 16 bytes) or local-dynamic (`lea x@tlsld(%rip),%rdi; call
    /// __tls_get_addr`, 12 bytes) sequence to the local-exec form `ld` writes; `fixed` is the
    /// block's offset from the thread pointer. False when the bytes are not the standard
    /// sequence: it keeps its call.
    fn x64_le(&mut self, o: usize, list: &[Reloc], k: usize, site: usize, fixed: i64) -> Result<bool, String> {
        let r = list[k];
        let call = |d: u32| list.iter().any(|q| q.at == r.at + d && self.tls_call(o, q));
        if r.fix == Fix::TlsLd {
            let Some(start) = site.checked_sub(3) else { return Ok(false) };
            let b = self.buf.0.get(start..start + 12).ok_or("a relocation past the image")?;
            if b[..3] != [0x48, 0x8d, 0x3d] || b[7] != 0xe8 || !call(5) {
                return Ok(false);
            }
            // data16 data16 data16 mov %fs:0, %rax: the block's offsets are added by the
            // offset fields after it, which hold offsets from the thread pointer.
            self.buf.put(start, &[0x66, 0x66, 0x66, 0x64, 0x48, 0x8b, 0x04, 0x25, 0, 0, 0, 0])?;
            self.rewritten.insert(site + 5);
            return Ok(true);
        }
        let Some(var) = self.thread_local(self.plan.bound(o, r.target)) else { return Ok(false) };
        let Some(start) = site.checked_sub(4) else { return Ok(false) };
        let b = self.buf.0.get(start..start + 16).ok_or("a relocation past the image")?;
        if b[..4] != [0x66, 0x48, 0x8d, 0x3d] || b[8..12] != [0x66, 0x66, 0x48, 0xe8] || !call(8) {
            return Ok(false);
        }
        let Ok(off) = i32::try_from(fixed + var as i64) else { return Ok(false) };
        // mov %fs:0, %rax; lea off(%rax), %rax
        self.buf.put(start, &[0x64, 0x48, 0x8b, 0x04, 0x25, 0, 0, 0, 0, 0x48, 0x8d, 0x80])?;
        self.buf.put(start + 12, &off.to_le_bytes())?;
        self.rewritten.insert(site + 8);
        Ok(true)
    }

    /// AArch64: rewrite a TLS descriptor sequence (`adrp x0; ldr xN, [x0]; add x0, x0; blr xN`)
    /// to the local-exec form `ld` writes: `movz x0, #hi, lsl 16; movk x0, #lo; nop; nop`, x0
    /// the variable's offset from the thread pointer (for the block's base: 0, since the offset
    /// fields after it hold the whole offset). False when the target is no thread-local of the
    /// image or the instructions are not that sequence: it keeps its descriptor.
    fn a64_le(&mut self, o: usize, list: &[Reloc], k: usize, site: usize, fixed: i64) -> Result<bool, String> {
        let r = list[k];
        let bound = self.plan.bound(o, r.target);
        let value = match (self.thread_local(bound), bound) {
            (Some(var), _) => fixed + var as i64 + r.addend,
            (None, Bound::Own(Own::TlsBase)) => 0,
            (None, _) => return Ok(false),
        };
        let ins: Vec<u32> = (0..4).map(|i| self.buf.r32(site + 4 * i)).collect::<Result<_, _>>()?;
        let standard = ins[0] & 0x9f00_001f == 0x9000_0000
            && ins[1] & 0xffc0_03e0 == 0xf940_0000
            && ins[2] & 0xffc0_03ff == 0x9100_0000
            && ins[3] & 0xffff_fc1f == 0xd63f_0000
            && (ins[3] >> 5) & 31 == ins[1] & 31
            && [(4, Fix::TlsDescLo12), (8, Fix::TlsDescLo12), (12, Fix::TlsDescCall)].iter().all(|(d, fix)| list.iter().any(|q| q.at == r.at + d && q.fix == *fix && q.target == r.target));
        if !standard {
            return Ok(false);
        }
        let Ok(v) = u32::try_from(value) else { return Ok(false) };
        const NOP: u32 = 0xd503_201f;
        self.buf.w32(site, 0xd2a0_0000 | ((v >> 16) << 5))?;
        self.buf.w32(site + 4, 0xf280_0000 | ((v & 0xffff) << 5))?;
        self.buf.w32(site + 8, NOP)?;
        self.buf.w32(site + 12, NOP)?;
        self.rewritten.extend([site + 4, site + 8, site + 12]);
        Ok(true)
    }

    /// Each slot of a selector section points at a selector's name; the runtime wants the
    /// selector the name registers to, as the system's loader writes it for a linked image.
    fn selectors(&mut self) -> Result<(), String> {
        let plan = self.plan;
        for (_, s) in plan.sections().filter(|(_, s)| s.flags & SELECTORS != 0) {
            for at in (s.at..s.at + s.size).step_by(8) {
                let ptr = self.buf.r64(at)?;
                let off = ptr.checked_sub(self.bases.1).map(|d| d as usize + plan.text).ok_or("a selector reference outside the image's data")?;
                let tail = self.buf.0.get(off..).ok_or("a selector reference past the image")?;
                let name = std::str::from_utf8(&tail[..tail.iter().position(|b| *b == 0).ok_or("an unterminated selector name")?]).map_err(|e| e.to_string())?;
                let sel = self.host.selector(name).ok_or_else(|| format!("the object names the Objective-C selector `{name}`: the grant needs the library that registers selectors (/usr/lib/libobjc.A.dylib)"))?;
                self.buf.w64(at, sel)?;
                self.stats.selectors += 1;
            }
        }
        Ok(())
    }

    /// In a call frame section of an object with an address space, a pointer with no
    /// relocation holds an offset in that space: point it at where its target is now. The
    /// address of each kept FDE's function.
    fn frame_pointers(&mut self) -> Result<Vec<u64>, String> {
        let plan = self.plan;
        let mut covered = Vec::new();
        for (g, moved) in &plan.moved {
            let o = plan.first.partition_point(|f| f <= g) - 1;
            let (object, s) = (&plan.objects[o], &plan.objects[o].sections[g - plan.first[o]]);
            let mut done: Vec<u32> = plan.relocs(*g).iter().map(|q| q.at).collect();
            done.sort_unstable();
            let mut cies: Map<usize, frames::Cie> = Map::default();
            for rec in frames::records(&self.buf.0[s.at..s.at + s.size])? {
                let Some(c) = rec.cie else {
                    cies.insert(rec.start, frames::cie(&self.buf.0[s.at + rec.start..s.at + rec.start + rec.len])?);
                    continue;
                };
                let cie = *cies.get(&c).ok_or("an FDE before its CIE")?;
                let old = moved[moved.binary_search_by_key(&rec.start, |m| m.2).map_err(|_| "a call frame record the plan did not keep")?].0;
                let (func, lsda) = frames::pointers(&self.buf.0[s.at..s.at + s.size], &rec, &cie);
                for (n, (at, wide)) in std::iter::once(func).chain(lsda).enumerate() {
                    let field = s.at + at;
                    let read = |link: &Self| frames::read(&link.buf.0[..], field, wide).ok_or("a cut FDE");
                    if done.binary_search(&(at as u32)).is_err() {
                        let to = (s.addr + (old + at - rec.start) as u64).wrapping_add(read(self)? as u64);
                        let (t, off) = object.locate(to).ok_or("a call frame pointer into no loaded section")?;
                        let v = (self.addr(object.sections[t].at) + off) as i64 - self.addr(field) as i64;
                        if wide {
                            self.buf.w64(field, v as u64)?;
                        } else {
                            self.buf.w32(field, i32::try_from(v).map_err(|_| "a call frame pointer out of 32-bit reach")? as u32)?;
                        }
                    }
                    if n == 0 {
                        covered.push(self.addr(field).wrapping_add(read(self)? as u64));
                    }
                }
            }
        }
        covered.sort_unstable();
        Ok(covered)
    }

    /// The functions that a compact unwind entry says need unwind info and that have no FDE
    /// (`covered`): an FDE written from each one's compact encoding where the encoding says
    /// everything (ARM64 frame and frameless modes, no personality, no LSDA), and the count of
    /// those it cannot cover.
    fn compact(&mut self, covered: &[u64], out: &mut (Vec<u8>, Vec<usize>)) -> Result<usize, String> {
        let plan = self.plan;
        let mut missing = 0;
        for object in &plan.objects {
            let Some(c) = object.compact else { continue };
            let data = object.sections[c as usize].data.as_deref().unwrap_or(&[]);
            let mut list = Vec::new();
            object.relocs(c as usize, &mut list)?;
            for r in list.iter().filter(|r| r.at.is_multiple_of(32)) {
                let Some(entry) = data.get(r.at as usize..r.at as usize + 32) else { continue };
                let len = u32::from_le_bytes(entry[8..12].try_into().unwrap());
                let encoding = u32::from_le_bytes(entry[12..16].try_into().unwrap());
                // A frameless leaf with no stack needs nothing (ARM64 mode 2 with size 0).
                if encoding == 0 || (plan.arch == Arch::Aarch64 && encoding & 0x0f00_0000 == 0x0200_0000 && encoding & 0x00ff_f000 == 0) {
                    continue;
                }
                // The entry of a dropped function, or of one outside the image: nothing.
                let start = match r.target {
                    Target::Section(t) => Some((t, 0)),
                    Target::Symbol(i) => match object.symbols.get(i as usize).map(|s| s.def()) {
                        Some(Def::At(t, at)) => Some((t, at)),
                        _ => None,
                    },
                };
                let Some((t, at)) = start.filter(|(t, _)| object.sections[*t as usize].kind != Kind::Skip) else { continue };
                let new = (self.addr(object.sections[t as usize].at) + at).wrapping_add(r.addend as u64);
                if covered.binary_search(&new).is_ok() {
                    continue;
                }
                // A personality or an LSDA (a field with a value or a relocation) needs an FDE
                // with them: not written here.
                let extra = entry[16..32].iter().any(|b| *b != 0) || list.iter().any(|q| q.at == r.at + 16 || q.at == r.at + 24);
                match (plan.arch, extra) {
                    (Arch::Aarch64, false) => match frames::compact_fde(&mut out.0, encoding, new, len) {
                        Some(fde) => out.1.push(fde),
                        None => missing += 1,
                    },
                    _ => missing += 1,
                }
            }
        }
        Ok(missing)
    }

    /// The tables for the system's unwinder, the entries the host may look up, and the names
    /// of the functions.
    fn finish(mut self) -> Result<Linked, String> {
        let plan = self.plan;
        // The system searches the function table by address: sort the entries of all objects.
        let len = table_entry(plan.arch);
        let table = &mut self.buf.0[plan.table.0..plan.table.0 + plan.table.1 * len];
        let mut entries: Vec<Vec<u8>> = table.chunks_exact(len).map(|c| c.to_vec()).collect();
        entries.sort_by_key(|e| u32::from_le_bytes(e[..4].try_into().unwrap()));
        for (slot, entry) in table.chunks_exact_mut(len).zip(&entries) {
            slot.copy_from_slice(entry);
        }
        let mut covered = self.frame_pointers()?;
        covered.sort_unstable();
        let mut tables = Tables { pdata: plan.table, ..Tables::default() };
        for (_, s) in plan.sections().filter(|(_, s)| s.kind == Kind::Frames) {
            tables.eh_frames.push((s.at, s.size));
            // A section this loader could not split is registered whole, and counts as one.
            match frames::records(&self.buf.0[s.at..s.at + s.size]) {
                Ok(records) => tables.fdes.extend(records.iter().filter(|r| r.cie.is_some()).map(|r| s.at + r.start)),
                Err(_) => self.stats.unwind_entries += 1,
            }
        }
        self.stats.no_dwarf = self.compact(&covered, &mut tables.synthetic)?;
        self.stats.unwind_entries += tables.fdes.len() + tables.synthetic.1.len() + plan.table.1;

        // What the host may look up: the defined global symbols that are entries (what a
        // cdylib exports, `reach::entry`).
        let mut exports = HashMap::new();
        let here = |link: &Self, o: usize, s: &Symbol| match s.def() {
            Def::At(section, at) => Some((&plan.objects[o].sections[section as usize], at)).filter(|(t, _)| !matches!(t.kind, Kind::Skip | Kind::Tls)).map(|(t, at)| (t.kind, link.addr(t.at) + at)),
            _ => None,
        };
        for (name, &(o, i)) in &plan.globals {
            let c = plan.format.c_name(name);
            if crate::reach::entry(c) {
                if let Some((_, addr)) = here(&self, o as usize, &plan.objects[o as usize].symbols[i as usize]) {
                    exports.insert(c.to_string(), addr);
                }
            }
        }
        for (o, object) in plan.objects.iter().enumerate() {
            // A `catch` continuation lives in its function: it goes with it.
            tables.ehcont.extend(object.conts.iter().filter_map(|i| here(&self, o, object.symbols.get(*i as usize)?)).map(|h| h.1));
        }
        tables.ehcont.sort_unstable();
        tables.ehcont.dedup();
        // An image that can leave code running, or a pointer into itself, stays mapped: the
        // names it takes from outside tell (`outlives`), on every system.
        self.stats.pinned = plan.outside.iter().filter_map(|n| crate::outlives(plan.c_of(n.name))).min().map(str::to_string);
        let functions = plan
            .objects
            .iter()
            .enumerate()
            .flat_map(|(o, object)| object.symbols.iter().map(move |s| (o, s)))
            .filter(|(_, s)| s.is(FUNC))
            .filter_map(|(o, s)| here(&self, o, s).filter(|h| h.0 == Kind::Text).map(|h| (h.1, s.size as u64, plan.format.c_name(s.name))))
            .collect();
        Ok(Linked { exports, tables, functions, stats: self.stats })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directives::fixture;
    use crate::link::finds;

    /// The section of the symbol of object 0 whose name ends with `name`.
    fn home(plan: &Plan, name: &str) -> usize {
        plan.objects[0].symbols.iter().find_map(|s| if let (true, Def::At(t, _)) = (s.name.ends_with(name), s.def()) { Some(t as usize) } else { None }).unwrap()
    }

    fn kept(plan: &Plan, section: usize) -> bool {
        plan.objects[0].sections[section].kind != Kind::Skip
    }

    /// Every Rust and base-list name in "the runtime", every system name in "the grant's
    /// libraries", and a made-up selector for each name `sel_registerName` would register.
    struct Fake(Vec<String>, bool);

    impl Host for Fake {
        fn find(&mut self, _name: &str) -> Option<(u64, bool)> {
            Some((0x7000_0000_0000, true))
        }
        fn granted(&mut self, name: &str) -> Option<Result<u64, String>> {
            crate::caps::system_import(name, crate::System::Macos).then(|| {
                self.0.push(name.to_string());
                Ok(0x7100_0000_0000)
            })
        }
        fn selector(&mut self, name: &str) -> Option<u64> {
            self.1.then(|| 0x5e1_0000 + name.len() as u64)
        }
    }

    /// r7/H: rustc 1.97, `--crate-type lib --emit=obj -C opt-level=2 -C codegen-units=1` of: a
    /// `#[no_mangle] extern "C" fn probe_entry` that calls a helper and `kept_import`; a
    /// `pub fn unreached` (a Rust name, so no entry) that calls `dropped_import`; and a
    /// `#[used] static KEEP` that nothing names. One rule on the three formats; what marks
    /// `KEEP` as used is the format's own.
    #[test]
    fn keeps_what_the_entry_reaches() {
        for (system, c) in [("unknown-linux-gnu", ""), ("pc-windows-msvc", ""), ("apple-darwin", "_")] {
            for arch in ["x86_64", "aarch64"] {
                let file = format!("reach-{arch}-{system}.o");
                let mut bytes = fixture(&file);
                let plan = Plan::new(&[&bytes]).unwrap();
                let names: Vec<&str> = plan.undefined().collect();
                assert_eq!(names, [format!("{c}kept_import")], "{file}: an import of a dropped section is no import");
                // On Mach-O `unreached` lies between `helper` and `probe_entry` in one `__text`.
                let entry = home(&plan, "probe_entry");
                let unreached = home(&plan, "9unreached");
                assert!(kept(&plan, entry) && kept(&plan, home(&plan, "6helper")) && kept(&plan, home(&plan, "4KEEP")) && !kept(&plan, unreached), "{file}");
                let o = &plan.objects[0];
                match plan.format {
                    Format::Elf => {
                        // The object has three FDEs (the three functions). The FDE of
                        // `unreached` is taken out of `.eh_frame`; it did not keep its function.
                        let eh = o.sections.iter().find(|s| s.kind == Kind::Frames).unwrap();
                        let fdes = frames::records(eh.data.as_deref().unwrap()).unwrap().iter().filter(|r| r.cie.is_some()).count();
                        assert_eq!(fdes, 2, "{file}");
                    }
                    Format::Coff => {
                        // The `.pdata` and `.xdata` of a function are associative to it: they
                        // follow it, and did not keep it.
                        let unwind = |leader: usize| o.groups.iter().filter(move |g| g.0 as usize == leader).map(|g| g.1 as usize);
                        assert!(unwind(unreached).count() > 0 && unwind(unreached).all(|s| !kept(&plan, s)), "{file}");
                        assert!(unwind(entry).all(|s| kept(&plan, s)), "{file}");
                    }
                    Format::Macho => {
                        let linked = plan.write(0x1_0000_0000, 0x1_0000_0000 + plan.text as u64, &mut vec![0u8; plan.size()], &mut Fake(Vec::new(), false)).unwrap();
                        assert!(linked.exports.contains_key("probe_entry") && !linked.exports.keys().any(|k| k.ends_with("9unreached")), "{file}");
                    }
                }
                // Without the format's mark, nothing keeps `KEEP`.
                let keep = home(&plan, "4KEEP");
                match plan.format {
                    // `SHF_GNU_RETAIN` of its section.
                    Format::Elf => {
                        let at = u64::from_le_bytes(bytes[0x28..0x30].try_into().unwrap()) as usize + keep * u16::from_le_bytes(bytes[0x3a..0x3c].try_into().unwrap()) as usize + 8;
                        let flags = u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
                        assert!(flags & 0x20_0000 != 0);
                        bytes[at..at + 8].copy_from_slice(&(flags & !0x20_0000).to_le_bytes());
                    }
                    // `/INCLUDE:` in `.drectve` (the name in it changed).
                    Format::Coff => {
                        let at = bytes.windows(9).position(|w| w == b"/INCLUDE:").unwrap();
                        bytes[at + 9] = b'X';
                    }
                    // `N_NO_DEAD_STRIP` of its symbol.
                    Format::Macho => {
                        let symtab = {
                            let (mut at, mut found) = (32, None);
                            for _ in 0..u32::from_le_bytes(bytes[16..20].try_into().unwrap()) {
                                let cmd = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
                                if cmd == 2 {
                                    found = Some(u32::from_le_bytes(bytes[at + 8..at + 12].try_into().unwrap()) as usize);
                                }
                                at += u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
                            }
                            found.unwrap()
                        };
                        let index = plan.objects[0].symbols.iter().position(|s| s.name.ends_with("4KEEP")).unwrap();
                        let desc = symtab + index * 16 + 6;
                        assert!(bytes[desc] & 0x20 != 0);
                        bytes[desc] &= !0x20;
                    }
                }
                let plan = Plan::new(&[&bytes]).unwrap();
                assert!(!kept(&plan, home(&plan, "4KEEP")), "{file}");
            }
        }
    }

    /// Each zone of an AArch64 ELF image starts on a 64 KiB boundary (any page size of Linux
    /// there), an x86-64 image's on 4 KiB. The objects: a node file with read-only data (`#[used]`).
    #[test]
    fn zones_on_the_largest_page() {
        for (file, grain) in [("used-elf-a64.o", 0x1_0000), ("used-elf.o", 0x1000)] {
            let bytes = fixture(file);
            let plan = Plan::new(&[&bytes]).unwrap();
            assert!(plan.text > 0 && plan.ro > 0, "{file}: text {} ro {}", plan.text, plan.ro);
            assert!(plan.text.is_multiple_of(grain) && plan.ro.is_multiple_of(grain) && plan.rw.is_multiple_of(grain), "{file}: text {} ro {} rw {}", plan.text, plan.ro, plan.rw);
        }
    }

    /// rustc 1.97 for aarch64-apple-darwin, objc2 0.6 with `unstable-static-sel` and
    /// `unstable-static-class`: `class!(CBCentralManager)`, `sel!(new)`, `sel!(state)`,
    /// `sel!(description)` in one function. The object has `__objc_selrefs`, `__objc_classrefs`
    /// and `__objc_imageinfo`.
    #[test]
    fn objc_static_references() {
        // r7/H: the two functions have Rust names, so no entry reaches them and they are dropped.
        // The selector and class slots are `#[used]` (`N_NO_DEAD_STRIP`): kept, as by
        // `ld -dead_strip`, with the selector names they point at.
        let object = fixture("objc-static-macho.o");
        let plan = Plan::new(&[&object]).unwrap();
        let mut host = Fake(Vec::new(), true);
        let linked = plan.write(0x1_0000_0000, 0x1_0000_0000 + plan.text as u64, &mut vec![0u8; plan.size()], &mut host).unwrap();
        assert_eq!(linked.stats.selectors, 2);
        assert!(linked.stats.dropped > 0 && !host.0.iter().any(|n| n == "objc_msgSend"), "{:?}", host.0);
        assert!(!linked.exports.contains_key("_RNvCs33PhmKkeuaL_2oc5state"));
        // `state` renamed to an unmangled name (same length): an entry, which reaches the rest.
        let mut object = object.clone();
        let name = b"__RNvCs33PhmKkeuaL_2oc5state\0";
        let at = object.windows(name.len()).position(|w| w == name).unwrap();
        object[at + 1] = b'p';
        let plan = Plan::new(&[&object]).unwrap();
        let (text, data) = (0x1_0000_0000u64, 0x1_0000_0000u64 + plan.text as u64);
        let mut image = vec![0u8; plan.size()];
        let mut host = Fake(Vec::new(), true);
        let linked = plan.write(text, data, &mut image, &mut host).unwrap();
        assert_eq!(linked.stats.selectors, 2, "two selector slots (16 bytes of `__objc_selrefs`)");
        assert!(host.0.iter().any(|n| n == "OBJC_CLASS_$_CBCentralManager"), "the class reference is a system name: {:?}", host.0);
        assert!(host.0.iter().any(|n| n == "objc_msgSend"));
        // Without a library that registers selectors the image is refused, by name.
        let why = plan.write(text, data, &mut vec![0u8; plan.size()], &mut Fake(Vec::new(), false)).map(|_| ()).unwrap_err();
        assert!(why.contains("Objective-C selector") && why.contains("libobjc"), "{why}");
        // The same object with its selector section renamed `__objc_catlist` (same length): a
        // category written into the object, which only dyld's image registration reads.
        let mut catlist = object.clone();
        let at = catlist.windows(14).position(|w| w == b"__objc_selrefs").unwrap();
        catlist[at..at + 14].copy_from_slice(b"__objc_catlist");
        assert!(Plan::new(&[&catlist]).map(|_| ()).unwrap_err().contains("statically"));
    }

    /// rustc 1.97, `windows-sys` 0.61 (`raw-dylib`), for x86-64 and ARM64: one function that calls
    /// `midiInGetNumDevs` and `WSAGetLastError`, and the import records of the windows-sys rlib
    /// that declare them. Each `__imp_` slot gets the export of the DLL its record names.
    #[test]
    fn import_records_bind() {
        let records = [
            ("x86_64", "0000ffff00006486000000001b000000000004006d696469496e4765744e756d446576730077696e6d6d2e646c6c00", "0000ffff00006486000000001b000000000004005753414765744c6173744572726f72007773325f33322e646c6c00"),
            ("aarch64", "0000ffff000064aa000000001b000000000004006d696469496e4765744e756d446576730077696e6d6d2e646c6c00", "0000ffff000064aa000000001b000000000004005753414765744c6173744572726f72007773325f33322e646c6c00"),
        ];
        let hex = |t: &str| (0..t.len()).step_by(2).map(|i| u8::from_str_radix(&t[i..i + 2], 16).unwrap()).collect::<Vec<u8>>();
        for (arch, midi, wsa) in records {
            let object = fixture(&format!("winmm-coff-{arch}.o"));
            let plan = Plan::new(&[&object]).unwrap();
            let mut names: Vec<&str> = plan.undefined().collect();
            names.sort();
            assert_eq!(names, ["__imp_WSAGetLastError", "__imp_midiInGetNumDevs"], "{arch}");
            assert!(names.iter().all(|n| crate::caps::system_import(crate::caps::undecorate(n, crate::System::Windows), crate::System::Windows)));
            let imports: Vec<crate::archive::Import> = [midi, wsa].iter().map(|r| crate::archive::short_import(&hex(r)).unwrap().unwrap()).collect();
            // A made-up base address for each DLL; the export lies at its base plus the name's length.
            let dll_base = |dll: &str| if dll == "winmm.dll" { 0x7ff0_0000_0000u64 } else { 0x7ff1_0000_0000 };
            // The names are of the system class: the grant's libraries answer for them.
            struct Granted<F>(F);
            impl<F: FnMut(&str) -> Option<u64>> Host for Granted<F> {
                fn find(&mut self, _name: &str) -> Option<(u64, bool)> {
                    None
                }
                fn granted(&mut self, name: &str) -> Option<Result<u64, String>> {
                    Some((self.0)(name).ok_or_else(|| format!("`{name}` is in none of the libraries")))
                }
            }
            let mut find = Granted(|name: &str| imports.iter().find(|i| i.symbol == name).map(|i| dll_base(&i.dll) + name.len() as u64));
            let mut image = vec![0u8; plan.size()];
            plan.write(0x1_4000_0000, 0x1_4000_0000 + plan.text as u64, &mut image, &mut find).unwrap();
            let mut cells = 0;
            for (&(bound, _), &slot) in &plan.got {
                let Bound::Outside(n) = bound else { panic!("{arch}: a slot of {bound:?}") };
                let at = plan.got_at + slot * 8;
                let value = u64::from_le_bytes(image[at..at + 8].try_into().unwrap());
                let bare = &plan.outside[n as usize].name["__imp_".len()..];
                let want = if bare == "midiInGetNumDevs" { 0x7ff0_0000_0000 } else { 0x7ff1_0000_0000 } + bare.len() as u64;
                assert_eq!(value, want, "{arch} {bare}");
                cells += 1;
            }
            assert_eq!(cells, 2, "{arch}");
            // With no record and no DLL for a name, the link fails by name.
            let why = plan.write(0x1_4000_0000, 0x1_4000_0000 + plan.text as u64, &mut vec![0u8; plan.size()], &mut finds(|_| None)).map(|_| ()).unwrap_err();
            assert!(why.contains("WSAGetLastError") || why.contains("midiInGetNumDevs"), "{why}");
        }
    }

    const MACHINE_AMD64: u16 = 0x8664;
    const MACHINE_ARM64: u16 = 0xaa64;
    const CLASS_EXTERNAL: u8 = 2;
    const CLASS_STATIC: u8 = 3;
    /// Code, readable, executable, aligned to 4.
    const TEXT: u32 = 0x20 | 0x2000_0000 | 0x4000_0000 | 0x30_0000;
    const DATA: u32 = 0x40 | 0x4000_0000 | 0x8000_0000 | 0x40_0000;
    /// rustc's import cell: a writable COMDAT section of eight bytes.
    const CELL: u32 = DATA | 0x1000;
    /// x86-64: `ADDR64`, `ADDR32NB`, `REL32`, `SECREL`. ARM64: `BRANCH26`, `SECREL`, `ADDR64`, `REL32`.
    const X64: [u16; 4] = [1, 3, 4, 0xb];
    const A64: [u16; 4] = [3, 8, 0xe, 0x11];

    /// One section of a made-up COFF object: name, characteristics, bytes, relocations
    /// (offset, symbol index, type).
    struct Sec<'s>(&'s str, u32, &'s [u8], &'s [(u32, u32, u16)]);

    /// A COFF object of `sections` and `symbols` (name, 1-based section or 0, storage class).
    fn object(machine: u16, sections: &[Sec], symbols: &[(&str, i16, u8)]) -> Vec<u8> {
        let mut at = 20 + 40 * sections.len();
        let mut head = Vec::new();
        let mut body = Vec::new();
        for Sec(name, flags, data, relocs) in sections {
            let mut raw = [0u8; 8];
            raw[..name.len()].copy_from_slice(name.as_bytes());
            head.extend(raw);
            let reloc_at = at + data.len();
            for v in [0u32, 0, data.len() as u32, at as u32, if relocs.is_empty() { 0 } else { reloc_at as u32 }, 0] {
                head.extend(v.to_le_bytes());
            }
            head.extend((relocs.len() as u16).to_le_bytes());
            head.extend(0u16.to_le_bytes());
            head.extend(flags.to_le_bytes());
            body.extend(*data);
            for (va, symbol, kind) in *relocs {
                body.extend(va.to_le_bytes());
                body.extend(symbol.to_le_bytes());
                body.extend(kind.to_le_bytes());
            }
            at = reloc_at + relocs.len() * 10;
        }
        let mut strings = Vec::new();
        let mut table = Vec::new();
        for (name, section, class) in symbols {
            if name.len() <= 8 {
                let mut raw = [0u8; 8];
                raw[..name.len()].copy_from_slice(name.as_bytes());
                table.extend(raw);
            } else {
                table.extend(0u32.to_le_bytes());
                table.extend((4 + strings.len() as u32).to_le_bytes());
                strings.extend(name.as_bytes());
                strings.push(0);
            }
            table.extend(0u32.to_le_bytes());
            table.extend(section.to_le_bytes());
            table.extend(0u16.to_le_bytes());
            table.push(*class);
            table.push(0);
        }
        let mut o = Vec::new();
        o.extend(machine.to_le_bytes());
        o.extend((sections.len() as u16).to_le_bytes());
        o.extend(0u32.to_le_bytes());
        o.extend((at as u32).to_le_bytes());
        o.extend((symbols.len() as u32).to_le_bytes());
        o.extend(0u32.to_le_bytes());
        o.extend(head);
        o.extend(body);
        o.extend(table);
        o.extend((4 + strings.len() as u32).to_le_bytes());
        o.extend(strings);
        o
    }

    /// One ARM64 COFF object: `entry` is `bl rt_fn; ret`, and `rt_fn` is a function of the runtime.
    fn call_object() -> Vec<u8> {
        object(MACHINE_ARM64, &[Sec(".text", TEXT, &[0x00, 0x00, 0x00, 0x94, 0xc0, 0x03, 0x5f, 0xd6], &[(0, 1, A64[0])])], &[(".text", 1, CLASS_STATIC), ("rt_fn", 0, CLASS_EXTERNAL), ("entry", 1, CLASS_EXTERNAL)])
    }

    /// Where the placement puts an image of `len` bytes for a runtime library of 6 MiB at
    /// `rt`, in an address space that is free but for that library: the first hole of the
    /// nearest window, as `os::reserve` asks Windows.
    fn place(arch: Arch, rt: usize, len: usize, far: bool) -> usize {
        let modules = [(rt, 0x60_0000)];
        let mut region = |at: usize| Some(if at < rt { (0, rt, true) } else if at < rt + 0x60_0000 { (rt, 0x60_0000, false) } else { (rt + 0x60_0000, usize::MAX / 2, true) });
        let mut take = Some;
        crate::image::windows(arch, far).iter().find_map(|reach| crate::image::reserve_within(&modules, len, *reach, &mut region, &mut take)).expect("a hole")
    }

    /// Link `object` at `base` with `host`: the link's answer and the image.
    fn link_at(object: &[u8], base: u64, host: &mut dyn Host) -> (Result<Linked, String>, Vec<u8>) {
        let plan = Plan::new(&[object]).expect("the plan");
        let mut image = vec![0u8; plan.size()];
        (plan.write(base, base + plan.text as u64, &mut image, host), image)
    }

    /// Link the call object at `base` against `rt_fn` at `target`: the stubs it needed and the
    /// address its `bl` reaches.
    fn link(base: u64, target: u64) -> (usize, u64) {
        let (linked, image) = link_at(&call_object(), base, &mut finds(|name| (name == "rt_fn").then_some((target, true))));
        let linked = linked.expect("the link");
        let entry = linked.exports["entry"];
        let insn = u32::from_le_bytes(image[(entry - base) as usize..][..4].try_into().unwrap());
        let words = (((insn & 0x03ff_ffff) << 6) as i32 >> 6) as i64;
        (linked.stats.stubs, (entry as i64 + words * 4) as u64)
    }

    /// ARM64: the image lies within the reach of `BL` of the whole runtime library, so a call
    /// into the runtime is direct. Before round 5 the window was 1.75 GiB from its low end,
    /// and every call went through a veneer (run 13: 49 stubs for the probe node).
    #[test]
    fn arm64_calls_into_the_runtime_are_direct() {
        let rt = 0x7ffa_4000_0000usize;
        let target = rt as u64 + 0x5f_0000;
        let base = place(Arch::Aarch64, rt, 0x1_0000, false);
        assert!(base.abs_diff(rt) <= crate::call_reach(Arch::Aarch64), "the image is {} MiB from the runtime", base.abs_diff(rt) >> 20);
        assert_eq!(link(base as u64, target), (0, target), "a direct `bl` to the runtime");
        // The broken variant the bench keeps: the widest window alone, a veneer for each call.
        let far = place(Arch::Aarch64, rt, 0x1_0000, true);
        let (stubs, reached) = link(far as u64, target);
        assert_eq!(stubs, 1);
        assert_ne!(reached, target, "the call lands on the veneer");
    }

    /// r9/Q (run 48258434283): zig's C objects name an undefined function with no function
    /// type, and LLVM ends a function with a conditional tail call (`jne free`). A `call`, a
    /// `jmp` and a conditional jump to a name more than 2 GiB away go through one stub; a data
    /// address of it (`lea`) is refused.
    #[test]
    fn x86_64_branches_to_a_far_name_take_a_stub() {
        let far = 0x1000_0000u64;
        let base = 0x7ff8_1000_0000u64;
        let link = |code: &[u8], sites: &[u32]| {
            let relocs: Vec<(u32, u32, u16)> = sites.iter().map(|at| (*at, 1, X64[2])).collect();
            let object = object(MACHINE_AMD64, &[Sec(".text", TEXT, code, &relocs)], &[("entry", 1, CLASS_EXTERNAL), ("free", 0, CLASS_EXTERNAL)]);
            let (linked, image) = link_at(&object, base, &mut finds(|name| (name == "free").then_some((far, false))));
            linked.map(|l| (l.stats.stubs, image))
        };
        // jne free; call free; jmp free
        let code = [0x0f, 0x85, 0, 0, 0, 0, 0xe8, 0, 0, 0, 0, 0xe9, 0, 0, 0, 0];
        let (stubs, image) = link(&code, &[2, 7, 12]).expect("three branches link");
        assert_eq!(stubs, 1);
        let reached: Vec<u64> = [2usize, 7, 12].iter().map(|at| (base as i64 + *at as i64 + 4 + i32::from_le_bytes(image[*at..*at + 4].try_into().unwrap()) as i64) as u64).collect();
        assert!(reached.iter().all(|r| *r == reached[0] && *r != far), "each branch lands on the one stub: {reached:x?}");
        let stub = (reached[0] - base) as usize;
        assert_eq!(u64::from_le_bytes(image[stub + 8..stub + 16].try_into().unwrap()), far, "the stub jumps to `free`");
        // lea rax, [rip + free]: an address of data must be in reach.
        let err = link(&[0x48, 0x8d, 0x05, 0, 0, 0, 0], &[3]).map(|_| ()).unwrap_err();
        assert!(err.contains("not a call target"), "{err}");
    }

    /// r16/L: a name of the runtime that the image's place does not reach is refused with the
    /// one text of no room in reach, on both processors: x86-64 `lea` (2 GiB) and ARM64 `adrp`
    /// (4 GiB). The broken variant, the relocation's own text, is what macOS and Linux answered
    /// before (run 48820517852: `ltmp2` is out of reach of the instruction).
    #[test]
    fn a_runtime_name_out_of_reach_is_no_room() {
        let far = 0x1000_0000u64;
        let base = 0x7ff8_1000_0000u64;
        let x64 = object(MACHINE_AMD64, &[Sec(".text", TEXT, &[0x48, 0x8d, 0x05, 0, 0, 0, 0], &[(3, 1, X64[2])])], &[("entry", 1, CLASS_EXTERNAL), ("free", 0, CLASS_EXTERNAL)]);
        // adrp x0, free
        let a64 = object(MACHINE_ARM64, &[Sec(".text", TEXT, &0x9000_0000u32.to_le_bytes(), &[(0, 1, 4)])], &[("entry", 1, CLASS_EXTERNAL), ("free", 0, CLASS_EXTERNAL)]);
        for object in [x64, a64] {
            let (linked, _) = link_at(&object, base, &mut finds(|name| (name == "free").then_some((far, false))));
            let why = linked.map(|_| ()).unwrap_err();
            assert!(why.contains(UNREACHED), "{why}");
            assert_eq!(crate::image::reached(why, 4096), crate::image::no_room(4096));
        }
        // Any other refusal of a link stays as it is.
        assert_eq!(crate::image::reached("`x` is out of reach inside the image".into(), 4096), "`x` is out of reach inside the image");
    }

    /// r9/Q: `cl.exe` names the image's base for a table it indexes (`lea rcx, __ImageBase`). The
    /// loader defines it: it is no undefined name, and the reference reads the base.
    #[test]
    fn the_image_base_is_the_loaders_own_name() {
        let base = 0x7ff8_1000_0000u64;
        // lea rcx, [rip + __ImageBase]
        let code = [0x48, 0x8d, 0x0d, 0, 0, 0, 0];
        let object = object(MACHINE_AMD64, &[Sec(".text", TEXT, &code, &[(3, 1, X64[2])])], &[("entry", 1, CLASS_EXTERNAL), ("__ImageBase", 0, CLASS_EXTERNAL)]);
        assert_eq!(Plan::new(&[&object]).expect("the plan").undefined().collect::<Vec<_>>(), Vec::<&str>::new());
        let (linked, image) = link_at(&object, base, &mut finds(|_| None));
        linked.expect("the image");
        assert_eq!(base as i64 + 7 + i32::from_le_bytes(image[3..7].try_into().unwrap()) as i64, base as i64);
    }

    /// r9/Q: an image-relative field with a negative addend (`cl.exe`'s index into a table, run
    /// 48263204345) adds in its 32 bits.
    #[test]
    fn an_image_relative_field_takes_a_negative_addend() {
        let base = 0x7ff8_1000_0000u64;
        // mov rax, [rax + rcx*8 + imagerel(table) - 8]
        let code = [0x48, 0x8b, 0x84, 0xc8, 0xf8, 0xff, 0xff, 0xff];
        let table = [7u8; 32];
        let object = object(
            MACHINE_AMD64,
            &[Sec(".text", TEXT, &code, &[(4, 1, X64[1])]), Sec(".rdata", 0x40 | 0x4000_0000 | 0x40_0000, &table, &[])],
            &[("entry", 1, CLASS_EXTERNAL), ("table", 2, CLASS_EXTERNAL)],
        );
        let (linked, image) = link_at(&object, base, &mut finds(|_| None));
        linked.expect("the image");
        let field = u32::from_le_bytes(image[4..8].try_into().unwrap());
        let table_at = image.windows(32).position(|w| w == table).expect("the table is loaded") as u32;
        assert_eq!(field, table_at.wrapping_sub(8));
    }

    /// x86-64 keeps its one window: a `rel32` call reaches 2 GiB, so the image placed there
    /// already calls the runtime directly.
    #[test]
    fn x86_64_keeps_its_window() {
        assert_eq!(crate::image::windows(Arch::X86_64, false), &[0x7000_0000]);
        let rt = 0x7ffa_4000_0000usize;
        assert!(place(Arch::X86_64, rt, 0x1_0000, false).abs_diff(rt) <= crate::call_reach(Arch::X86_64));
    }

    const X: &str = "_RNvNCNKNvCs1if6D3Wy9sF_4zdep4MINE0s_023___RUST_STD_INTERNAL_VAL";

    /// The objects of a dependency crate's rlib with one `thread_local!`, as rustc writes them for
    /// Windows (run 25; `zdep`): the access, the data, and rustc's import cell `__imp_X` = `&X`.
    /// `native`: `X` in `.tls$`, read by a section-relative offset. Emulated: the data is
    /// `__emutls_v.X` and the cell names `X`, which nothing defines. `used`: a loaded section
    /// also names the cell (the control: the cell is read, so the old rules apply to it).
    fn dep_tls(arch: Arch, native: bool, used: bool) -> Vec<u8> {
        let (machine, secrel, rel32, addr64) = match arch {
            Arch::X86_64 => (MACHINE_AMD64, X64[3], X64[2], X64[0]),
            Arch::Aarch64 => (MACHINE_ARM64, A64[1], A64[3], A64[2]),
        };
        let imp = format!("__imp_{X}");
        let control = format!("__emutls_v.{X}");
        // The access (a section-relative offset of `X`, or a pc-relative address of the control
        // variable), the cell's `&X`, and the control's read of the cell.
        // r7/H: with `used`, the entry's code also names the reader (index 3 or 4, `reader`), so
        // the reader is reached and kept; an unreached reader is dropped like any section.
        let reader = if native { 3 } else { 4 };
        let mut access = vec![(0, if native { 0 } else { 2 }, if native { secrel } else { rel32 })];
        if used {
            access.push((4, reader, rel32));
        }
        let (cell, user) = ([(0, 0, addr64)], [(0, 1, addr64)]);
        let mut sections = vec![Sec(".text", TEXT, &[0; 8], &access)];
        let mut symbols: Vec<(&str, i16, u8)> = if native {
            sections.push(Sec(".tls$", DATA, &[0; 4], &[]));
            vec![(X, 2, CLASS_EXTERNAL), (&imp, 3, CLASS_EXTERNAL), ("entry", 1, CLASS_EXTERNAL)]
        } else {
            sections.push(Sec(".data", DATA, &[0; 32], &[]));
            vec![(X, 0, CLASS_EXTERNAL), (&imp, 3, CLASS_EXTERNAL), (&control, 2, CLASS_EXTERNAL), ("entry", 1, CLASS_EXTERNAL)]
        };
        if used {
            symbols.push(("reader", 4, CLASS_STATIC));
        }
        sections.push(Sec(".data", CELL, &[0; 8], &cell));
        if used {
            sections.push(Sec(".rdata", 0x40 | 0x4000_0000 | 0x40_0000, &[0; 8], &user));
        }
        object(machine, &sections, &symbols)
    }

    /// A host with a place in the arena of Windows, where nothing outside the image resolves.
    struct Arena;

    impl Host for Arena {
        fn find(&mut self, _name: &str) -> Option<(u64, bool)> {
            None
        }
        fn tls_block(&mut self, _template: &[u8], _at: u64, _align: usize) -> Result<Block, String> {
            Ok(Block::Index(7, 0x40))
        }
    }

    /// Plan and link at a made-up base, with a place in the arena; nothing outside the image
    /// resolves. The undefined names and the link's answer.
    fn dry(object: &[u8]) -> (Vec<String>, Result<Stats, String>) {
        let undefined = Plan::new(&[object]).expect("the plan").undefined().map(str::to_string).collect();
        (undefined, link_at(object, 0x7ff8_1000_0000, &mut Arena).0.map(|l| l.stats))
    }

    /// Run 25: a dependency's `thread_local!` in an rlib. Native model: rustc's import cell of
    /// the thread-local carries an absolute relocation to it ("relocation type 0xe against the
    /// thread-local"); emulated: the cell names `X`, and the gate saw `zdep::MINE::...` as
    /// unknown. No code reads the cell, so it is not loaded, on x86-64 and on ARM64.
    #[test]
    fn a_dependency_thread_local_links() {
        let mut got = Vec::new();
        for arch in [Arch::X86_64, Arch::Aarch64] {
            let (undefined, linked) = dry(&dep_tls(arch, true, false));
            got.push(format!("{arch:?} native: undefined {undefined:?}, link {:?}", linked.map(|s| s.tls)));
            let object = dep_tls(arch, false, false);
            let (undefined, linked) = dry(&object);
            let gate = crate::caps::inspect(&[&object]).expect("the report").refusal(crate::caps::Caps::NONE);
            got.push(format!("{arch:?} emulated: undefined {undefined:?}, link {:?}, gate {gate:?}", linked.map(|s| s.tls)));
        }
        let want = ["X86_64 native: undefined [], link Ok(4)", "X86_64 emulated: undefined [], link Ok(0), gate None", "Aarch64 native: undefined [], link Ok(4)", "Aarch64 emulated: undefined [], link Ok(0), gate None"];
        assert_eq!(got, want);
    }

    /// The control: a loaded section names the cell, so the cell stays and the rules hold. A
    /// thread-local's address as data is refused; the name the emulated cell asks for is unknown.
    #[test]
    fn a_read_cell_of_a_thread_local_is_refused() {
        for arch in [Arch::X86_64, Arch::Aarch64] {
            let (_, linked) = dry(&dep_tls(arch, true, true));
            let why = linked.expect_err("the native cell in use");
            assert!(why.contains("is a thread-local, used as an address"), "{arch:?}: {why}");
            let object = dep_tls(arch, false, true);
            let (undefined, _) = dry(&object);
            assert_eq!(undefined, vec![X.to_string()], "{arch:?} emulated");
            let why = crate::caps::inspect(&[&object]).expect("the report").refusal(crate::caps::Caps::grantable()).expect("a refusal");
            assert!(why.contains("unknown"), "{arch:?}: {why}");
        }
    }
}
