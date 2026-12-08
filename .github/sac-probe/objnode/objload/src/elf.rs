//! ELF x86-64 relocatable objects (Linux): map the sections, resolve the symbols, apply the
//! relocations, register the unwind tables. What rustc emits for a node file with
//! `--emit=obj -C opt-level=3` needs five relocation types; this file applies those and the few
//! beside them that LLVM can choose, and refuses every other one by number.
//!
//! One image is one crate: the objects of its codegen units, linked together.

use std::collections::HashMap;
use std::ffi::{c_void, CString};
use std::path::Path;

use crate::tls::{self, Index, Template, EMULATED};
use crate::{up, Bytes, Stats, PAGE};

const SHT_PROGBITS: u32 = 1;
const SHT_SYMTAB: u32 = 2;
const SHT_RELA: u32 = 4;
const SHT_NOBITS: u32 = 8;
const SHT_REL: u32 = 9;
const SHT_INIT_ARRAY: u32 = 14;
const SHT_FINI_ARRAY: u32 = 15;
const SHT_PREINIT_ARRAY: u32 = 16;
const SHT_X86_64_UNWIND: u32 = 0x7000_0001;

const SHF_WRITE: u64 = 1;
const SHF_ALLOC: u64 = 2;
const SHF_EXECINSTR: u64 = 4;
const SHF_TLS: u64 = 0x400;

const SHN_UNDEF: u16 = 0;
const SHN_ABS: u16 = 0xfff1;

const STB_LOCAL: u8 = 0;
const STB_WEAK: u8 = 2;
const STT_SECTION: u8 = 3;
const STT_FILE: u8 = 4;
const STT_TLS: u8 = 6;

const R_64: u32 = 1;
const R_PC32: u32 = 2;
const R_PLT32: u32 = 4;
const R_GOTPCREL: u32 = 9;
const R_32: u32 = 10;
const R_32S: u32 = 11;
const R_DTPOFF64: u32 = 17;
const R_TLSGD: u32 = 19;
const R_TLSLD: u32 = 20;
const R_DTPOFF32: u32 = 21;
const R_PC64: u32 = 24;
const R_GOTPCRELX: u32 = 41;
const R_REX_GOTPCRELX: u32 = 42;

/// One far-call stub: `jmp *2(%rip)`, `ud2`, and the address it jumps to.
const STUB: usize = 16;

extern "C" {
    // libgcc's registry of unwind tables that no loaded library owns.
    fn __register_frame(begin: *const u8);
    fn __deregister_frame(begin: *const u8);
}

/// The libraries a node object is linked against: files goofi ships, opened by the system loader.
pub struct Runtime {
    /// Each library's handle and the range its image occupies.
    libraries: Vec<(*mut c_void, usize, usize)>,
}

// The handles are process-wide and never closed.
unsafe impl Send for Runtime {}
unsafe impl Sync for Runtime {}

impl Runtime {
    pub fn open<P: AsRef<Path>>(paths: &[P]) -> Result<Runtime, String> {
        let mut libraries = Vec::new();
        for path in paths {
            let path = path.as_ref();
            let c = CString::new(path.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
            // SAFETY: a plain dlopen; the symbols are bound now and stay private to the handle.
            let handle = unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
            if handle.is_null() {
                let why = unsafe { std::ffi::CStr::from_ptr(libc::dlerror()) }.to_string_lossy().into_owned();
                return Err(format!("{}: {why}", path.display()));
            }
            let (lo, hi) = extent(handle).ok_or_else(|| format!("{}: no program headers", path.display()))?;
            libraries.push((handle, lo, hi));
        }
        Ok(Runtime { libraries })
    }

    /// The address of `name` in a runtime library, and whether that library itself defines it
    /// (a handle also answers for the C library it depends on).
    fn find(&self, name: &str) -> Option<(usize, bool)> {
        let c = CString::new(name).ok()?;
        for (handle, lo, hi) in &self.libraries {
            let addr = unsafe { libc::dlsym(*handle, c.as_ptr()) } as usize;
            if addr != 0 {
                return Some((addr, addr >= *lo && addr < *hi));
            }
        }
        let addr = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c.as_ptr()) } as usize;
        (addr != 0).then_some((addr, false))
    }
}

/// The address range of a loaded library, from its link map and program headers.
fn extent(handle: *mut c_void) -> Option<(usize, usize)> {
    #[repr(C)]
    struct LinkMap {
        addr: usize,
        name: *const libc::c_char,
    }
    let mut map: *const LinkMap = std::ptr::null();
    // SAFETY: RTLD_DI_LINKMAP stores a `link_map *`.
    if unsafe { libc::dlinfo(handle, libc::RTLD_DI_LINKMAP, &mut map as *mut _ as *mut c_void) } != 0 || map.is_null() {
        return None;
    }
    struct Find {
        base: usize,
        range: Option<(usize, usize)>,
    }
    unsafe extern "C" fn visit(info: *mut libc::dl_phdr_info, _size: usize, data: *mut c_void) -> i32 {
        let find = &mut *(data as *mut Find);
        let info = &*info;
        if info.dlpi_addr as usize != find.base {
            return 0;
        }
        let (mut lo, mut hi) = (usize::MAX, 0);
        for i in 0..info.dlpi_phnum as usize {
            let ph = &*info.dlpi_phdr.add(i);
            if ph.p_type == libc::PT_LOAD {
                lo = lo.min(find.base + ph.p_vaddr as usize);
                hi = hi.max(find.base + (ph.p_vaddr + ph.p_memsz) as usize);
            }
        }
        find.range = Some((lo, hi));
        1
    }
    let mut find = Find { base: unsafe { (*map).addr }, range: None };
    unsafe { libc::dl_iterate_phdr(Some(visit), &mut find as *mut Find as *mut c_void) };
    find.range
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Zone {
    /// Not loaded: symbol tables, notes, debug sections.
    None,
    Text,
    /// Read-only once the relocations are in: constants, vtables (`.data.rel.ro`), unwind tables.
    Ro,
    Rw,
    Tls,
}

struct Section<'a> {
    name: &'a str,
    kind: u32,
    off: usize,
    size: usize,
    info: usize,
    align: usize,
    zone: Zone,
    unwind: bool,
    /// The offset in its zone at layout, then the address (for `Tls`: the offset in the block).
    addr: usize,
}

struct Symbol<'a> {
    name: &'a str,
    bind: u8,
    kind: u8,
    shndx: u16,
    value: usize,
}

struct Rela {
    target: usize,
    offset: usize,
    kind: u32,
    sym: usize,
    addend: i64,
}

struct Object<'a> {
    bytes: Bytes<'a>,
    sections: Vec<Section<'a>>,
    symbols: Vec<Symbol<'a>>,
    relas: Vec<Rela>,
}

/// What a relocation's symbol is, once the objects are seen together.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Target {
    /// Defined by object `.0` as its symbol `.1`.
    Here(usize, usize),
    /// Defined outside the image: an index into the names to resolve.
    Outside(usize),
}

fn parse(bytes: &[u8]) -> Result<Object<'_>, String> {
    let b = Bytes(bytes);
    if b.at(0, 4)? != b"\x7fELF" || b.u8(4)? != 2 || b.u8(5)? != 1 {
        return Err("not a 64-bit little-endian ELF file".into());
    }
    if b.u16(16)? != 1 {
        return Err("not a relocatable object (a linked library is refused here)".into());
    }
    if b.u16(18)? != 62 {
        return Err("not an x86-64 object".into());
    }
    let shoff = b.u64(40)? as usize;
    let (shentsize, shnum, shstrndx) = (b.u16(58)? as usize, b.u16(60)? as usize, b.u16(62)? as usize);
    if shentsize != 64 || shnum == 0 || shstrndx >= shnum {
        return Err("an unusual section table (more than 65279 sections?)".into());
    }
    let names = b.u64(shoff + shstrndx * 64 + 24)? as usize;
    let mut sections: Vec<Section<'_>> = Vec::with_capacity(shnum);
    let mut links = Vec::with_capacity(shnum);
    for i in 0..shnum {
        let h = shoff + i * 64;
        let (kind, flags) = (b.u32(h + 4)?, b.u64(h + 8)?);
        let mut s = Section {
            name: b.cstr(names + b.u32(h)? as usize)?,
            kind,
            off: b.u64(h + 24)? as usize,
            size: b.u64(h + 32)? as usize,
            info: b.u32(h + 44)? as usize,
            align: (b.u64(h + 48)? as usize).max(1),
            zone: Zone::None,
            unwind: false,
            addr: 0,
        };
        links.push(b.u32(h + 40)? as usize);
        if flags & SHF_ALLOC != 0 {
            if matches!(kind, SHT_INIT_ARRAY | SHT_FINI_ARRAY | SHT_PREINIT_ARRAY) || [".ctors", ".dtors", ".init", ".fini"].iter().any(|p| s.name.starts_with(p)) {
                return Err(format!("the object has a static constructor section `{}`", s.name));
            }
            if kind != SHT_PROGBITS && kind != SHT_NOBITS && kind != SHT_X86_64_UNWIND {
                return Err(format!("section `{}` has a type this linker does not load ({kind:#x})", s.name));
            }
            if kind != SHT_NOBITS {
                b.at(s.off, s.size)?;
            }
            s.zone = if flags & SHF_TLS != 0 {
                Zone::Tls
            } else if flags & SHF_EXECINSTR != 0 {
                Zone::Text
            } else if flags & SHF_WRITE != 0 && !s.name.starts_with(".data.rel.ro") {
                Zone::Rw
            } else {
                Zone::Ro
            };
            s.unwind = s.name == ".eh_frame";
        }
        sections.push(s);
    }
    let symtab = sections.iter().position(|s| s.kind == SHT_SYMTAB).ok_or("the object has no symbol table")?;
    let strings = sections.get(links[symtab]).ok_or("a bad string table link")?.off;
    let mut symbols: Vec<Symbol<'_>> = Vec::with_capacity(sections[symtab].size / 24);
    for i in 0..sections[symtab].size / 24 {
        let s = sections[symtab].off + i * 24;
        let info = b.u8(s + 4)?;
        let shndx = b.u16(s + 6)?;
        if (shndx >= 0xff00 && shndx != SHN_ABS) || (shndx < 0xff00 && shndx as usize >= shnum) {
            return Err(format!("symbol {i} lives in a section this linker does not know ({shndx:#x})"));
        }
        symbols.push(Symbol { name: b.cstr(strings + b.u32(s)? as usize)?, bind: info >> 4, kind: info & 0xf, shndx, value: b.u64(s + 8)? as usize });
    }
    let mut relas = Vec::new();
    for s in &sections {
        let loaded = sections.get(s.info).is_some_and(|t| t.zone != Zone::None);
        if s.kind == SHT_REL && loaded {
            return Err(format!("`{}`: relocations without addends are not x86-64", s.name));
        }
        if s.kind != SHT_RELA || !loaded {
            continue;
        }
        for i in 0..s.size / 24 {
            let r = s.off + i * 24;
            let info = b.u64(r + 8)?;
            let sym = (info >> 32) as usize;
            if sym >= symbols.len() {
                return Err("a relocation names no symbol".into());
            }
            relas.push(Rela { target: s.info, offset: b.u64(r)? as usize, kind: info as u32, sym, addend: b.u64(r + 16)? as i64 });
        }
    }
    Ok(Object { bytes: b, sections, symbols, relas })
}

/// One crate's objects, linked and mapped. Dropping it unmaps it, unless it is pinned.
pub struct Image {
    base: usize,
    len: usize,
    eh_frames: Vec<usize>,
    exports: HashMap<String, usize>,
    stats: Stats,
}

// The mapping is plain memory; what runs in it is the caller's contract.
unsafe impl Send for Image {}
unsafe impl Sync for Image {}

impl Image {
    /// Link `objects`, the x86-64 ELF relocatable objects of one crate, against `rt`.
    pub fn load(objects: &[&[u8]], rt: &Runtime) -> Result<Image, String> {
        Image::load_with(objects, rt, true)
    }

    /// [`Image::load`], with the unwind tables registered or (`unwind` false) left out: the
    /// broken variant of the panic fixture, where a panic in the image cannot unwind.
    pub fn load_with(objects: &[&[u8]], rt: &Runtime, unwind: bool) -> Result<Image, String> {
        let mut objects: Vec<Object<'_>> = objects.iter().map(|bytes| parse(bytes)).collect::<Result<_, _>>()?;

        // 1. Bind every relocation's symbol: its own object's definition, else another object's
        // global one, else a name to find outside. (A symbol two units both define, such as the
        // personality reference LLVM adds to each, is the same thing twice; each keeps its own.)
        let mut globals: HashMap<&str, (usize, usize)> = HashMap::new();
        for (o, object) in objects.iter().enumerate() {
            for (i, s) in object.symbols.iter().enumerate() {
                if s.bind != STB_LOCAL && s.shndx != SHN_UNDEF && !s.name.is_empty() {
                    globals.entry(s.name).or_insert((o, i));
                }
            }
        }
        let mut outside: Vec<(&str, bool)> = Vec::new();
        let mut outside_index: HashMap<&str, usize> = HashMap::new();
        let mut bound: Vec<HashMap<usize, Target>> = vec![HashMap::new(); objects.len()];
        for (o, object) in objects.iter().enumerate() {
            for r in &object.relas {
                let s = &object.symbols[r.sym];
                let target = if s.shndx != SHN_UNDEF {
                    Target::Here(o, r.sym)
                } else if let Some((o2, i2)) = globals.get(s.name) {
                    Target::Here(*o2, *i2)
                } else {
                    let n = outside.len();
                    let at = *outside_index.entry(s.name).or_insert(n);
                    if at == n {
                        outside.push((s.name, s.bind == STB_WEAK));
                    }
                    Target::Outside(at)
                };
                bound[o].insert(r.sym, target);
            }
        }

        // 2. Count what the relocations need beside the sections: a slot of the offset table for
        // each symbol reached through it, a pair for each thread-local, a stub for each call
        // that may be out of reach.
        let mut got: HashMap<Target, usize> = HashMap::new();
        let mut pairs: HashMap<Target, usize> = HashMap::new();
        let mut far: HashMap<usize, usize> = HashMap::new();
        let mut local_dynamic = false;
        for (o, object) in objects.iter().enumerate() {
            for r in &object.relas {
                let target = bound[o][&r.sym];
                match (r.kind, target) {
                    (R_GOTPCREL | R_GOTPCRELX | R_REX_GOTPCRELX, _) => {
                        let n = got.len();
                        got.entry(target).or_insert(n);
                    }
                    (R_TLSGD, _) => {
                        let n = pairs.len();
                        pairs.entry(target).or_insert(n);
                    }
                    (R_TLSLD, _) => local_dynamic = true,
                    (R_PC32 | R_PLT32, Target::Outside(name)) => {
                        let n = far.len();
                        far.entry(name).or_insert(n);
                    }
                    _ => {}
                }
            }
        }

        // 3. Layout: three zones in one mapping, so every section reaches every other in 32 bits.
        let zone_index = |z: Zone| match z {
            Zone::Text => 0,
            Zone::Ro => 1,
            _ => 2,
        };
        let mut size = [0usize; 3];
        let (mut tls_size, mut tls_align, mut loaded) = (0, 1, 0);
        for s in objects.iter_mut().flat_map(|o| o.sections.iter_mut()) {
            match s.zone {
                Zone::None => continue,
                Zone::Tls => {
                    tls_size = up(tls_size, s.align);
                    s.addr = tls_size;
                    tls_size += s.size;
                    tls_align = tls_align.max(s.align);
                }
                zone => {
                    let z = zone_index(zone);
                    size[z] = up(size[z], s.align);
                    s.addr = size[z];
                    // libgcc reads `.eh_frame` up to a zero length word: leave one after it.
                    size[z] += s.size + if s.unwind { 8 } else { 0 };
                }
            }
            loaded += 1;
        }
        let stubs_at = up(size[0], 16);
        size[0] = stubs_at + far.len() * STUB;
        let got_at = up(size[1], 16);
        let pairs_at = got_at + got.len() * 8;
        let ld_at = pairs_at + pairs.len() * 16;
        size[1] = ld_at + if local_dynamic { 16 } else { 0 };
        let lens = [up(size[0], PAGE), up(size[1], PAGE), up(size[2], PAGE)];
        let len = lens.iter().sum::<usize>().max(PAGE);
        if len >= 1 << 31 {
            return Err("the image is larger than 2 GiB".into());
        }
        // SAFETY: a fresh private mapping, writable until the relocations are in.
        let base = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) };
        if base == libc::MAP_FAILED {
            return Err(format!("mmap of {len} bytes failed: {}", std::io::Error::last_os_error()));
        }
        let base = base as usize;
        // From here a failure drops `image`, which gives the mapping back.
        let mut image = Image { base, len, eh_frames: Vec::new(), exports: HashMap::new(), stats: Stats::default() };
        let zone_base = [base, base + lens[0], base + lens[0] + lens[1]];
        let (stubs_at, got_at, pairs_at, ld_at) = (stubs_at + zone_base[0], got_at + zone_base[1], pairs_at + zone_base[1], ld_at + zone_base[1]);
        let mut template = vec![0u8; tls_size];
        for object in objects.iter_mut() {
            for s in object.sections.iter_mut() {
                match s.zone {
                    Zone::None => {}
                    Zone::Tls if s.kind != SHT_NOBITS => template[s.addr..s.addr + s.size].copy_from_slice(object.bytes.at(s.off, s.size)?),
                    Zone::Tls => {}
                    zone => {
                        s.addr += zone_base[zone_index(zone)];
                        if s.kind != SHT_NOBITS {
                            // SAFETY: the layout gave this section `size` bytes at `addr` in the mapping.
                            unsafe { std::ptr::copy_nonoverlapping(object.bytes.at(s.off, s.size)?.as_ptr(), s.addr as *mut u8, s.size) };
                        }
                    }
                }
            }
        }
        let objects = objects;

        // 4. Symbol values.
        let mut stats = Stats { text: size[0], ro: size[1], rw: size[2], sections: loaded, relocations: objects.iter().map(|o| o.relas.len()).sum(), got_slots: got.len(), tls: tls_size, ..Stats::default() };
        let mut resolved: HashMap<usize, usize> = HashMap::new();
        let mut address = |target: Target, stats: &mut Stats| -> Result<usize, String> {
            match target {
                Target::Here(o, i) => {
                    let sym = &objects[o].symbols[i];
                    if sym.shndx == SHN_ABS {
                        return Ok(sym.value);
                    }
                    let s = &objects[o].sections[sym.shndx as usize];
                    match s.zone {
                        Zone::None => Err(format!("`{}` lives in `{}`, which is not loaded", sym.name, s.name)),
                        _ => Ok(s.addr + sym.value),
                    }
                }
                Target::Outside(n) => {
                    if let Some(addr) = resolved.get(&n) {
                        return Ok(*addr);
                    }
                    let (name, weak) = outside[n];
                    let addr = if name == "__tls_get_addr" {
                        tls::get_addr as *const () as usize
                    } else {
                        match rt.find(name) {
                            Some((addr, true)) => {
                                stats.from_runtime += 1;
                                addr
                            }
                            Some((addr, false)) if crate::system_symbol(name, false) => {
                                stats.from_system += 1;
                                addr
                            }
                            Some(_) => return Err(format!("`{name}` is neither a symbol of the runtime library nor one of the C symbols a node may use")),
                            None if weak => 0,
                            None => return Err(format!("undefined symbol `{name}`")),
                        }
                    };
                    resolved.insert(n, addr);
                    Ok(addr)
                }
            }
        };
        let thread_local = |target: Target| -> Option<usize> {
            let Target::Here(o, i) = target else { return None };
            let sym = &objects[o].symbols[i];
            objects[o].sections.get(sym.shndx as usize).filter(|s| s.zone == Zone::Tls).map(|s| s.addr + sym.value)
        };
        let name_of = |target: Target| match target {
            Target::Here(o, i) => objects[o].symbols[i].name,
            Target::Outside(n) => outside[n].0,
        };

        // 5. The offset table, the thread-local template and pairs, then the relocations.
        let put64 = |at: usize, v: u64| unsafe { (at as *mut u64).write_unaligned(v) };
        let put32 = |at: usize, v: u32| unsafe { (at as *mut u32).write_unaligned(v) };
        for (target, slot) in &got {
            if thread_local(*target).is_some() {
                return Err(format!("`{}`: initial-exec thread-local access is not supported", name_of(*target)));
            }
            put64(got_at + slot * 8, address(*target, &mut stats)? as u64);
        }
        // The template must be whole before it is registered: apply what relocates it first.
        for (o, object) in objects.iter().enumerate() {
            for r in object.relas.iter().filter(|r| object.sections[r.target].zone == Zone::Tls) {
                if r.kind != R_64 {
                    return Err(format!("relocation {} in a thread-local template", r.kind));
                }
                let at = object.sections[r.target].addr + r.offset;
                let value = (address(bound[o][&r.sym], &mut stats)? as i64 + r.addend) as u64;
                template.get_mut(at..at + 8).ok_or("a relocation past its section")?.copy_from_slice(&value.to_le_bytes());
            }
        }
        let own = (tls_size > 0).then(|| EMULATED | tls::register(Template { bytes: template, align: tls_align }));
        for (target, slot) in &pairs {
            let index = match (thread_local(*target), *target) {
                (Some(offset), _) => Index { module: own.expect("a template"), offset },
                // A thread-local of the runtime library (std's own): glibc's pair for it.
                (None, Target::Outside(n)) => {
                    let (addr, _) = rt.find(outside[n].0).ok_or_else(|| format!("undefined thread-local `{}`", outside[n].0))?;
                    let (module, offset) = tls::locate(addr).ok_or_else(|| format!("`{}` is in no library's thread-local block", outside[n].0))?;
                    stats.from_runtime += 1;
                    Index { module, offset }
                }
                (None, _) => return Err(format!("`{}` is not a thread-local", name_of(*target))),
            };
            // SAFETY: a pair in the read-only zone, still writable.
            unsafe { ((pairs_at + slot * 16) as *mut Index).write_unaligned(index) };
        }
        if local_dynamic {
            let module = own.ok_or("a local-dynamic access with no thread-local section")?;
            unsafe { (ld_at as *mut Index).write_unaligned(Index { module, offset: 0 }) };
        }
        let mut stubs_used: HashMap<usize, usize> = HashMap::new();
        for (o, object) in objects.iter().enumerate() {
            for r in &object.relas {
                let section = &object.sections[r.target];
                if section.zone == Zone::Tls {
                    continue;
                }
                let width = if matches!(r.kind, R_64 | R_PC64 | R_DTPOFF64) { 8 } else { 4 };
                if r.offset + width > section.size {
                    return Err(format!("a relocation past the end of `{}`", section.name));
                }
                let target = bound[o][&r.sym];
                let p = section.addr + r.offset;
                let (pc, a) = (p as i64, r.addend);
                let fits = |v: i64, what: &str| i32::try_from(v).map(|v| v as u32).map_err(|_| format!("`{}` is out of 32-bit reach ({what})", name_of(target)));
                match r.kind {
                    R_64 => put64(p, (address(target, &mut stats)? as i64 + a) as u64),
                    R_PC64 => put64(p, (address(target, &mut stats)? as i64 + a - pc) as u64),
                    R_PC32 | R_PLT32 => {
                        let mut s = address(target, &mut stats)? as i64;
                        if i32::try_from(s + a - pc).is_err() {
                            // A call to a function more than 2 GiB away goes through a stub here.
                            let Target::Outside(name) = target else { return Err(format!("`{}` is out of 32-bit reach", name_of(target))) };
                            let stub = stubs_at + far[&name] * STUB;
                            if stubs_used.insert(name, stub).is_none() {
                                // jmp *2(%rip); ud2; the 64-bit target
                                unsafe { std::ptr::copy_nonoverlapping([0xffu8, 0x25, 2, 0, 0, 0, 0x0f, 0x0b].as_ptr(), stub as *mut u8, 8) };
                                put64(stub + 8, s as u64);
                            }
                            s = stub as i64;
                        }
                        put32(p, fits(s + a - pc, "pc-relative")?);
                    }
                    R_GOTPCREL | R_GOTPCRELX | R_REX_GOTPCRELX => put32(p, fits((got_at + got[&target] * 8) as i64 + a - pc, "offset table")?),
                    R_TLSGD => put32(p, fits((pairs_at + pairs[&target] * 16) as i64 + a - pc, "thread-local pair")?),
                    R_TLSLD => put32(p, fits(ld_at as i64 + a - pc, "thread-local pair")?),
                    R_DTPOFF32 | R_DTPOFF64 => {
                        let v = thread_local(target).ok_or_else(|| format!("`{}` is not a thread-local of this image", name_of(target)))? as i64 + a;
                        if r.kind == R_DTPOFF64 { put64(p, v as u64) } else { put32(p, fits(v, "thread-local offset")?) }
                    }
                    R_32 => {
                        let v = address(target, &mut stats)? as i64 + a;
                        put32(p, u32::try_from(v).map_err(|_| format!("`{}` does not fit 32 bits: compile the node as position-independent code", name_of(target)))?);
                    }
                    R_32S => put32(p, fits(address(target, &mut stats)? as i64 + a, "absolute: compile the node as position-independent code")?),
                    other => return Err(format!("relocation type {other} in `{}` is not one this linker applies", section.name)),
                }
            }
        }
        stats.stubs = stubs_used.len();

        // 6. What the host may look up: the defined global symbols.
        for (name, (o, i)) in &globals {
            if !matches!(objects[*o].symbols[*i].kind, STT_SECTION | STT_FILE | STT_TLS) {
                if let Ok(addr) = address(Target::Here(*o, *i), &mut stats) {
                    image.exports.insert(name.to_string(), addr);
                }
            }
        }

        // 7. Seal: code is never writable and executable at once.
        // SAFETY: the two ranges are whole pages of the mapping.
        unsafe {
            if lens[0] > 0 && libc::mprotect(zone_base[0] as *mut c_void, lens[0], libc::PROT_READ | libc::PROT_EXEC) != 0 {
                return Err(format!("the system refused executable memory: {}", std::io::Error::last_os_error()));
            }
            if lens[1] > 0 && libc::mprotect(zone_base[1] as *mut c_void, lens[1], libc::PROT_READ) != 0 {
                return Err(format!("mprotect: {}", std::io::Error::last_os_error()));
            }
        }
        for s in objects.iter().flat_map(|o| o.sections.iter()).filter(|s| s.unwind && unwind) {
            stats.unwind_entries += entries(s.addr, s.size);
            // SAFETY: a relocated `.eh_frame` with a zero terminator after it, alive until `drop`.
            unsafe { __register_frame(s.addr as *const u8) };
            image.eh_frames.push(s.addr);
        }
        // An image that can leave code running, or a pointer into itself, stays mapped.
        stats.pinned = (tls_size > 0)
            .then(|| "it declares a thread-local, whose destructor can run at any thread's exit".to_string())
            .or_else(|| resolved.keys().find_map(|n| crate::outlives(outside[*n].0)).map(str::to_string));
        image.stats = stats;
        Ok(image)
    }

    /// The address of a global symbol the image defines.
    pub fn symbol(&self, name: &str) -> Option<*const u8> {
        self.exports.get(name).map(|a| *a as *const u8)
    }

    pub fn stats(&self) -> &Stats {
        &self.stats
    }

    /// The mapping: where it starts and how long it is.
    pub fn range(&self) -> (usize, usize) {
        (self.base, self.len)
    }
}

/// The records of an `.eh_frame` section (CIEs and FDEs together): a count for the log.
fn entries(addr: usize, size: usize) -> usize {
    let (mut at, mut n) = (0, 0);
    while at + 4 <= size {
        let len = unsafe { ((addr + at) as *const u32).read_unaligned() } as usize;
        if len == 0 {
            break;
        }
        at += 4 + len;
        n += 1;
    }
    n
}

impl Drop for Image {
    fn drop(&mut self) {
        if self.stats.pinned.is_some() {
            return;
        }
        // SAFETY: the frames were registered by `load`; the range is the mapping `load` made.
        // The range stays reserved with no access, so a stale pointer into it faults and no later
        // mapping can land there.
        unsafe {
            for frame in &self.eh_frames {
                __deregister_frame(*frame as *const u8);
            }
            libc::mmap(self.base as *mut c_void, self.len, libc::PROT_NONE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED | libc::MAP_NORESERVE, -1, 0);
        }
    }
}
