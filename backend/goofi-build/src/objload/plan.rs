//! The one pipeline from the objects of a crate to the bytes of its image, for every format:
//! bind the names ([`Plan::new`]: one duplicate rule), lay every loaded section out (one
//! layout), and apply the relocations for an address ([`Plan::write`]: one loop, one patch for
//! each fix). No section is dropped: the objects of one crate hold little that no entry reaches.
//!
//! `Plan` is plain byte work. Memory, page protection and the unwinder's registry are the
//! system's part (`os`).
//!
//! One image is one crate: the objects of its codegen units, linked together, in three zones:
//! text (with the far jumps), read-only data (with the unwind tables, the pointer slots and the
//! descriptors of the runtime's thread-locals), writable data.

use std::collections::HashMap;

use crate::objload::frames;
use crate::objload::image::{Linked, Tables};
use crate::objload::link::{self, Host, Var};
use crate::objload::model::{self, Def, Fix, Format, Kind, Object, Reloc, Section, Symbol, Target, GLOBAL, NO, REPEAT, WEAK};
use crate::objload::{a64, up, Arch, Buf};

/// One far jump: on x86-64 `jmp *2(%rip); ud2; .quad target`, on AArch64 `ldr x16, #8; br
/// x16; .quad target`. A call out of reach, or an unwind handler of the runtime, goes through
/// one.
const STUB: usize = 16;

/// The words of a refusal of a name of the runtime that the image's place does not reach: a
/// fact of where the system put the image, not of its objects. `image::load_plan` answers it
/// with the one refusal of no room in reach (`image::no_room`), on every system.
pub(crate) const UNREACHED: &str = "of the runtime is out of reach of the image";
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
    /// The image's base.
    Base,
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

/// Give `key` the next number of `map`, once.
fn add<K: std::hash::Hash + Eq>(map: &mut HashMap<K, usize>, key: K) -> usize {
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

/// The objects with every name bound and every loaded section placed: what the image needs
/// before memory exists.
pub struct Plan<'a> {
    pub format: Format,
    pub arch: Arch,
    objects: Vec<Object<'a>>,
    /// The number of each object's section 0 among all sections.
    first: Vec<usize>,
    /// The relocations of the loaded sections in one list, and each section's part of it
    /// (start, count) by its number.
    relocs: Vec<Reloc>,
    spans: Vec<(u32, u32)>,
    /// Every global definition, name to (object, symbol): the first one, which is the copy a
    /// linker keeps of a definition that may repeat.
    globals: HashMap<&'a str, (u32, u32)>,
    /// What each symbol a kept relocation names is, by object and symbol.
    /// What each name that no object defines is, in the order the relocations bind them
    /// (`Symbol::note` holds the place).
    bound: Vec<Bound>,
    outside: Vec<Outside<'a>>,
    /// The pointer slots: of a symbol's address, or (`true`) of its thread-local descriptor's.
    got: HashMap<(Bound, bool), usize>,
    /// ELF: the descriptor of a thread-local of the runtime: on x86-64 the pair `__tls_get_addr` takes (16 bytes),
    /// on AArch64 a TLS descriptor and its pair (32 bytes).
    pairs: HashMap<Bound, usize>,
    /// The outside names a far jump may be needed for.
    far: HashMap<u32, usize>,
    pub text: usize,
    pub ro: usize,
    pub rw: usize,
    stubs_at: usize,
    /// The joined function table: its offset and its entries.
    table: (usize, usize),
    got_at: usize,
    pairs_at: usize,
}

/// The definition the plan noted for the name of `s`: its object and what it is.
fn noted(objects: &[Object], s: &Symbol) -> Option<(usize, Def)> {
    let (o2, i2) = s.note.get();
    (o2 != 0 && o2 != NO).then(|| (o2 as usize - 1, objects[o2 as usize - 1].symbols[i2 as usize].def))
}

/// The first definition among the objects of the name of `s`, a global or undefined symbol: its
/// object and what it is. The name is looked up once; the symbol keeps the answer.
fn definer(objects: &[Object], globals: &HashMap<&str, (u32, u32)>, s: &Symbol) -> Option<(usize, Def)> {
    if s.note.get().0 == 0 {
        s.note.set(globals.get(s.name).map_or((NO, 0), |&(o2, i2)| (o2 + 1, i2)));
    }
    noted(objects, s)
}

/// The objects, the number of each one's section 0, and the global definitions.
type Parsed<'a> = (Vec<Object<'a>>, Vec<usize>, HashMap<&'a str, (u32, u32)>);

/// The one rule on code that runs with no call, for every format: the object is refused.
fn no_constructor(object: Object) -> Result<Object, String> {
    match object.runs {
        Some(s) => Err(format!("the object has section `{}`: code that runs at load or exit is refused", object.sections[s as usize].title())),
        None => Ok(object),
    }
}

/// Read the objects and bind the global names. The one duplicate rule: a name defined twice
/// is refused, as a linker refuses it (two crates that claim one symbol, or one crate given
/// twice), unless one of the two definitions may repeat; then the first is the one kept.
fn parse_all<'a>(files: &[&'a [u8]]) -> Result<Parsed<'a>, String> {
    let objects = files.iter().map(|f| model::read(f).and_then(no_constructor)).collect::<Result<Vec<_>, _>>()?;
    let head = objects.first().ok_or("no object")?;
    if objects.iter().any(|o| o.arch != head.arch || o.format != head.format) {
        return Err("the objects are for two processors".into());
    }
    let (mut first, mut n) = (Vec::with_capacity(objects.len()), 0);
    let mut globals: HashMap<&str, (u32, u32)> = HashMap::default();
    for (o, object) in objects.iter().enumerate() {
        first.push(n);
        n += object.sections.len();
        for (i, s) in object.symbols.iter().enumerate() {
            match s.def {
                Def::At(..) | Def::Absolute if s.is(GLOBAL) => {
                    let (o2, i2) = *globals.entry(s.name).or_insert((o as u32, i as u32));
                    if (o2, i2) != (o as u32, i as u32) && !s.is(REPEAT) && !objects[o2 as usize].symbols[i2 as usize].is(REPEAT) {
                        return Err(format!("the symbol `{}` is defined twice (objects {o2} and {o})", s.name));
                    }
                    s.note.set((o2 + 1, i2));
                }
                _ => {}
            }
        }
    }
    Ok((objects, first, globals))
}

impl<'a> Plan<'a> {
    pub fn new(files: &[&'a [u8]]) -> Result<Plan<'a>, String> {
        let (objects, first, globals) = parse_all(files)?;
        let (format, arch) = (objects[0].format, objects[0].arch);
        let mut plan = Plan {
            format,
            arch,
            objects,
            first,
            relocs: Vec::new(),
            spans: Vec::new(),
            globals,
            bound: Vec::new(),
            outside: Vec::new(),
            got: HashMap::default(),
            pairs: HashMap::default(),
            far: HashMap::default(),
            text: 0,
            ro: 0,
            rw: 0,
            stubs_at: 0,
            table: (0, 0),
            got_at: 0,
            pairs_at: 0,
        };
        plan.collect()?;
        plan.bind()?;
        plan.place()?;
        Ok(plan)
    }

    /// The relocations of section `g`.
    fn relocs(&self, g: usize) -> &[Reloc] {
        let (start, n) = self.spans[g];
        &self.relocs[start as usize..][..n as usize]
    }

    /// Read the relocations of every loaded section.
    fn collect(&mut self) -> Result<(), String> {
        for object in &self.objects {
            for (i, s) in object.sections.iter().enumerate() {
                let start = self.relocs.len();
                if s.kind != Kind::Skip {
                    object.relocs(i, &mut self.relocs)?;
                }
                self.spans.push((start as u32, (self.relocs.len() - start) as u32));
            }
        }
        Ok(())
    }

    /// What symbol `sym` of object `o` is: its own definition for a local, the first definition
    /// among the objects for a global, else a name the image answers itself, a pointer cell,
    /// or a name to find outside. A fallback is bound with its symbol.
    fn bind_symbol(&mut self, index: &mut HashMap<&'a str, u32>, o: usize, sym: usize) -> Result<Bound, String> {
        let s = &self.objects[o].symbols[sym];
        match s.note.get() {
            (0, _) => match s.def {
                Def::None => return Err("a relocation names no symbol".into()),
                Def::At(..) | Def::Absolute if !s.is(GLOBAL) => return Ok(Bound::of(o, s.def)),
                _ => {}
            },
            (NO, n @ 1..) => return Ok(self.bound[n as usize - 1]),
            _ => {}
        }
        let defined = |plan: &Plan, name: &str| plan.globals.get(name).map(|&(o2, i2)| Bound::of(o2 as usize, plan.objects[o2 as usize].symbols[i2 as usize].def));
        if let Some((o2, def)) = definer(&self.objects, &self.globals, s) {
            return Ok(Bound::of(o2, def));
        }
        let (name, alt, weak) = (s.name, s.alt, s.is(WEAK));
        let mut outside = |plan: &mut Plan<'a>, name: &'a str| {
            let n = *index.entry(name).or_insert(plan.outside.len() as u32);
            if n as usize == plan.outside.len() {
                plan.outside.push(Outside { name, weak });
            }
            // A name is weak only when every reference to it is weak.
            plan.outside[n as usize].weak &= weak;
            Bound::Outside(n)
        };
        let bound = match (self.format.base(name), self.format.cell(name)) {
            (true, _) => Bound::Base,
            // A cell of a name the image defines holds its address; of another, what the
            // name is outside.
            (false, Some(inner)) => {
                let to = defined(self, inner).unwrap_or_else(|| outside(self, name));
                Bound::Cell(add(&mut self.got, (to, false)) as u32)
            }
            (false, None) => outside(self, name),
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

    /// Bind every symbol a relocation names, in the order of the relocations, and count
    /// what the relocations need beside the sections: a pointer slot for each symbol reached
    /// through one, a descriptor for each thread-local of the runtime, a far jump for each
    /// outside name a call may not reach.
    fn bind(&mut self) -> Result<(), String> {
        let mut index: HashMap<&'a str, u32> = HashMap::default();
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
                    Fix::TlsGd | Fix::TlsDescPage | Fix::TlsDescLo12 => _ = add(&mut self.pairs, bound),
                    _ => {}
                }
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
        Ok(())
    }

    /// The one layout: three zones, each from its own grain, so every section reaches every
    /// other and a protection covers one zone alone. Text: the code, then the far jumps.
    /// Read-only: the constants and the call frame sections, the function tables side by side
    /// (the system takes one sorted table), the pointer slots, the thread-local descriptors.
    /// Writable: the data.
    fn place(&mut self) -> Result<(), String> {
        let grain = self.format.grain(self.arch);
        let pair = if self.arch == Arch::X86_64 { 16 } else { 32 };
        // Each section's offset in its part, then the parts' places.
        let (mut text, mut ro, mut table, mut rw) = (0, 0, 0, 0);
        let mut table_align = 4;
        for s in self.objects.iter_mut().flat_map(|o| &mut o.sections) {
            let cursor = match s.kind {
                Kind::Skip => continue,
                Kind::Text => &mut text,
                Kind::Ro | Kind::Frames => &mut ro,
                Kind::Table => {
                    table_align = table_align.max(s.align);
                    &mut table
                }
                Kind::Rw => &mut rw,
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
        self.got_at = up(table_at + table, 8);
        self.pairs_at = self.got_at + self.got.len() * 8;
        self.ro = up(self.pairs_at + self.pairs.len() * pair, grain) - self.text;
        self.rw = up(rw, grain);
        for s in self.objects.iter_mut().flat_map(|o| &mut o.sections) {
            s.at += match s.kind {
                Kind::Ro | Kind::Frames => self.text,
                Kind::Table => table_at,
                Kind::Rw => self.text + self.ro,
                Kind::Text | Kind::Skip => 0,
            };
        }
        if self.text + self.ro + self.rw >= 1 << 31 {
            return Err("the image is larger than 2 GiB".into());
        }
        Ok(())
    }

    /// Bytes of the whole image.
    pub fn size(&self) -> usize {
        (self.text + self.ro + self.rw).max(self.format.grain(self.arch))
    }

    /// The build tag of the runtime library that the objects name.
    pub fn tag(&self) -> Option<&'a str> {
        self.outside.iter().map(|o| self.c_of(o.name)).find(|name| link::tag(name))
    }

    /// Write the image into `image`, which is zeroed and `size()` bytes long: the text for
    /// address `text_base`, the rest (everything from offset `self.text`) for `data_base`.
    pub fn write(&self, text_base: u64, data_base: u64, image: &mut [u8], host: &mut dyn Host) -> Result<Linked, String> {
        if image.len() != self.size() {
            return Err("the image buffer has the wrong length".into());
        }
        let mut link = Link { plan: self, bases: (text_base, data_base), buf: Buf(image), host, values: vec![None; self.outside.len()], stubs: HashMap::default(), minus: None };
        link.copy()?;
        link.slots()?;
        link.fix()?;
        link.finish()
    }

    /// The loaded sections, in the objects' order.
    fn sections(&self) -> impl Iterator<Item = &Section<'a>> + '_ {
        self.objects.iter().flat_map(|o| &o.sections).filter(|s| s.kind != Kind::Skip)
    }

    /// What a relocation's target is: every symbol a relocation names is bound.
    fn bound(&self, o: usize, target: Target) -> Bound {
        match target {
            Target::Section(s) => Bound::Here(o as u32, s, 0),
            Target::Symbol(i) => {
                let s = &self.objects[o].symbols[i as usize];
                // A global definition has its note from the first; a local has none.
                match s.note.get() {
                    (0, _) => match s.def {
                        Def::At(..) | Def::Absolute if !s.is(GLOBAL) => Bound::of(o, s.def),
                        _ => Bound::Unset,
                    },
                    (NO, 0) => Bound::Unset,
                    (NO, n) => self.bound[n as usize - 1],
                    (o2, i2) => Bound::of(o2 as usize - 1, self.objects[o2 as usize - 1].symbols[i2 as usize].def),
                }
            }
        }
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
    /// The address of each outside name, once a relocation needed it. `Ok(None)`: nothing has
    /// it.
    values: Vec<Option<Option<u64>>>,
    stubs: HashMap<u32, u64>,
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
        for s in plan.sections() {
            if let Some(data) = &s.data {
                self.buf.put(s.at, data)?;
            }
        }
        Ok(())
    }

    /// The address of an outside name, found once.
    fn outside(&mut self, n: u32) -> Option<u64> {
        if let Some(found) = self.values[n as usize] {
            return found;
        }
        let found = self.host.find(self.plan.c_of(self.plan.outside[n as usize].name));
        self.values[n as usize] = Some(found);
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
                        _ => Value::Inside(self.addr(s.at) + at),
                    }
                }
                Bound::Cell(slot) => Value::Inside(self.addr(plan.got_at + slot as usize * 8)),
                Bound::Base => Value::Inside(self.bases.0),
                Bound::Absolute => return Err(format!("a relocation against the absolute symbol `{}`", self.name(o, target))),
                Bound::Unset => return Err("a relocation names a symbol the plan did not bind".into()),
                Bound::Outside(n) => {
                    let alt = match target {
                        Target::Symbol(i) => plan.objects[o].symbols[i as usize].alt,
                        Target::Section(_) => NO,
                    };
                    match self.outside(n) {
                        Some(addr) => Value::Outside(n, addr),
                        None if alt != NO => {
                            target = Target::Symbol(alt);
                            bound = plan.bound(o, target);
                            continue;
                        }
                        None if plan.outside[n as usize].weak => Value::Inside(0),
                        None => return Err(link::missing(plan.c_of(plan.outside[n as usize].name))),
                    }
                }
            });
        }
        Err("a chain of fallbacks that does not end".into())
    }

    /// Fill the pointer slots and the thread-local descriptors.
    fn slots(&mut self) -> Result<(), String> {
        let plan = self.plan;
        let c_name = |n: u32| plan.c_of(plan.outside[n as usize].name);
        for (&(bound, tlv), &slot) in &plan.got {
            let v = match bound {
                Bound::Outside(n) if tlv => match self.host.thread_local(c_name(n)) {
                    Some(Var::Descriptor(d)) => d,
                    _ => return Err(format!("`{}` is not a thread-local of the runtime library", c_name(n))),
                },
                Bound::Outside(n) => match self.outside(n) {
                    Some(addr) => addr,
                    None if plan.outside[n as usize].weak => 0,
                    None => return Err(link::missing(c_name(n))),
                },
                Bound::Here(o, s, at) => {
                    let s = &plan.objects[o as usize].sections[s as usize];
                    if s.kind == Kind::Skip {
                        return Err(format!("a pointer slot for `{}`, which is not loaded", s.title()));
                    }
                    self.addr(s.at) + at
                }
                _ => return Err("a pointer slot for a name of the image".into()),
            };
            self.buf.w64(plan.got_at + slot * 8, v)?;
        }
        // A thread-local of the runtime library (std's own): the system's pair for it. On
        // AArch64 a TLS descriptor: the resolver, its argument (the pair after it), the pair.
        for (&bound, &slot) in &plan.pairs {
            let Bound::Outside(n) = bound else { return Err("a thread-local access to a symbol that is not a thread-local of the runtime library".into()) };
            let Some(Var::Pair(module, offset)) = self.host.thread_local(c_name(n)) else { return Err(format!("`{}` is not a thread-local of the runtime library", c_name(n))) };
            let mut at = plan.pairs_at + slot * if plan.arch == Arch::X86_64 { 16 } else { 32 };
            if plan.arch == Arch::Aarch64 {
                self.buf.w64(at, self.host.tls_entry().ok_or("this system has no TLS descriptors")?)?;
                self.buf.w64(at + 8, self.addr(at) + 16)?;
                at += 16;
            }
            self.buf.w64(at, module)?;
            self.buf.w64(at + 8, offset)?;
        }
        Ok(())
    }

    /// The one relocation loop: every relocation of every section, in the objects' order.
    fn fix(&mut self) -> Result<(), String> {
        let plan = self.plan;
        for (o, object) in plan.objects.iter().enumerate() {
            for (i, s) in object.sections.iter().enumerate() {
                for r in plan.relocs(plan.first[o] + i) {
                    let width = if matches!(r.fix, Fix::Abs64 | Fix::Rel64) { 8 } else { 4 };
                    if r.at as usize + width > s.size || s.data.is_none() {
                        return Err(format!("a relocation of `{}` is outside the section", s.title()));
                    }
                    self.patch(o, s, *r, s.at + r.at as usize)?;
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
        self.buf.put(at, crate::objload::far_jump(self.plan.arch))?;
        self.buf.w64(at + 8, addr)?;
        self.stubs.insert(n, self.addr(at));
        Ok(self.addr(at))
    }

    /// Apply relocation `r` of section `section` of object `o` at image offset `site`: one
    /// patch for each fix.
    fn patch(&mut self, o: usize, section: &Section, r: Reloc, site: usize) -> Result<(), String> {
        let plan = self.plan;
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
            plan.pairs.get(&bound).map(|slot| link.addr(plan.pairs_at + slot * len)).ok_or("a thread-local descriptor the plan did not count")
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
            Fix::TlsGd => self.buf.w32(site, fits!(pair(self)? as i64 + a - pc, "thread-local pair"))?,
            Fix::TlsDescPage => {
                let s = (pair(self)? as i64 + a) as u64;
                insn!(|i| a64::adrp(i, s, p), "thread-local descriptor");
            }
            Fix::TlsDescLo12 => {
                let s = (pair(self)? as i64 + a) as u64;
                insn!(|i| a64::lo12(i, s), "thread-local descriptor");
            }
            Fix::TlsDescCall => {}
        }
        Ok(())
    }

    /// In a call frame section of an object with an address space, a pointer with no
    /// relocation holds an offset in that space: point it at where its target is now. The
    /// address of each FDE's function.
    fn frame_pointers(&mut self) -> Result<Vec<u64>, String> {
        let plan = self.plan;
        let mut covered = Vec::new();
        for (o, object) in plan.objects.iter().enumerate().filter(|(_, object)| object.spaced()) {
            for (i, s) in object.sections.iter().enumerate().filter(|(_, s)| s.kind == Kind::Frames) {
                let mut done: Vec<u32> = plan.relocs(plan.first[o] + i).iter().map(|q| q.at).collect();
                done.sort_unstable();
                let mut cies: HashMap<usize, frames::Cie> = HashMap::default();
                for rec in frames::records(&self.buf.0[s.at..s.at + s.size])? {
                    let Some(c) = rec.cie else {
                        cies.insert(rec.start, frames::cie(&self.buf.0[s.at + rec.start..s.at + rec.start + rec.len])?);
                        continue;
                    };
                    let cie = *cies.get(&c).ok_or("an FDE before its CIE")?;
                    let (func, lsda) = frames::pointers(&self.buf.0[s.at..s.at + s.size], &rec, &cie);
                    for (n, (at, wide)) in std::iter::once(func).chain(lsda).enumerate() {
                        let field = s.at + at;
                        let read = |link: &Self| frames::read(&link.buf.0[..], field, wide).ok_or("a cut FDE");
                        if done.binary_search(&(at as u32)).is_err() {
                            let to = (s.addr + at as u64).wrapping_add(read(self)? as u64);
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
        }
        covered.sort_unstable();
        Ok(covered)
    }

    /// The functions that a compact unwind entry says need unwind info and that have no FDE
    /// (`covered`): an FDE written from each one's compact encoding where the encoding says
    /// everything (ARM64 frame and frameless modes, no personality, no LSDA), and the count of
    /// those it cannot cover. LLVM leaves such functions even when it is told to write a frame
    /// entry for every function (`system_flags`).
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
                // The entry of a function outside the image: nothing.
                let start = match r.target {
                    Target::Section(t) => Some((t, 0)),
                    Target::Symbol(i) => match object.symbols.get(i as usize).map(|s| s.def) {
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

    /// The tables for the system's unwinder and the entries the host may look up.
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
        let covered = self.frame_pointers()?;
        let mut tables = Tables { pdata: plan.table, ..Tables::default() };
        for s in plan.sections().filter(|s| s.kind == Kind::Frames) {
            tables.eh_frames.push(s.at);
            // A section this loader could not split is registered whole, and counts as one.
            if let Ok(records) = frames::records(&self.buf.0[s.at..s.at + s.size]) {
                tables.fdes.extend(records.iter().filter(|r| r.cie.is_some()).map(|r| s.at + r.start));
            }
        }
        let no_dwarf = self.compact(&covered, &mut tables.synthetic)?;

        // What the host may look up: the defined global symbols that are entries (what a
        // cdylib exports, `link::entry`).
        let mut exports = HashMap::new();
        let here = |link: &Self, o: usize, s: &Symbol| match s.def {
            Def::At(section, at) => Some((&plan.objects[o].sections[section as usize], at)).filter(|(t, _)| t.kind != Kind::Skip).map(|(t, at)| (t.kind, link.addr(t.at) + at)),
            _ => None,
        };
        for (name, &(o, i)) in &plan.globals {
            let c = plan.format.c_name(name);
            if link::entry(c) {
                if let Some((_, addr)) = here(&self, o as usize, &plan.objects[o as usize].symbols[i as usize]) {
                    exports.insert(c.to_string(), addr);
                }
            }
        }
        Ok(Linked { exports, tables, no_dwarf })
    }
}
