//! COFF, x86-64 and ARM64: the objects `rustc --emit=obj` makes for Windows, linked in memory.
//!
//! `Plan` is plain byte work (parse, lay out, relocate) and builds on every system, so the
//! objects of the Windows targets can be linked against made-up addresses in a Linux test.
//! `os` is the Windows part: memory near the runtime library, page protection, the unwind table.
//!
//! The image is one mapping of three zones: text (with the far-jump stubs), read-only data (with
//! the unwind table and the `__imp_` pointer slots), writable data. Windows unwind data is
//! relative to an image base, and the base of the mapping is that base.

use crate::{a64, up, Arch, Bytes, Stats, PAGE};
use std::collections::{HashMap, HashSet};

const MACHINE_AMD64: u16 = 0x8664;
const MACHINE_ARM64: u16 = 0xaa64;

const SCN_CODE: u32 = 0x20;
const SCN_LNK_COMDAT: u32 = 0x1000;
const SCN_BSS: u32 = 0x80;
const SCN_LNK_INFO: u32 = 0x200;
const SCN_LNK_REMOVE: u32 = 0x800;
const SCN_NRELOC_OVFL: u32 = 0x0100_0000;
const SCN_DISCARDABLE: u32 = 0x0200_0000;
const SCN_EXECUTE: u32 = 0x2000_0000;
const SCN_WRITE: u32 = 0x8000_0000;

const CLASS_EXTERNAL: u8 = 2;
const CLASS_STATIC: u8 = 3;
const CLASS_WEAK: u8 = 105;

const REL_ABSOLUTE: u16 = 0;
const REL_ADDR64: u16 = 1;
const REL_ADDR32: u16 = 2;
const REL_ADDR32NB: u16 = 3;
const REL_REL32: u16 = 4;
const REL_REL32_5: u16 = 9;
const REL_SECREL: u16 = 0xb;

mod arm {
    pub const ABSOLUTE: u16 = 0;
    pub const ADDR32: u16 = 1;
    pub const ADDR32NB: u16 = 2;
    pub const BRANCH26: u16 = 3;
    pub const PAGEBASE_REL21: u16 = 4;
    pub const REL21: u16 = 5;
    pub const PAGEOFFSET_12A: u16 = 6;
    pub const PAGEOFFSET_12L: u16 = 7;
    pub const SECREL: u16 = 8;
    pub const SECREL_LOW12A: u16 = 9;
    pub const SECREL_HIGH12A: u16 = 0xa;
    pub const SECREL_LOW12L: u16 = 0xb;
    pub const ADDR64: u16 = 0xe;
    pub const BRANCH19: u16 = 0xf;
    pub const BRANCH14: u16 = 0x10;
    pub const REL32: u16 = 0x11;
}

/// A call or an unwind handler out of reach goes through a stub in the image: on x86-64
/// `jmp *2(%rip); ud2; .quad target`, on ARM64 `ldr x16, #8; br x16; .quad target`.
const STUB: usize = 16;

/// One RUNTIME_FUNCTION, relative to the image base: x86-64 begin, end, unwind info (12
/// bytes); ARM64 begin and unwind info or packed unwind data (8 bytes).
fn pdata_len(arch: Arch) -> usize {
    match arch {
        Arch::X86_64 => 12,
        Arch::Aarch64 => 8,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Zone {
    Skip,
    Text,
    Ro,
    Pdata,
    Rw,
    /// A node's own thread-local data (`.tls$`): its template lies in the read-only zone, and
    /// each thread's copy in the runtime library's arena (see `Plan::set_tls`).
    Tls,
}

struct Section<'a> {
    name: &'a str,
    zone: Zone,
    data: Option<&'a [u8]>,
    size: usize,
    align: usize,
    /// File offset of the relocation records, and how many.
    relocs: (usize, usize),
    /// Offset in the image.
    at: usize,
    /// A COMDAT section: a linker keeps one of its copies, so a name it defines may be defined again.
    comdat: bool,
    /// r7/H: an associative COMDAT section (`.pdata`, `.xdata` of one function): the section it
    /// lives and dies with (0-based).
    leader: Option<usize>,
}

struct Symbol<'a> {
    name: &'a str,
    value: u32,
    /// 1-based section number; 0 undefined, -1 absolute, -2 debug.
    section: i32,
    class: u8,
    function: bool,
    /// A weak external's fallback: the index of the symbol to use when no definition exists.
    fallback: Option<usize>,
}

struct Object<'a> {
    arch: Arch,
    bytes: Bytes<'a>,
    sections: Vec<Section<'a>>,
    /// By symbol table index; the auxiliary records of a symbol are `None`.
    symbols: Vec<Option<Symbol<'a>>>,
    /// Symbol table indices of `.gehcont$y`: where execution may continue after a `catch`.
    ehcont: Vec<usize>,
    /// r7/H: the names `.drectve` asks a linker to keep (`/INCLUDE:`).
    includes: Vec<String>,
}

fn short(raw: &[u8]) -> Result<&str, String> {
    let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
    std::str::from_utf8(&raw[..end]).map_err(|e| e.to_string())
}

fn parse(bytes: &[u8]) -> Result<Object<'_>, String> {
    let b = Bytes(bytes);
    let (machine, count) = (b.u16(0)?, b.u16(2)? as usize);
    if machine == 0 && count == 0xffff {
        return Err("a big-object COFF file: build the node with fewer sections for each unit".into());
    }
    let arch = match machine {
        MACHINE_AMD64 => Arch::X86_64,
        MACHINE_ARM64 => Arch::Aarch64,
        _ => return Err(format!("not a COFF object for x86-64 or ARM64 (machine {machine:#x})")),
    };
    let pdata = pdata_len(arch);
    if b.u16(16)? != 0 {
        return Err("the file has an optional header: an image, not a relocatable object".into());
    }
    let (symtab, nsyms) = (b.u32(8)? as usize, b.u32(12)? as usize);
    let strtab = symtab.checked_add(nsyms.checked_mul(18).ok_or("symbol count overflow")?).ok_or("symbol table overflow")?;

    let mut sections = Vec::with_capacity(count);
    let mut ehcont = Vec::new();
    let mut includes = Vec::new();
    for i in 0..count {
        let h = 20 + i * 40;
        let raw = b.at(h, 8)?;
        let name = match raw.strip_prefix(b"/") {
            Some(digits) => b.cstr(strtab + short(digits)?.parse::<usize>().map_err(|e| format!("section name: {e}"))?)?,
            None => short(raw)?,
        };
        let (size, file, flags) = (b.u32(h + 16)? as usize, b.u32(h + 20)? as usize, b.u32(h + 36)?);
        let (mut reloc_at, mut reloc_count) = (b.u32(h + 24)? as usize, b.u16(h + 32)? as usize);
        if flags & SCN_NRELOC_OVFL != 0 && reloc_count == 0xffff {
            // More than 65534 relocations: the first record holds the real count, itself included.
            reloc_count = (b.u32(reloc_at)? as usize).checked_sub(1).ok_or("relocation count of zero")?;
            reloc_at += 10;
        }
        b.at(reloc_at, reloc_count.checked_mul(10).ok_or("relocation count overflow")?)?;
        if name == ".drectve" && file != 0 {
            // r7/H: `/INCLUDE:name` keeps `name`, as a root (`collect`). The directive rule
            // (`directives`) refuses an object that carries any `.drectve`; this reads it all
            // the same, so a dry run that skips that rule keeps what a linker keeps.
            let text = String::from_utf8_lossy(b.at(file, size)?);
            for word in text.split_whitespace() {
                let lower = word.to_ascii_lowercase();
                if lower.starts_with("/include:") || lower.starts_with("-include:") {
                    includes.push(word[9..].trim_matches('"').to_string());
                }
            }
        }
        let zone = if flags & (SCN_LNK_INFO | SCN_LNK_REMOVE | SCN_DISCARDABLE) != 0 {
            Zone::Skip
        } else if name == ".gehcont$y" {
            // A table for the linker, not data of the node: one symbol index for each address.
            ehcont.extend(b.at(file, size)?.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap()) as usize));
            Zone::Skip
        } else if name.starts_with(".CRT$") || name.starts_with(".ctors") || name.starts_with(".dtors") {
            return Err(format!("the object has section `{name}`: code that runs at load is refused"));
        } else if name == ".tls" || name.starts_with(".tls$") {
            Zone::Tls
        } else if name == ".pdata" || name.starts_with(".pdata$") {
            Zone::Pdata
        } else if flags & (SCN_CODE | SCN_EXECUTE) != 0 {
            Zone::Text
        } else if flags & SCN_WRITE != 0 {
            Zone::Rw
        } else {
            Zone::Ro
        };
        let data = if flags & SCN_BSS != 0 || file == 0 { None } else { Some(b.at(file, size)?) };
        let align = match (flags >> 20) & 0xf {
            0 => 16,
            n => 1usize << (n - 1),
        };
        if zone == Zone::Pdata && (size % pdata != 0 || align > 4) {
            return Err(format!("section `{name}`: {size} bytes with alignment {align} is not an unwind table"));
        }
        sections.push(Section { name, zone, data, size, align, relocs: (reloc_at, reloc_count), at: 0, comdat: flags & SCN_LNK_COMDAT != 0, leader: None });
    }

    let mut symbols = Vec::with_capacity(nsyms);
    let mut i = 0;
    while i < nsyms {
        let raw = b.at(symtab + i * 18, 18)?;
        let name = if raw[..4] == [0; 4] { b.cstr(strtab + u32::from_le_bytes(raw[4..8].try_into().unwrap()) as usize)? } else { short(&raw[..8])? };
        let section = i16::from_le_bytes(raw[12..14].try_into().unwrap()) as i32;
        if section > count as i32 {
            return Err(format!("symbol `{name}` names section {section} of {count}"));
        }
        let (class, aux) = (raw[16], raw[17] as usize);
        let fallback = if class == CLASS_WEAK && aux > 0 { Some(b.u32(symtab + (i + 1) * 18)? as usize) } else { None };
        // r7/H: a section's own symbol and its definition record: an associative COMDAT section
        // (selection 5) names the section it follows.
        if class == CLASS_STATIC && aux > 0 && section > 0 {
            let def = symtab + (i + 1) * 18;
            let leader = b.u16(def + 12)? as usize;
            let s = &mut sections[section as usize - 1];
            if s.comdat && s.name == name && b.u8(def + 14)? == 5 && leader > 0 && leader <= count {
                s.leader = Some(leader - 1);
            }
        }
        symbols.push(Some(Symbol {
            name,
            value: u32::from_le_bytes(raw[8..12].try_into().unwrap()),
            section,
            class,
            function: u16::from_le_bytes(raw[14..16].try_into().unwrap()) == 0x20,
            fallback,
        }));
        symbols.extend((0..aux).map(|_| None));
        i += 1 + aux;
    }
    Ok(Object { arch, bytes: b, sections, symbols, ehcont, includes })
}

/// The symbol index of each relocation record of each section of `object`: (section, symbol).
fn relocated<'o>(object: &'o Object) -> impl Iterator<Item = Result<(usize, usize), String>> + 'o {
    object.sections.iter().enumerate().flat_map(move |(s, section)| (0..section.relocs.1).map(move |r| Ok((s, object.bytes.u32(section.relocs.0 + r * 10 + 4)? as usize))))
}

/// The symbols that relocations of loaded sections name, with the fallback of a weak external
/// they name.
fn uses(object: &Object) -> Result<HashSet<usize>, String> {
    let mut live = HashSet::new();
    for pair in relocated(object) {
        let (s, i) = pair?;
        if object.sections[s].zone == Zone::Skip {
            continue;
        }
        live.insert(i);
        if let Some(next) = object.symbols.get(i).and_then(Option::as_ref).and_then(|x| x.fallback) {
            live.insert(next);
        }
    }
    Ok(live)
}

/// r7/H: keep the sections the entries reach (`reach`) and give the others `Zone::Skip`: no
/// layout, no copy, no relocation, no symbol, no import. The count of loadable sections left out.
///
/// COFF rules beside "a relocation keeps its target":
/// - Roots: a section that defines an external entry (`reach::entry`); the definition of a name
///   `.drectve` names with `/INCLUDE:` (`#[used]` of an external symbol); a section that names
///   the runtime build tag. A local `#[used]` static has no mark in a COFF object (LLVM writes
///   `/INCLUDE:` for external symbols only), so `link /OPT:REF` drops it too; the tag rule keeps
///   the one the loader reads. Static constructor sections (`.CRT$X*`) would be roots; `parse`
///   refuses them, in any object, as before.
/// - A global name binds the first definition among the objects (the COMDAT copy a linker keeps),
///   as `write` does; a weak external without one binds its fallback. An `__imp_X` slot of a name
///   the image defines holds `&X`, so it keeps `X`.
/// - An associative COMDAT section (`.pdata`, `.xdata`) follows its leader and keeps nothing by
///   itself; a kept one keeps what it names (the handler, the LSDA in `.xdata`). A COMDAT group
///   of one leader and its associates lives or dies as one.
/// - `.gehcont$y` keeps nothing: a `catch` continuation of a dropped function is dropped.
/// - r6/E's rule is a case of this one: rustc's import cell `__imp_X` defines no entry, so it is
///   kept only when a kept relocation names it, and the name it holds is then no import.
/// - `link` keeps every section that is not COMDAT; this loader does not, since nothing reaches
///   a section's bytes without a relocation. rustc puts every function and datum in a COMDAT, so
///   the sets agree (measured: no loadable non-COMDAT section with bytes in the device bundle).
fn collect<'a>(objects: &mut [Object<'a>], defs: &HashMap<&'a str, (usize, usize)>) -> Result<usize, String> {
    let (graph, first) = graph(objects, defs, false)?;
    let kept = graph.mark();
    let mut dropped = 0;
    for (o, object) in objects.iter_mut().enumerate() {
        for (s, section) in object.sections.iter_mut().enumerate() {
            if section.zone != Zone::Skip && !kept[first[o] + s] {
                section.zone = Zone::Skip;
                dropped += 1;
            }
        }
        // A `catch` continuation lives in its function: it goes with it.
        let (sections, symbols) = (&object.sections, &object.symbols);
        object.ehcont.retain(|&i| symbols.get(i).and_then(Option::as_ref).is_some_and(|x| x.section > 0 && sections[x.section as usize - 1].zone != Zone::Skip));
    }
    Ok(dropped)
}

/// The reach graph of `objects` (see `collect`) and the graph number of each object's section 0.
/// `explain`: also record which section names each outside name (r8/L, `why`).
fn graph<'a>(objects: &[Object<'a>], defs: &HashMap<&'a str, (usize, usize)>, explain: bool) -> Result<(crate::reach::Graph, Vec<usize>), String> {
    let mut first = Vec::with_capacity(objects.len());
    let mut n = 0;
    for o in objects.iter() {
        first.push(n);
        n += o.sections.len();
    }
    let section_of = |o: usize, i: usize| -> Option<usize> {
        let s = objects[o].symbols.get(i)?.as_ref()?;
        (s.section > 0).then(|| first[o] + s.section as usize - 1)
    };
    // The section that defines what symbol `i` of object `o` names, as `write` binds it.
    let home = |o: usize, i: usize| -> Option<usize> {
        let s = objects[o].symbols.get(i)?.as_ref()?;
        if s.section > 0 && s.class != CLASS_EXTERNAL {
            return section_of(o, i);
        }
        if s.section < 0 {
            return None;
        }
        if let Some(&(o2, i2)) = defs.get(s.name) {
            return section_of(o2, i2);
        }
        if let Some(&(o2, i2)) = s.name.strip_prefix("__imp_").and_then(|bare| defs.get(bare)) {
            return section_of(o2, i2);
        }
        let f = s.fallback?;
        let fb = objects[o].symbols.get(f)?.as_ref()?;
        if fb.section > 0 && fb.class != CLASS_EXTERNAL {
            return section_of(o, f);
        }
        defs.get(fb.name).and_then(|&(o2, i2)| section_of(o2, i2))
    };
    let mut graph = if explain { crate::reach::Graph::explaining(n) } else { crate::reach::Graph::new(n) };
    for (o, object) in objects.iter().enumerate() {
        for (s, section) in object.sections.iter().enumerate() {
            if let Some(l) = section.leader {
                graph.link(first[o] + l, first[o] + s, crate::reach::Via::Group);
            }
        }
        for symbol in object.symbols.iter().flatten() {
            if symbol.class == CLASS_EXTERNAL && symbol.section > 0 && crate::reach::entry(symbol.name) {
                if let Some(&(o2, i2)) = defs.get(symbol.name) {
                    graph.entry(section_of(o2, i2).ok_or("an entry with no section")?);
                }
            }
        }
        for name in &object.includes {
            if let Some(s) = defs.get(name.as_str()).and_then(|&(o2, i2)| section_of(o2, i2)) {
                graph.root(s);
            }
        }
        for pair in relocated(object) {
            let (s, i) = pair?;
            if object.sections[s].zone == Zone::Skip {
                continue;
            }
            match home(o, i) {
                Some(t) => graph.edge(first[o] + s, t),
                None => {
                    let symbol = object.symbols.get(i).and_then(Option::as_ref);
                    if symbol.is_some_and(|x| crate::reach::loader_reads(x.name)) {
                        graph.root(first[o] + s);
                    }
                    if let Some(x) = symbol.filter(|x| explain && x.section == 0 && matches!(x.class, CLASS_EXTERNAL | CLASS_WEAK)) {
                        graph.ask(first[o] + s, crate::caps::undecorate(x.name, crate::System::Windows));
                    }
                }
            }
        }
    }
    Ok((graph, first))
}

/// The parsed objects, their processor, and every global definition: name to (object, symbol).
type Parsed<'a> = (Vec<Object<'a>>, Arch, HashMap<&'a str, (usize, usize)>);

fn parse_all<'a>(files: &[&'a [u8]]) -> Result<Parsed<'a>, String> {
    let objects = files.iter().map(|f| parse(f)).collect::<Result<Vec<_>, _>>()?;
    let arch = objects.first().ok_or("no object")?.arch;
    if objects.iter().any(|o| o.arch != arch) {
        return Err("the objects are for two processors".into());
    }
    let mut defs: HashMap<&str, (usize, usize)> = HashMap::new();
    for (o, object) in objects.iter().enumerate() {
        for (s, symbol) in object.symbols.iter().enumerate() {
            if let Some(symbol) = symbol {
                if symbol.class == CLASS_EXTERNAL && symbol.section > 0 {
                    // r5/Z: a node and its dependencies are one image. A name defined twice
                    // outside COMDAT sections is two crates that claim one symbol: refused.
                    let comdat = |o: usize, sec: i32| objects[o].sections.get(sec as usize - 1).is_some_and(|x| x.comdat);
                    match defs.get(symbol.name) {
                        Some(&(o2, s2)) => {
                            let first = objects[o2].symbols[s2].as_ref().map_or(0, |x| x.section);
                            if !comdat(o, symbol.section) && !comdat(o2, first) {
                                return Err(format!("the symbol `{}` is defined twice (objects {o2} and {o})", crate::caps::readable(symbol.name)));
                            }
                        }
                        None => {
                            defs.insert(symbol.name, (o, s));
                        }
                    }
                }
            }
        }
    }
    Ok((objects, arch, defs))
}

/// r8/L: the reach graph of a node's objects, read for a person (`reach::Why`): what the load
/// path builds and drops, with the name of each section and the outside names it asks.
pub fn why(files: &[&[u8]]) -> Result<crate::reach::Why, String> {
    let (objects, _, defs) = parse_all(files)?;
    let (graph, _) = graph(&objects, &defs, true)?;
    let mut labels = Vec::new();
    for (o, object) in objects.iter().enumerate() {
        // The named symbols of each section, in one pass.
        let mut by: Vec<Vec<&Symbol>> = vec![Vec::new(); object.sections.len()];
        for y in object.symbols.iter().flatten().filter(|y| y.section > 0 && !y.name.is_empty()) {
            if let Some(list) = by.get_mut(y.section as usize - 1) {
                list.push(y);
            }
        }
        for (i, s) in object.sections.iter().enumerate() {
            // The section's own symbol (static, the section's name, value 0) names no item.
            let own = || by[i].iter().copied().filter(|y| !(y.class == CLASS_STATIC && y.name == s.name && y.value == 0));
            let symbol = own().min_by_key(|y| (y.value, !y.function, y.class != CLASS_EXTERNAL)).map(|y| y.name.to_string());
            // An MSVC funclet (`?catch$3@?0?<function>@4HA`, `?dtor$`) is a part of its function.
            let funclet = |n: &str| ["?catch$", "?dtor$", "?filt$", "?fin$"].iter().any(|p| n.starts_with(p));
            let mut starts: Vec<u32> = own().filter(|y| y.function && !funclet(y.name)).map(|y| y.value).collect();
            starts.sort_unstable();
            starts.dedup();
            labels.push(crate::reach::Label { object: o, section: s.name.to_string(), symbol, functions: starts.len(), code: s.zone == Zone::Text });
        }
    }
    Ok(crate::reach::Why::new(graph, labels))
}

/// The parsed objects with every section placed: what the image needs before memory exists.
pub struct Plan<'a> {
    pub arch: Arch,
    objects: Vec<Object<'a>>,
    /// Global definitions: name to (object, symbol index). The first definition wins, which is
    /// right for the COMDAT copies rustc makes.
    defs: HashMap<&'a str, (usize, usize)>,
    /// Undefined names that are not `__imp_` names, in the order of their stubs.
    outside: Vec<&'a str>,
    /// `__imp_` names: each gets a pointer slot.
    slots: Vec<&'a str>,
    pub text: usize,
    pub ro: usize,
    pub rw: usize,
    stub_base: usize,
    slot_base: usize,
    pdata: (usize, usize),
    /// The thread-local template: offset in the image, size, alignment. Size 0: none.
    tls: (usize, usize, usize),
    /// Where the image's `_tls_index` lives (4 bytes in the read-only zone), when it names it.
    tls_index_at: Option<usize>,
    /// Set by `set_tls`: the TLS index of the runtime library, and the offset of this image's
    /// thread-local data in that library's per-thread block.
    tls_place: Option<(u32, u64)>,
    /// r7/H: loadable sections that no entry reaches, left out.
    dropped: usize,
}

/// The name rustc's thread-local access reads for the module's TLS index.
const TLS_INDEX: &str = "_tls_index";
const IMAGE_BASE: &str = "__ImageBase";

/// The most alignment a node's thread-local data may ask for: what Windows gives a module's
/// per-thread block (a heap block), and so the runtime's arena.
pub const TLS_ALIGN: usize = 16;

/// The image after relocation: where the entry symbols are and what to protect and register.
pub struct Linked {
    pub exports: HashMap<String, u64>,
    /// Offset and entry count of the sorted unwind table.
    pub pdata: (usize, usize),
    /// Addresses where execution continues after a `catch`, sorted. Windows with shadow stacks
    /// refuses such a jump into memory no image owns unless the address is registered.
    pub ehcont: Vec<u64>,
    pub stats: Stats,
}

enum Target {
    Inside(u64),
    Outside(usize, u64),
}

impl<'a> Plan<'a> {
    pub fn new(files: &[&'a [u8]]) -> Result<Plan<'a>, String> {
        let (mut objects, arch, defs) = parse_all(files)?;
        let pdata_len = pdata_len(arch);
        // r7/H: only what the entries reach is loaded (`reach`).
        let dropped = collect(&mut objects, &defs)?;
        let (mut outside, mut slots) = (Vec::new(), Vec::new());
        let mut names_index = false;
        for object in &objects {
            let live = uses(object)?;
            for (i, symbol) in object.symbols.iter().enumerate() {
                let Some(symbol) = symbol else { continue };
                if symbol.section != 0 || !matches!(symbol.class, CLASS_EXTERNAL | CLASS_WEAK) || defs.contains_key(symbol.name) {
                    continue;
                }
                // r7/H: an outside name is an import only when a loaded section names it.
                if !live.contains(&i) {
                    continue;
                }
                if symbol.name == TLS_INDEX {
                    names_index = true;
                    continue;
                }
                // r9/Q: the image's own base, which a linker defines and `cl.exe` names for a
                // table it indexes (`lea rcx, __ImageBase`); the write binds it to the base.
                if symbol.name == IMAGE_BASE {
                    continue;
                }
                let list = if symbol.name.starts_with("__imp_") { &mut slots } else { &mut outside };
                if !list.contains(&symbol.name) {
                    list.push(symbol.name);
                }
            }
        }

        let place = |objects: &mut Vec<Object<'a>>, zone: Zone, cursor: &mut usize| {
            for section in objects.iter_mut().flat_map(|o| o.sections.iter_mut()).filter(|s| s.zone == zone) {
                section.at = up(*cursor, section.align);
                *cursor = section.at + section.size;
            }
        };
        let mut cursor = 0;
        place(&mut objects, Zone::Text, &mut cursor);
        let stub_base = up(cursor, 16);
        let text = up(stub_base + outside.len() * STUB, PAGE);
        cursor = text;
        place(&mut objects, Zone::Ro, &mut cursor);
        // The unwind sections go side by side: Windows takes one sorted table for the image.
        let pdata_base = up(cursor, 4);
        cursor = pdata_base;
        place(&mut objects, Zone::Pdata, &mut cursor);
        let pdata = (pdata_base, (cursor - pdata_base) / pdata_len);
        if cursor != pdata_base + pdata.1 * pdata_len {
            return Err("the unwind sections do not pack into one table".into());
        }
        // The thread-local template: every `.tls$` section, side by side, as a linker joins them
        // into the image's `.tls`. Its offsets are the `SECREL` values relative to its start.
        let tls_align = objects.iter().flat_map(|o| &o.sections).filter(|s| s.zone == Zone::Tls).map(|s| s.align).max().unwrap_or(1);
        if tls_align > TLS_ALIGN {
            return Err(format!("the node's thread-local data asks for alignment {tls_align}; Windows gives {TLS_ALIGN}"));
        }
        let tls_base = up(cursor, TLS_ALIGN);
        cursor = tls_base;
        place(&mut objects, Zone::Tls, &mut cursor);
        let tls = (tls_base, cursor - tls_base, tls_align);
        let tls_index_at = names_index.then(|| up(cursor, 4));
        if let Some(at) = tls_index_at {
            cursor = at + 4;
        }
        let slot_base = up(cursor, 8);
        let ro = up(slot_base + slots.len() * 8, PAGE) - text;
        cursor = text + ro;
        place(&mut objects, Zone::Rw, &mut cursor);
        let rw = up(cursor, PAGE) - text - ro;
        Ok(Plan { arch, objects, defs, outside, slots, text, ro, rw, stub_base, slot_base, pdata, tls, tls_index_at, tls_place: None, dropped })
    }

    /// The thread-local data the objects declare: (offset of the template in the image, size,
    /// alignment). Size 0 when they declare none.
    pub fn tls(&self) -> (usize, usize, usize) {
        self.tls
    }

    /// Where the node's thread-local data lives for each thread: `index` is the runtime
    /// library's TLS index (what Windows wrote to that library's `_tls_index`), `offset` the
    /// place of this image's data in the library's per-thread block. The node's own access
    /// sequence (`_tls_index`, the TEB's thread-local array, a `SECREL` offset) then reads the
    /// runtime's block unchanged, at the cost of a library's thread-local.
    pub fn set_tls(&mut self, index: u32, offset: u64) {
        self.tls_place = Some((index, offset));
    }

    /// Bytes of the whole image.
    pub fn size(&self) -> usize {
        self.text + self.ro + self.rw
    }

    /// The undefined names of the objects, for a log or a test.
    pub fn undefined(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.outside.iter().chain(&self.slots).copied()
    }

    /// The names the capability gate reads: on COFF every outside name.
    pub fn asked(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.undefined()
    }

    fn inside(&self, base: u64, object: usize, symbol: usize) -> Result<u64, String> {
        let o = &self.objects[object];
        let s = o.symbols.get(symbol).and_then(Option::as_ref).ok_or("a relocation names no symbol")?;
        if s.section <= 0 {
            return Err(format!("`{}` is not defined in its object", s.name));
        }
        let section = &o.sections[s.section as usize - 1];
        if section.zone == Zone::Skip {
            return Err(format!("`{}` is in section `{}`, which is not loaded", s.name, section.name));
        }
        Ok(base + section.at as u64 + s.value as u64)
    }

    /// Write the image for address `base` into `image`, which is zeroed and `size()` bytes long.
    /// `find` answers an outside name with its address and whether the runtime library has it.
    pub fn write(&self, base: u64, image: &mut [u8], find: &mut dyn FnMut(&str) -> Option<(u64, bool)>) -> Result<Linked, String> {
        if image.len() != self.size() {
            return Err("the image buffer has the wrong length".into());
        }
        let mut stats = Stats { dropped: self.dropped, text: self.text, ro: self.ro, rw: self.rw, got_slots: self.slots.len(), unwind_entries: self.pdata.1, tls: self.tls.1, ..Stats::default() };
        let tls_place = match (self.tls.1 > 0 || self.tls_index_at.is_some(), self.tls_place) {
            (false, _) => None,
            (true, Some(place)) => Some(place),
            (true, None) => return Err("the node has thread-local data of its own and no place for it was set (`Plan::set_tls`)".into()),
        };
        if let (Some(at), Some((index, _))) = (self.tls_index_at, tls_place) {
            image[at..at + 4].copy_from_slice(&index.to_le_bytes());
        }
        // A `SECREL` value: the offset of a thread-local symbol in the runtime's block.
        let secrel = |object: &Object, symbol: &Symbol| -> Result<u64, String> {
            let s = if symbol.class == CLASS_EXTERNAL {
                let (oo, ss) = *self.defs.get(symbol.name).ok_or_else(|| format!("`{}` is not defined", symbol.name))?;
                let o = &self.objects[oo];
                let s = o.symbols[ss].as_ref().ok_or("a definition names no symbol")?;
                (&o.sections[s.section as usize - 1], s.value)
            } else if symbol.section > 0 {
                (&object.sections[symbol.section as usize - 1], symbol.value)
            } else {
                return Err(format!("a section-relative relocation against `{}`, which is not thread-local data", symbol.name));
            };
            if s.0.zone != Zone::Tls {
                return Err(format!("a section-relative relocation against `{}` in `{}`, which is not thread-local data", symbol.name, s.0.name));
            }
            let (_, offset) = tls_place.ok_or("a thread-local relocation without a place")?;
            Ok(offset + (s.0.at - self.tls.0) as u64 + s.1 as u64)
        };
        for section in self.objects.iter().flat_map(|o| &o.sections).filter(|s| s.zone != Zone::Skip) {
            stats.sections += 1;
            if let Some(data) = section.data {
                image[section.at..section.at + section.size].copy_from_slice(data);
            }
        }

        let missing = |name: &str| format!("`{name}` is neither a symbol of the runtime library nor one of the C symbols a node may use");
        let mut count = |found: (u64, bool)| {
            if found.1 {
                stats.from_runtime += 1;
            } else {
                stats.from_system += 1;
            }
            found.0
        };
        // A weak external with no definition anywhere takes its fallback, so absence is allowed.
        let outside: Vec<Option<u64>> = self.outside.iter().map(|name| find(name).map(&mut count)).collect();
        for (i, name) in self.slots.iter().enumerate() {
            let bare = &name["__imp_".len()..];
            let addr = match self.defs.get(bare) {
                Some(&(o, s)) => self.inside(base, o, s)?,
                None => count(find(bare).ok_or_else(|| missing(bare))?),
            };
            let at = self.slot_base + i * 8;
            image[at..at + 8].copy_from_slice(&addr.to_le_bytes());
        }

        let mut stubs: Vec<Option<u64>> = vec![None; self.outside.len()];
        let mut relocations = 0;
        for object in &self.objects {
            for section in object.sections.iter().filter(|s| s.zone != Zone::Skip) {
                for r in 0..section.relocs.1 {
                    let record = section.relocs.0 + r * 10;
                    let (va, index, kind) = (object.bytes.u32(record)? as usize, object.bytes.u32(record + 4)? as usize, object.bytes.u16(record + 8)?);
                    if kind == REL_ABSOLUTE {
                        continue;
                    }
                    if self.arch == Arch::Aarch64 && kind == arm::ADDR64 && (va.checked_add(8).is_none_or(|end| end > section.size) || section.data.is_none()) {
                        return Err(format!("a relocation of `{}` is outside the section", section.name));
                    }
                    let width = if kind == REL_ADDR64 && self.arch == Arch::X86_64 { 8 } else { 4 };
                    if va.checked_add(width).is_none_or(|end| end > section.size) || section.data.is_none() {
                        return Err(format!("a relocation of `{}` is outside the section", section.name));
                    }
                    let site = section.at + va;
                    let place = base + site as u64;

                    // The symbol, through a weak external's fallback when nothing defines it.
                    let mut symbol = object.symbols.get(index).and_then(Option::as_ref).ok_or("a relocation names no symbol")?;

                    // A node's own thread-local: its offset in the runtime's per-thread block.
                    let is_secrel = match self.arch {
                        Arch::X86_64 => kind == REL_SECREL,
                        Arch::Aarch64 => matches!(kind, arm::SECREL | arm::SECREL_LOW12A | arm::SECREL_HIGH12A | arm::SECREL_LOW12L),
                    };
                    if is_secrel {
                        let value = secrel(object, symbol)?;
                        let old = u32::from_le_bytes(image[site..site + 4].try_into().unwrap());
                        let new = match kind {
                            // `add32` of lld: the field holds the addend.
                            REL_SECREL if self.arch == Arch::X86_64 => u32::try_from(value + old as u64).map_err(|_| "a thread-local offset beyond 4 GiB")?,
                            arm::SECREL => u32::try_from(value + old as u64).map_err(|_| "a thread-local offset beyond 4 GiB")?,
                            // The immediate of `add` already there is the addend (lld `applyArm64Imm`).
                            arm::SECREL_LOW12A => (old & !(0xfff << 10)) | ((((old >> 10) & 0xfff) as u64 + (value & 0xfff)) as u32 & 0xfff) << 10,
                            arm::SECREL_HIGH12A => {
                                let hi = (value + ((old >> 10) & 0xfff) as u64) >> 12;
                                if hi > 0xfff {
                                    return Err(format!("the thread-local `{}` lies beyond 16 MiB in the block", symbol.name));
                                }
                                (old & !(0xfff << 10)) | (hi as u32) << 10
                            }
                            // A load or store: the immediate is scaled by the access size.
                            _ => {
                                let scale = (old >> 30) + if old & 0x0480_0000 == 0x0480_0000 { 4 } else { 0 };
                                let low = value & 0xfff;
                                if low & ((1 << scale) - 1) != 0 {
                                    return Err(format!("the thread-local `{}` is misaligned for its load", symbol.name));
                                }
                                let imm = ((old >> 10) & 0xfff) as u64 + (low >> scale);
                                (old & !(0xfff << 10)) | ((imm as u32 & (0xfff >> scale)) << 10)
                            }
                        };
                        image[site..site + 4].copy_from_slice(&new.to_le_bytes());
                        relocations += 1;
                        continue;
                    }
                    // Any other relocation against thread-local data would name the template, not
                    // the thread's copy.
                    if symbol.section > 0 {
                        let s = if symbol.class == CLASS_EXTERNAL {
                            self.defs.get(symbol.name).and_then(|&(oo, ss)| Some(&self.objects[oo].sections[self.objects[oo].symbols[ss].as_ref()?.section as usize - 1]))
                        } else {
                            object.sections.get(symbol.section as usize - 1)
                        };
                        if s.is_some_and(|s| s.zone == Zone::Tls) && section.zone != Zone::Skip {
                            return Err(format!("relocation type {kind:#x} against the thread-local `{}`: only a section-relative offset can name it", symbol.name));
                        }
                    }
                    let target = loop {
                        if symbol.section > 0 {
                            // A global takes the first definition among the objects; a local is its own.
                            let addr = if symbol.class == CLASS_EXTERNAL {
                                let (oo, ss) = self.defs[symbol.name];
                                self.inside(base, oo, ss)?
                            } else {
                                let s = &object.sections[symbol.section as usize - 1];
                                if s.zone == Zone::Skip {
                                    return Err(format!("`{}` is in section `{}`, which is not loaded", symbol.name, s.name));
                                }
                                base + s.at as u64 + symbol.value as u64
                            };
                            break Target::Inside(addr);
                        }
                        if symbol.section < 0 {
                            return Err(format!("a relocation against the absolute symbol `{}`", symbol.name));
                        }
                        if symbol.name == IMAGE_BASE {
                            break Target::Inside(base);
                        }
                        if symbol.name == TLS_INDEX {
                            break Target::Inside(base + self.tls_index_at.ok_or("`_tls_index` without its slot")? as u64);
                        }
                        if let Some(&(oo, ss)) = self.defs.get(symbol.name) {
                            break Target::Inside(self.inside(base, oo, ss)?);
                        }
                        if let Some(i) = self.slots.iter().position(|n| *n == symbol.name) {
                            break Target::Inside(base + (self.slot_base + i * 8) as u64);
                        }
                        let i = self.outside.iter().position(|n| *n == symbol.name).ok_or("an undefined symbol that the plan does not list")?;
                        match (outside[i], symbol.fallback) {
                            (Some(addr), _) => break Target::Outside(i, addr),
                            (None, Some(next)) => symbol = object.symbols.get(next).and_then(Option::as_ref).ok_or("a weak external names no fallback")?,
                            (None, None) => return Err(missing(symbol.name)),
                        }
                    };
                    let mut stub = |i: usize, addr: u64, image: &mut [u8]| {
                        *stubs[i].get_or_insert_with(|| {
                            let at = self.stub_base + i * STUB;
                            image[at..at + 8].copy_from_slice(match self.arch {
                                Arch::X86_64 => &[0xff, 0x25, 0x02, 0x00, 0x00, 0x00, 0x0f, 0x0b],
                                Arch::Aarch64 => &a64::VENEER,
                            });
                            image[at + 8..at + 16].copy_from_slice(&addr.to_le_bytes());
                            base + at as u64
                        })
                    };

                    if self.arch == Arch::Aarch64 {
                        let addr = match target {
                            Target::Inside(a) | Target::Outside(_, a) => a,
                        };
                        let old = u32::from_le_bytes(image[site..site + 4].try_into().unwrap());
                        let fail = |what: &str| format!("`{}` is out of reach of the instruction ({what}) in `{}`", symbol.name, section.name);
                        let new = match kind {
                            arm::ABSOLUTE => old,
                            arm::ADDR64 => {
                                if va + 8 > section.size {
                                    return Err(format!("a relocation of `{}` is outside the section", section.name));
                                }
                                let addend = u64::from_le_bytes(image[site..site + 8].try_into().unwrap());
                                image[site..site + 8].copy_from_slice(&addr.wrapping_add(addend).to_le_bytes());
                                relocations += 1;
                                continue;
                            }
                            arm::ADDR32 | arm::ADDR32NB => {
                                let value = match target {
                                    Target::Outside(i, a) if kind == arm::ADDR32NB && (symbol.function || section.name.starts_with(".xdata")) => stub(i, a, image),
                                    Target::Outside(..) => return Err(format!("`{}` is outside the image and section `{}` wants a 32-bit address of it", symbol.name, section.name)),
                                    Target::Inside(a) => a,
                                };
                                addr32(value, old, (kind == arm::ADDR32NB).then_some(base), symbol.name)?
                            }
                            arm::REL32 => {
                                let v = (addr as i64).wrapping_add(old as i32 as i64).wrapping_sub(place as i64 + 4);
                                i32::try_from(v).map_err(|_| fail("32-bit pc-relative data"))? as u32
                            }
                            arm::BRANCH26 => {
                                // The addend is the instruction's own field, in words.
                                let addend = (((old & 0x03ff_ffff) << 6) as i32 >> 4) as i64;
                                let mut s = addr as i64;
                                if a64::branch26(0, s + addend - place as i64).is_none() {
                                    let Target::Outside(i, a) = target else { return Err(fail("branch inside the image")) };
                                    s = stub(i, a, image) as i64;
                                }
                                a64::branch26(old, s + addend - place as i64).ok_or_else(|| fail("branch"))?
                            }
                            arm::BRANCH19 => a64::imm19(old & 0xff00_001f, addr as i64 - place as i64).ok_or_else(|| fail("19-bit branch"))?,
                            arm::BRANCH14 => a64::imm14(old & 0xfff8_001f, addr as i64 - place as i64).ok_or_else(|| fail("14-bit branch"))?,
                            arm::PAGEBASE_REL21 | arm::REL21 => {
                                // The addend is the instruction's own 21-bit field, in bytes.
                                let field = ((old >> 29) & 3) | ((old >> 3) & 0x1f_fffc);
                                let addend = ((field << 11) as i32 >> 11) as i64;
                                let s = (addr as i64 + addend) as u64;
                                let cleared = old & 0x9f00_001f;
                                if kind == arm::REL21 { a64::adr(cleared, s as i64 - place as i64) } else { a64::adrp(cleared, s, place) }.ok_or_else(|| fail("page address: the runtime is more than 4 GiB away"))?
                            }
                            arm::PAGEOFFSET_12A | arm::PAGEOFFSET_12L => {
                                // The addend is the immediate already there (scaled for a load).
                                let imm = ((old >> 10) & 0xfff) as u64;
                                let is_ldst = kind == arm::PAGEOFFSET_12L;
                                let scale = if is_ldst { (old >> 30) + if old & 0x0480_0000 == 0x0480_0000 { 4 } else { 0 } } else { 0 };
                                let s = addr.wrapping_add(imm << scale);
                                a64::lo12(old & 0xffc0_03ff, s).ok_or_else(|| fail("misaligned page offset"))?
                            }
                            other => return Err(format!("COFF ARM64 relocation type {other:#x} in section `{}` is not supported", section.name)),
                        };
                        image[site..site + 4].copy_from_slice(&new.to_le_bytes());
                        relocations += 1;
                        continue;
                    }
                    match kind {
                        REL_ADDR64 => {
                            let addend = u64::from_le_bytes(image[site..site + 8].try_into().unwrap());
                            let value = match target {
                                Target::Inside(a) | Target::Outside(_, a) => a,
                            };
                            image[site..site + 8].copy_from_slice(&value.wrapping_add(addend).to_le_bytes());
                        }
                        REL_ADDR32 | REL_ADDR32NB => {
                            let addend = u32::from_le_bytes(image[site..site + 4].try_into().unwrap());
                            let value = match target {
                                Target::Inside(a) => a,
                                // An unwind handler of the runtime: Windows wants it relative to
                                // the image base, so it is reached through a stub in the image.
                                Target::Outside(i, a) if kind == REL_ADDR32NB && (symbol.function || section.name.starts_with(".xdata")) => stub(i, a, image),
                                Target::Outside(..) => return Err(format!("`{}` is outside the image and section `{}` wants a 32-bit address of it", symbol.name, section.name)),
                            };
                            let value = addr32(value, addend, (kind == REL_ADDR32NB).then_some(base), symbol.name)?;
                            image[site..site + 4].copy_from_slice(&value.to_le_bytes());
                        }
                        REL_REL32..=REL_REL32_5 => {
                            let addend = i32::from_le_bytes(image[site..site + 4].try_into().unwrap()) as i64;
                            let next = place as i64 + 4 + (kind - REL_REL32) as i64;
                            let reach = |a: u64| i32::try_from(a as i64 + addend - next);
                            let value = match target {
                                Target::Inside(a) => reach(a).map_err(|_| format!("`{}` is out of reach inside the image", symbol.name))?,
                                Target::Outside(i, a) => match reach(a) {
                                    Ok(v) => v,
                                    // Only a call or a jump may go through a stub: data must be in reach.
                                    // r9/Q: a conditional jump (`0f 80` to `0f 8f`) is a tail call
                                    // too (LLVM's conditional tail call: zstd's `jne free` with
                                    // `-fomit-frame-pointer`), and zig marks no undefined name as a
                                    // function.
                                    Err(_) if addend == 0 && (symbol.function || branch(image, site)) => {
                                        let s = stub(i, a, image);
                                        reach(s).map_err(|_| "a stub out of reach")?
                                    }
                                    Err(_) => return Err(format!("`{}` of the runtime is more than 2 GiB from the image and is not a call target", symbol.name)),
                                },
                            };
                            image[site..site + 4].copy_from_slice(&value.to_le_bytes());
                        }
                        other => return Err(format!("COFF relocation type {other:#x} in section `{}` is not supported", section.name)),
                    }
                    relocations += 1;
                }
            }
        }

        // Windows searches the table by address: sort the entries of all objects together.
        let len = pdata_len(self.arch);
        let table = &mut image[self.pdata.0..self.pdata.0 + self.pdata.1 * len];
        let mut entries: Vec<Vec<u8>> = table.chunks_exact(len).map(|c| c.to_vec()).collect();
        entries.sort_by_key(|e| u32::from_le_bytes(e[..4].try_into().unwrap()));
        for (slot, entry) in table.chunks_exact_mut(len).zip(&entries) {
            slot.copy_from_slice(entry);
        }

        let mut exports = HashMap::new();
        for (name, &(o, s)) in &self.defs {
            let in_tls = self.objects[o].symbols[s].as_ref().is_some_and(|sym| self.objects[o].sections[sym.section as usize - 1].zone == Zone::Tls);
            if in_tls {
                continue;
            }
            if let Ok(addr) = self.inside(base, o, s) {
                exports.insert(name.to_string(), addr);
            }
        }
        let mut ehcont = Vec::new();
        for (o, object) in self.objects.iter().enumerate() {
            for &symbol in &object.ehcont {
                ehcont.push(self.inside(base, o, symbol)?);
            }
        }
        ehcont.sort_unstable();
        ehcont.dedup();
        stats.relocations = relocations;
        stats.stubs = stubs.iter().flatten().count();
        stats.pinned = self.outside.iter().chain(&self.slots).filter_map(|n| crate::outlives(n)).min().map(str::to_string);
        Ok(Linked { exports, pdata: self.pdata, ehcont, stats })
    }
}

/// r9/Q: whether the `rel32` field at `site` is the target of an x86-64 branch: `call`
/// (`e8`), `jmp` (`e9`) or a conditional jump (`0f 80` to `0f 8f`).
fn branch(image: &[u8], site: usize) -> bool {
    let before = |n: usize| site.checked_sub(n).map(|at| image[at]);
    matches!(before(1), Some(0xe8 | 0xe9)) || (before(2) == Some(0x0f) && before(1).is_some_and(|b| b & 0xf0 == 0x80))
}

/// A 32-bit address field: `target` (relative to `base` for an image-relative one) plus the
/// field's addend. The target must fit 32 bits; the addend adds in the field's 32 bits, as
/// `link.exe` does. `cl.exe` indexes a table by an image-relative field whose addend can be
/// negative (`[rax + rcx*8 + imagerel(table) - 8]`); r9/Q measured one in zstd's compressor.
fn addr32(target: u64, addend: u32, base: Option<u64>, name: &str) -> Result<u32, String> {
    let at = target.wrapping_sub(base.unwrap_or(0));
    let at = u32::try_from(at).map_err(|_| format!("`{name}` does not fit a 32-bit address ({at:#x})"))?;
    Ok(at.wrapping_add(addend))
}

/// The distances from the runtime libraries at which an image is placed, nearest first: the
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
    let mut at = up(high.saturating_sub(reach).max(GRAIN), GRAIN);
    while at < last {
        let (base, size, free) = region(at)?;
        let end = base + size;
        if free && at + len <= end {
            if let Some(p) = take(at) {
                return Some(p);
            }
        }
        at = up(end.max(at + GRAIN), GRAIN);
    }
    None
}

#[cfg(windows)]
pub mod os {
    use super::{Plan, PAGE};
    use crate::{up, Stats};
    use std::collections::HashMap;
    use std::ffi::{c_void, CString};
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr::null_mut;

    const MEM_COMMIT_RESERVE: u32 = 0x3000;
    const MEM_DECOMMIT: u32 = 0x4000;
    const MEM_RELEASE: u32 = 0x8000;
    const MEM_FREE: u32 = 0x1_0000;
    const PAGE_READONLY: u32 = 0x02;
    const PAGE_READWRITE: u32 = 0x04;
    const PAGE_EXECUTE_READ: u32 = 0x20;
    const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 0x8;
    const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x800;

    /// MEMORY_BASIC_INFORMATION for a 64-bit process.
    #[repr(C)]
    struct Region {
        base: usize,
        allocation_base: usize,
        allocation_protect: u32,
        partition: u16,
        size: usize,
        state: u32,
        protect: u32,
        kind: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
        fn GetLastError() -> u32;
        fn VirtualAlloc(addr: *mut c_void, len: usize, kind: u32, protect: u32) -> *mut c_void;
        fn VirtualProtect(addr: *mut c_void, len: usize, protect: u32, old: *mut u32) -> i32;
        fn VirtualFree(addr: *mut c_void, len: usize, kind: u32) -> i32;
        fn VirtualQuery(addr: *const c_void, info: *mut Region, len: usize) -> usize;
        fn FlushInstructionCache(process: *mut c_void, addr: *const c_void, len: usize) -> i32;
        fn GetCurrentProcess() -> *mut c_void;
        fn RtlAddFunctionTable(table: *const c_void, count: u32, base: u64) -> u8;
        fn RtlDeleteFunctionTable(table: *const c_void) -> u8;
    }

    /// The signed libraries a node object may take symbols from. They stay loaded.
    pub struct Runtime {
        /// Base and size of each library.
        modules: Vec<(usize, usize)>,
        /// `goofi_rt_c_symbol`: the runtime library's own table of the C symbols it lends.
        lookup: Option<unsafe extern "C" fn(*const u8) -> *const c_void>,
        /// Libraries of Windows itself, loaded from System32 alone: the C runtime for the math
        /// functions, and those that hold the system functions std's inline code calls (Winsock
        /// for `closesocket`).
        system: Vec<usize>,
        /// The runtime library's thread-local arena, when it has one.
        arena: Option<crate::tls::win::Arena>,
        /// `vcruntime140.dll`, when the memory functions come from it (`open_memory`).
        memory: usize,
    }

    /// The names `open_memory` takes from the C runtime library of Visual C++.
    const MEMORY: [&str; 4] = ["memcpy", "memmove", "memset", "memcmp"];

    impl Runtime {
        pub fn open<P: AsRef<Path>>(paths: &[P]) -> Result<Runtime, String> {
            // r7/H: bcryptprimitives.dll holds `ProcessPrng`, a base-list name (`getrandom`, and
            // std's own random keys); std's runtime library has it loaded already.
            let system = ["ucrtbase.dll", "kernel32.dll", "kernelbase.dll", "ws2_32.dll", "bcryptprimitives.dll"].iter().map(|name| {
                let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
                // SAFETY: a NUL-terminated name, searched in System32 alone.
                unsafe { LoadLibraryExW(wide.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) as usize }
            });
            let mut rt = Runtime { modules: Vec::new(), lookup: None, system: system.filter(|m| *m != 0).collect(), arena: None, memory: 0 };
            for path in paths {
                let full = std::path::absolute(path.as_ref()).map_err(|e| e.to_string())?;
                let wide: Vec<u16> = full.as_os_str().encode_wide().chain(Some(0)).collect();
                // SAFETY: `wide` is a NUL-terminated path. The module handle of a library loaded
                // as code is its base address, and the PE header at the base gives its size.
                unsafe {
                    let module = LoadLibraryExW(wide.as_ptr(), null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH);
                    if module.is_null() {
                        return Err(format!("LoadLibraryExW({}): os error {}", full.display(), GetLastError()));
                    }
                    let base = module as usize;
                    let header = base + ((base + 0x3c) as *const u32).read_unaligned() as usize;
                    let size = ((header + 0x50) as *const u32).read_unaligned() as usize;
                    rt.modules.push((base, size));
                    let lookup = GetProcAddress(module, c"goofi_rt_c_symbol".as_ptr().cast());
                    if !lookup.is_null() {
                        rt.lookup = Some(std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*const u8) -> *const c_void>(lookup));
                    }
                    if rt.arena.is_none() {
                        rt.arena = crate::tls::win::Arena::open(base, &|name| GetProcAddress(module, name.as_ptr().cast()) as usize)?;
                    }
                }
            }
            Ok(rt)
        }

        /// `open`, with the memory functions (`memcpy`, `memmove`, `memset`, `memcmp`) taken from
        /// `vcruntime140.dll` of System32 and not from the copies the runtime library lends. A
        /// node built as a DLL with the dynamic C runtime calls these; run 24 shows that the
        /// copies of the static C runtime are slower on a copy of 16 KiB.
        pub fn open_memory<P: AsRef<Path>>(paths: &[P]) -> Result<Runtime, String> {
            let mut rt = Runtime::open(paths)?;
            let wide: Vec<u16> = "vcruntime140.dll".encode_utf16().chain(Some(0)).collect();
            // SAFETY: a NUL-terminated name, searched in System32 alone.
            rt.memory = unsafe { LoadLibraryExW(wide.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) as usize };
            match rt.memory {
                0 => Err(format!("vcruntime140.dll of System32: os error {}", unsafe { GetLastError() })),
                _ => Ok(rt),
            }
        }

        /// An export of the runtime libraries, by its exact name.
        pub fn symbol(&self, name: &str) -> Option<*const u8> {
            let c = CString::new(name).ok()?;
            // SAFETY: each base is a loaded module and `c` is NUL-terminated.
            self.modules.iter().map(|(base, _)| unsafe { GetProcAddress(*base as *mut c_void, c.as_ptr().cast()) }).find(|a| !a.is_null()).map(|a| a as *const u8)
        }

        /// r8/J: the address a C name of the loader's list binds to without the system grant:
        /// the runtime library's export, the C symbol it lends, or an export of the DLLs of
        /// Windows the runtime opened (ucrtbase, kernel32, ...). What `objhost names` checks.
        pub fn c_address(&self, name: &str) -> Option<usize> {
            self.find(name).map(|f| f.0 as usize)
        }

        fn find(&self, name: &str) -> Option<(u64, bool)> {
            // r8/K: a bounded name binds goofi's checked version, never the system's own.
            if let Some(addr) = crate::bounded::address(name) {
                return Some((addr, false));
            }
            if let Some(addr) = self.symbol(name) {
                return Some((addr as u64, true));
            }
            if !crate::system_symbol(name, crate::System::Windows) {
                return None;
            }
            let c = CString::new(name).ok()?;
            // SAFETY: the runtime library's lookup and GetProcAddress take a NUL-terminated name.
            unsafe {
                let mut addr = match self.memory != 0 && MEMORY.contains(&name) {
                    true => GetProcAddress(self.memory as *mut c_void, c.as_ptr().cast()).cast_const(),
                    false => std::ptr::null(),
                };
                if addr.is_null() {
                    addr = self.lookup.map_or(std::ptr::null(), |f| f(c.as_ptr().cast()));
                }
                for module in &self.system {
                    if addr.is_null() {
                        addr = GetProcAddress(*module as *mut c_void, c.as_ptr().cast());
                    }
                }
                (!addr.is_null()).then_some((addr as u64, false))
            }
        }
    }

    /// Committed, zeroed, writable memory as near the runtime libraries as `super::windows`
    /// allows, nearest window first, so that code calls the runtime directly and names its data
    /// by a relative address. Anywhere, when no window has a hole.
    fn reserve(rt: &Runtime, len: usize, far: bool) -> Result<usize, String> {
        let arch = if cfg!(target_arch = "aarch64") { crate::Arch::Aarch64 } else { crate::Arch::X86_64 };
        let windows = super::windows(arch, far);
        // SAFETY: VirtualQuery fills `region`; VirtualAlloc at a free address harms nothing.
        let mut region = |at: usize| unsafe {
            let mut region: Region = std::mem::zeroed();
            (VirtualQuery(at as *const c_void, &mut region, std::mem::size_of::<Region>()) != 0).then_some((region.base, region.size, region.state == MEM_FREE))
        };
        // SAFETY: as above.
        let mut take = |at: usize| unsafe { Some(VirtualAlloc(at as *mut c_void, len, MEM_COMMIT_RESERVE, PAGE_READWRITE) as usize).filter(|p| *p != 0) };
        for reach in windows {
            if let Some(p) = super::reserve_within(&rt.modules, len, *reach, &mut region, &mut take) {
                return Ok(p);
            }
        }
        // SAFETY: as above.
        let p = unsafe { VirtualAlloc(null_mut(), len, MEM_COMMIT_RESERVE, PAGE_READWRITE) };
        if p.is_null() {
            // SAFETY: no other call in between.
            return Err(format!("VirtualAlloc of {len} bytes: os error {}", unsafe { GetLastError() }));
        }
        Ok(p as usize)
    }

    /// PROCESS_DYNAMIC_EH_CONTINUATION_TARGET: flag 1 adds the address, flag 0 removes it.
    #[repr(C)]
    struct EhTarget {
        address: usize,
        flags: usize,
    }

    type SetEhTargets = unsafe extern "system" fn(process: *mut c_void, count: u16, targets: *mut EhTarget) -> i32;

    /// Tell Windows the addresses where a `catch` in the image continues (`add`), or take them
    /// back. With shadow stacks on, Windows ends a process that continues at an address in memory
    /// no image owns unless the address is registered. The function is absent before Windows 10
    /// 2004, which has no shadow stacks: `Ok` then. `Err` is the error code of Windows.
    fn eh_targets(addresses: &[u64], add: bool) -> Result<(), u32> {
        if addresses.is_empty() {
            return Ok(());
        }
        // SAFETY: kernel32 is loaded in every process; the name is NUL-terminated; the function,
        // when present, has this signature and reads `count` records.
        unsafe {
            let name: Vec<u16> = "kernel32.dll".encode_utf16().chain(Some(0)).collect();
            let kernel32 = LoadLibraryExW(name.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            let set = GetProcAddress(kernel32, c"SetProcessDynamicEHContinuationTargets".as_ptr().cast());
            if set.is_null() {
                return Ok(());
            }
            let set = std::mem::transmute::<*mut c_void, SetEhTargets>(set);
            for chunk in addresses.chunks(u16::MAX as usize) {
                let mut targets: Vec<EhTarget> = chunk.iter().map(|a| EhTarget { address: *a as usize, flags: add as usize }).collect();
                if set(GetCurrentProcess(), targets.len() as u16, targets.as_mut_ptr()) == 0 {
                    return Err(GetLastError());
                }
            }
        }
        Ok(())
    }

    /// One node's code and data, linked and mapped. Dropping it takes the memory away.
    pub struct Image {
        base: usize,
        len: usize,
        /// Address of the registered unwind table, or 0.
        table: usize,
        /// The registered `catch` continuation addresses, and the error of Windows if it refused.
        ehcont: (Vec<u64>, Option<u32>),
        exports: HashMap<String, u64>,
        stats: Stats,
        /// The image's place in the runtime's thread-local arena.
        tls: Option<crate::tls::win::Place>,
    }

    // SAFETY: the image is immutable after `load`; the pointers it gives are plain addresses.
    unsafe impl Send for Image {}
    unsafe impl Sync for Image {}

    impl Image {
        /// Link `objects` (every `.o` that one rustc call made) against `rt` and map the result.
        pub fn load(objects: &[&[u8]], rt: &Runtime) -> Result<Image, String> {
            Image::load_with(objects, rt, true)
        }

        /// `load`, with the unwind table left out when `unwind` is false: the broken variant of
        /// the panic test, in which Windows cannot walk the node's frames.
        pub fn load_with(objects: &[&[u8]], rt: &Runtime, unwind: bool) -> Result<Image, String> {
            Image::load_placed(objects, rt, unwind, false, None)
        }

        /// `load` with the system grant: the system names come from the DLLs of `libs`, and an
        /// import record of the bundle's archives names the DLL of its symbol.
        pub fn load_granted(objects: &[&[u8]], rt: &Runtime, libs: &crate::Libraries) -> Result<Image, String> {
            Image::load_placed(objects, rt, true, false, Some(libs))
        }

        /// `load` at the placement before round 5: within 1.75 GiB of the runtime and no
        /// nearer by intent, so that on ARM64 every call into the runtime goes through a veneer.
        /// The bench's broken variant of the placement; nothing else uses it.
        pub fn load_far(objects: &[&[u8]], rt: &Runtime) -> Result<Image, String> {
            Image::load_placed(objects, rt, true, true, None)
        }

        fn load_placed(objects: &[&[u8]], rt: &Runtime, unwind: bool, far: bool, libs: Option<&crate::Libraries>) -> Result<Image, String> {
            Image::load_plan(Plan::new(objects)?, rt, unwind, far, libs)
        }

        /// r8/M: map and link a plan that the capability gate has read (`caps::load`): one
        /// parse for the check and the link.
        pub(crate) fn load_plan(mut plan: Plan, rt: &Runtime, unwind: bool, far: bool, libs: Option<&crate::Libraries>) -> Result<Image, String> {
            let here = if cfg!(target_arch = "aarch64") { crate::Arch::Aarch64 } else { crate::Arch::X86_64 };
            if plan.arch != here {
                return Err(format!("the objects are for {:?}, this process is {here:?}", plan.arch));
            }
            let len = up(plan.size().max(PAGE), PAGE);
            if len != plan.size() {
                return Err("the objects hold no code or data".into());
            }
            // The node's own thread-locals: a place in the runtime's arena, before the link.
            let (tls_at, tls_size, tls_align) = plan.tls();
            let mut place = None;
            if tls_size > 0 {
                let arena = rt.arena.as_ref().ok_or("the node declares thread-local data of its own and the runtime library has no thread-local arena (`goofi_rt_tls_arena`)")?;
                let p = arena.reserve(tls_size, tls_align)?;
                plan.set_tls(arena.index, p.block_offset());
                place = Some(p);
            }
            let base = match reserve(rt, len, far) {
                Ok(base) => base,
                Err(e) => {
                    drop(place);
                    return Err(e);
                }
            };
            // SAFETY: `base` is `len` fresh bytes, committed, zeroed and writable, that only this
            // function knows. The protections are set before any pointer into them leaves.
            unsafe {
                let image = std::slice::from_raw_parts_mut(base as *mut u8, len);
                // A system name of a granted image comes from the grant's DLLs and nowhere else.
                let mut find = |name: &str| match libs {
                    Some(libs) if crate::caps::system_import(name, crate::System::Windows) => libs.find(name).map(|a| (a, false)),
                    // r8/K: under the system grant a bounded name binds the system's own function
                    // from the grant's DLLs, as before; with none of them the checked version.
                    Some(libs) if crate::bounded::is_bounded(name, crate::System::Windows) => libs.find(name).map(|a| (a, false)).or_else(|| rt.find(name)),
                    _ => rt.find(name),
                };
                let linked = match plan.write(base as u64, image, &mut find) {
                    Ok(linked) => linked,
                    Err(e) => {
                        VirtualFree(base as *mut c_void, 0, MEM_RELEASE);
                        return Err(e);
                    }
                };
                // Every thread made from now on starts with the template; this one gets it now.
                if let Some(p) = &mut place {
                    p.publish(base + tls_at);
                }
                let mut old = 0u32;
                let mut protect = |at: usize, size: usize, how: u32| size == 0 || VirtualProtect((base + at) as *mut c_void, size, how, &mut old) != 0;
                if !protect(0, plan.text, PAGE_EXECUTE_READ) || !protect(plan.text, plan.ro, PAGE_READONLY) {
                    let code = GetLastError();
                    VirtualFree(base as *mut c_void, 0, MEM_RELEASE);
                    return Err(format!("VirtualProtect: os error {code}"));
                }
                FlushInstructionCache(GetCurrentProcess(), base as *const c_void, plan.text);
                let mut table = 0;
                if unwind && linked.pdata.1 > 0 {
                    table = base + linked.pdata.0;
                    if RtlAddFunctionTable(table as *const c_void, linked.pdata.1 as u32, base as u64) == 0 {
                        VirtualFree(base as *mut c_void, 0, MEM_RELEASE);
                        return Err("RtlAddFunctionTable refused the unwind table".into());
                    }
                }
                // A refusal is kept, not returned: a process without shadow stacks needs none of it.
                let refused = if unwind { eh_targets(&linked.ehcont, true).err() } else { None };
                if let (Some(p), Some(_)) = (&mut place, &linked.stats.pinned) {
                    // A thread may run a destructor of this node at its exit: the place stays.
                    p.keep();
                }
                Ok(Image { base, len, table, ehcont: (linked.ehcont, refused), exports: linked.exports, stats: linked.stats, tls: place })
            }
        }

        /// Make the node's thread-local data of the calling thread ready: once on each thread
        /// that existed before `load` (the loading thread and every thread made later are
        /// ready already), before node code runs on it. One comparison when it is ready.
        pub fn enter(&self) {
            if let Some(p) = &self.tls {
                p.enter();
            }
        }

        pub fn symbol(&self, name: &str) -> Option<*const u8> {
            self.exports.get(name).map(|a| *a as *const u8)
        }

        pub fn stats(&self) -> &Stats {
            &self.stats
        }

        pub fn range(&self) -> (usize, usize) {
            (self.base, self.len)
        }

        /// How many `catch` continuation addresses the objects name, and the error code of
        /// Windows if it did not take them.
        pub fn eh_targets(&self) -> (usize, Option<u32>) {
            (self.ehcont.0.len(), self.ehcont.1)
        }

        /// The `catch` continuation addresses themselves, for a registration by another process.
        pub fn eh_addresses(&self) -> &[u64] {
            &self.ehcont.0
        }
    }

    impl Drop for Image {
        fn drop(&mut self) {
            if self.stats.pinned.is_some() {
                return;
            }
            // The arena place goes back with the image (`Place` drops after this body).
            // SAFETY: the table and the range are what `load` made. The pages go away and the
            // address range stays reserved: a stale pointer faults and nothing lands there.
            unsafe {
                if self.table != 0 {
                    RtlDeleteFunctionTable(self.table as *const c_void);
                }
                if self.ehcont.1.is_none() {
                    let _ = eh_targets(&self.ehcont.0, false);
                }
                VirtualFree(self.base as *mut c_void, self.len, MEM_DECOMMIT);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// r7/H: rustc 1.97, `--crate-type lib --emit=obj -C opt-level=2 -C codegen-units=1` of: a
    /// `#[no_mangle] extern "C" fn probe_entry` that calls a helper and `kept_import`; a
    /// `pub fn unreached` (a Rust name, so no entry) that calls `dropped_import`; and a
    /// `#[used] static KEEP` that nothing names.
    /// On COFF, `#[used]` of a global is `/INCLUDE:` in `.drectve`.
    #[test]
    fn keeps_what_the_entry_reaches() {
        for arch in ["x86_64", "aarch64"] {
            let mut bytes = crate::directives::fixture(&format!("reach-{arch}-pc-windows-msvc.o"));
            let plan = Plan::new(&[&bytes]).unwrap();
            let names: Vec<&str> = plan.undefined().collect();
            assert_eq!(names, ["kept_import"], "{arch}: an import of a dropped section is no import");
            let o = &plan.objects[0];
            let home = |name: &str| o.symbols.iter().flatten().find(|s| s.name.ends_with(name)).unwrap().section as usize - 1;
            let kept = |s: usize| o.sections[s].zone != Zone::Skip;
            assert!(kept(home("probe_entry")) && kept(home("6helper")) && kept(home("4KEEP")) && !kept(home("9unreached")), "{arch}");
            // The `.pdata` and `.xdata` of a function are associative to it: they follow it, and
            // did not keep it.
            let unwind = |leader: usize| (0..o.sections.len()).filter(move |s| o.sections[*s].leader == Some(leader));
            assert!(unwind(home("9unreached")).count() > 0 && unwind(home("9unreached")).all(|s| !kept(s)), "{arch}");
            assert!(unwind(home("probe_entry")).all(kept), "{arch}");
            // Without its `/INCLUDE:` (the name in it changed), nothing keeps `KEEP`.
            let at = bytes.windows(9).position(|w| w == b"/INCLUDE:").unwrap();
            bytes[at + 9] = b'X';
            let plan = Plan::new(&[&bytes]).unwrap();
            let o = &plan.objects[0];
            let s = o.symbols.iter().flatten().find(|s| s.name.ends_with("4KEEP")).unwrap().section as usize - 1;
            assert_eq!(o.sections[s].zone, Zone::Skip, "{arch}");
        }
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
            let object = crate::directives::fixture(&format!("winmm-coff-{arch}.o"));
            let plan = Plan::new(&[&object]).unwrap();
            let mut names: Vec<&str> = plan.undefined().collect();
            names.sort();
            assert_eq!(names, ["__imp_WSAGetLastError", "__imp_midiInGetNumDevs"], "{arch}");
            assert!(names.iter().all(|n| crate::caps::system_import(crate::caps::undecorate(n, crate::System::Windows), crate::System::Windows)));
            let imports: Vec<crate::archive::Import> = [midi, wsa].iter().map(|r| crate::archive::short_import(&hex(r)).unwrap().unwrap()).collect();
            // A made-up base address for each DLL; the export lies at its base plus the name's length.
            let dll_base = |dll: &str| if dll == "winmm.dll" { 0x7ff0_0000_0000u64 } else { 0x7ff1_0000_0000 };
            let mut find = |name: &str| imports.iter().find(|i| i.symbol == name).map(|i| (dll_base(&i.dll) + name.len() as u64, false));
            let mut image = vec![0u8; plan.size()];
            plan.write(0x1_4000_0000, &mut image, &mut find).unwrap();
            for (i, name) in plan.slots.iter().enumerate() {
                let at = plan.slot_base + i * 8;
                let value = u64::from_le_bytes(image[at..at + 8].try_into().unwrap());
                let bare = &name["__imp_".len()..];
                let want = if bare == "midiInGetNumDevs" { 0x7ff0_0000_0000 } else { 0x7ff1_0000_0000 } + bare.len() as u64;
                assert_eq!(value, want, "{arch} {name}");
            }
            // With no record and no DLL for a name, the link fails by name.
            let why = plan.write(0x1_4000_0000, &mut vec![0u8; plan.size()], &mut |_| None).map(|_| ()).unwrap_err();
            assert!(why.contains("WSAGetLastError") || why.contains("midiInGetNumDevs"), "{why}");
        }
    }

    /// One ARM64 COFF object: `entry` is `bl rt_fn; ret`, and `rt_fn` is a function of the runtime.
    fn call_object() -> Vec<u8> {
        let (text, reloc, symtab) = (20 + 40, 20 + 40 + 8, 20 + 40 + 8 + 10);
        let mut o = Vec::new();
        o.extend(MACHINE_ARM64.to_le_bytes());
        o.extend(1u16.to_le_bytes());
        o.extend(0u32.to_le_bytes());
        o.extend((symtab as u32).to_le_bytes());
        o.extend(3u32.to_le_bytes());
        o.extend(0u32.to_le_bytes());
        o.extend(b".text\0\0\0");
        for v in [0u32, 0, 8, text as u32, reloc as u32, 0] {
            o.extend(v.to_le_bytes());
        }
        o.extend(1u16.to_le_bytes());
        o.extend(0u16.to_le_bytes());
        o.extend((SCN_CODE | SCN_EXECUTE | 0x4000_0000 | 0x30_0000).to_le_bytes());
        o.extend(0x9400_0000u32.to_le_bytes());
        o.extend(0xd65f_03c0u32.to_le_bytes());
        o.extend(0u32.to_le_bytes());
        o.extend(1u32.to_le_bytes());
        o.extend(arm::BRANCH26.to_le_bytes());
        for (name, section, class) in [(b".text\0\0\0", 1i16, 3u8), (b"rt_fn\0\0\0", 0, CLASS_EXTERNAL), (b"entry\0\0\0", 1, CLASS_EXTERNAL)] {
            o.extend(name);
            o.extend(0u32.to_le_bytes());
            o.extend(section.to_le_bytes());
            o.extend(0x20u16.to_le_bytes());
            o.push(class);
            o.push(0);
        }
        o.extend(4u32.to_le_bytes());
        o
    }

    /// Where the placement puts an image of `len` bytes for a runtime library of 6 MiB at
    /// `rt`, in an address space that is free but for that library: the first hole of the
    /// nearest window, as `os::reserve` asks Windows.
    fn place(arch: Arch, rt: usize, len: usize, far: bool) -> usize {
        let modules = [(rt, 0x60_0000)];
        let mut region = |at: usize| Some(if at < rt { (0, rt, true) } else if at < rt + 0x60_0000 { (rt, 0x60_0000, false) } else { (rt + 0x60_0000, usize::MAX / 2, true) });
        let mut take = Some;
        windows(arch, far).iter().find_map(|reach| reserve_within(&modules, len, *reach, &mut region, &mut take)).expect("a hole")
    }

    /// Link the call object at `base` against `rt_fn` at `target`: the stubs it needed and the
    /// address its `bl` reaches.
    fn link(base: u64, target: u64) -> (usize, u64) {
        let object = call_object();
        let plan = Plan::new(&[&object]).expect("the plan");
        let mut image = vec![0u8; plan.size()];
        let linked = plan.write(base, &mut image, &mut |name| (name == "rt_fn").then_some((target, true))).expect("the link");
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
            let relocs: Vec<(u32, u32, u16)> = sites.iter().map(|at| (*at, 1, REL_REL32)).collect();
            let object = object(MACHINE_AMD64, &[Sec(".text", TEXT, code, &relocs)], &[("entry", 1, CLASS_EXTERNAL), ("free", 0, CLASS_EXTERNAL)]);
            let plan = Plan::new(&[&object]).expect("the plan");
            let mut image = vec![0u8; plan.size()];
            plan.write(base, &mut image, &mut |name| (name == "free").then_some((far, false))).map(|l| (l.stats.stubs, image))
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

    /// r9/Q: `cl.exe` names the image's base for a table it indexes (`lea rcx, __ImageBase`). The
    /// loader defines it: it is no undefined name, and the reference reads the base.
    #[test]
    fn the_image_base_is_the_loaders_own_name() {
        let base = 0x7ff8_1000_0000u64;
        // lea rcx, [rip + __ImageBase]
        let code = [0x48, 0x8d, 0x0d, 0, 0, 0, 0];
        let object = object(MACHINE_AMD64, &[Sec(".text", TEXT, &code, &[(3, 1, REL_REL32)])], &[("entry", 1, CLASS_EXTERNAL), ("__ImageBase", 0, CLASS_EXTERNAL)]);
        let plan = Plan::new(&[&object]).expect("the plan");
        assert_eq!(plan.undefined().collect::<Vec<_>>(), Vec::<&str>::new());
        let mut image = vec![0u8; plan.size()];
        plan.write(base, &mut image, &mut |_| None).expect("the image");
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
            &[Sec(".text", TEXT, &code, &[(4, 1, REL_ADDR32NB)]), Sec(".rdata", 0x40 | 0x4000_0000 | 0x40_0000, &table, &[])],
            &[("entry", 1, CLASS_EXTERNAL), ("table", 2, CLASS_EXTERNAL)],
        );
        let plan = Plan::new(&[&object]).expect("the plan");
        let mut image = vec![0u8; plan.size()];
        plan.write(base, &mut image, &mut |_| None).expect("the image");
        let field = u32::from_le_bytes(image[4..8].try_into().unwrap());
        let table_at = image.windows(32).position(|w| w == table).expect("the table is loaded") as u32;
        assert_eq!(field, table_at.wrapping_sub(8));
    }

    /// x86-64 keeps its one window: a `rel32` call reaches 2 GiB, so the image placed there
    /// already calls the runtime directly.
    #[test]
    fn x86_64_keeps_its_window() {
        assert_eq!(windows(Arch::X86_64, false), &[0x7000_0000]);
        let rt = 0x7ffa_4000_0000usize;
        assert!(place(Arch::X86_64, rt, 0x1_0000, false).abs_diff(rt) <= crate::call_reach(Arch::X86_64));
    }

    /// One section of a made-up object: name, characteristics, bytes, relocations (offset,
    /// symbol index, type).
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

    const TEXT: u32 = SCN_CODE | SCN_EXECUTE | 0x4000_0000 | 0x30_0000;
    const DATA: u32 = 0x40 | 0x4000_0000 | SCN_WRITE | 0x40_0000;
    /// rustc's import cell: a writable COMDAT section of eight bytes.
    const CELL: u32 = DATA | SCN_LNK_COMDAT;
    const X: &str = "_RNvNCNKNvCs1if6D3Wy9sF_4zdep4MINE0s_023___RUST_STD_INTERNAL_VAL";

    /// The objects of a dependency crate's rlib with one `thread_local!`, as rustc writes them for
    /// Windows (run 25; `zdep`): the access, the data, and rustc's import cell `__imp_X` = `&X`.
    /// `native`: `X` in `.tls$`, read by a section-relative offset. Emulated: the data is
    /// `__emutls_v.X` and the cell names `X`, which nothing defines. `used`: a loaded section
    /// also names the cell (the control: the cell is read, so the old rules apply to it).
    fn dep_tls(arch: Arch, native: bool, used: bool) -> Vec<u8> {
        let (machine, secrel, rel32, addr64) = match arch {
            Arch::X86_64 => (MACHINE_AMD64, REL_SECREL, REL_REL32, REL_ADDR64),
            Arch::Aarch64 => (MACHINE_ARM64, arm::SECREL, arm::REL32, arm::ADDR64),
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

    /// Plan and link at a made-up base, with a place in the arena; nothing outside the image
    /// resolves. The undefined names and the link's answer.
    fn dry(object: &[u8]) -> (Vec<String>, Result<Stats, String>) {
        let mut plan = Plan::new(&[object]).expect("the plan");
        plan.set_tls(7, 0x40);
        let undefined = plan.undefined().map(str::to_string).collect();
        let mut image = vec![0u8; plan.size()];
        (undefined, plan.write(0x7ff8_1000_0000, &mut image, &mut |_| None).map(|l| l.stats))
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
            assert!(why.contains("only a section-relative offset can name it"), "{arch:?}: {why}");
            let object = dep_tls(arch, false, true);
            let (undefined, _) = dry(&object);
            assert_eq!(undefined, vec![X.to_string()], "{arch:?} emulated");
            let why = crate::caps::inspect(&[&object]).expect("the report").refusal(crate::caps::Caps::grantable()).expect("a refusal");
            assert!(why.contains("unknown"), "{arch:?}: {why}");
        }
    }
}
