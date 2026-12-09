//! objcheck: link the objects of a directory against made-up addresses, for any target: what a
//! machine without that target's system can check of the objects rustc makes for it. Every
//! section, symbol and relocation is one the linker takes; the names wanted from outside.
//! usage: objcheck <dir of .o> [near|old|far] [system]
//!   near: the runtime 64 MiB above the image (the placement the loader asks for)
//!   old:  the runtime 1.75 GiB above the image (the Windows placement before round 5: beyond
//!         the reach of an ARM64 `BL`, within that of `ADRP` and of an x86-64 `rel32`)
//!   far:  the runtime 6 GiB above the image (beyond the reach of every short form)
//!   system: (r7/H) a name of the system class gets a made-up address, as under the system grant
use std::collections::BTreeSet;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = args.get(1).map_or("near", |a| a.as_str());
    let mut paths: Vec<_> = std::fs::read_dir(&args[0]).expect("the directory").filter_map(|e| Some(e.ok()?.path())).filter(|p| p.extension().is_some_and(|x| x == "o")).collect();
    paths.sort();
    // The objects inside each `.rlib` of the directory (a dependency crate) join the image.
    let rlibs: Vec<Vec<u8>> = std::fs::read_dir(&args[0]).expect("the directory").filter_map(|e| Some(e.ok()?.path())).filter(|p| p.extension().is_some_and(|x| x == "rlib")).map(|p| std::fs::read(p).expect("an rlib")).collect();
    let mut files: Vec<Vec<u8>> = paths.iter().map(|p| std::fs::read(p).expect("an object")).collect();
    for rlib in &rlibs {
        files.extend(objload::archive::objects(rlib).expect("an archive").into_iter().map(|(_, d)| d.to_vec()));
    }
    let slices: Vec<&[u8]> = files.iter().map(|f| &**f).collect();
    let base = 0x7ff8_1000_0000u64;
    let start = base + match mode {
        "far" => 0x1_8000_0000,
        "old" => 0x7000_0000,
        _ => 0x400_0000,
    };
    let granted = args.iter().any(|a| a == "system" || a == "granted");
    let mut fake = Fake { next: start, c: BTreeSet::new(), unknown: BTreeSet::new(), system: objload::System::Linux, granted };
    let head = slices.first().map(|f| &f[..4]).unwrap_or(&[]);
    let result = if head == b"\x7fELF" {
        objload::elf::Plan::new(&slices).and_then(|plan| {
            let mut image = vec![0u8; plan.size()];
            plan.write(base, &mut image, &mut fake).map(|l| (l.stats, l.exports.into_keys().collect::<Vec<_>>()))
        })
    } else if head == [0xcf, 0xfa, 0xed, 0xfe] {
        fake.system = objload::System::Macos;
        objload::macho::Plan::new(&slices).and_then(|mut plan| {
            // A made-up thunk and key of the runtime's thread-local block: what `os::Image::load` sets.
            plan.set_tls(base + 0x8000_0000, 7);
            let mut image = vec![0u8; plan.size()];
            // The data mapping lies just above the code mapping.
            let data = base + plan.text as u64 + 0x10_0000;
            plan.write(base, data, &mut image, &mut fake).map(|l| (l.stats, l.exports.into_keys().collect::<Vec<_>>()))
        })
    } else {
        fake.system = objload::System::Windows;
        objload::coff::Plan::new(&slices).and_then(|mut plan| {
            // A made-up place in the runtime's thread-local arena: what `os::Image::load` sets.
            plan.set_tls(7, 0x40);
            let mut image = vec![0u8; plan.size()];
            plan.write(base, &mut image, &mut |name| fake.lookup(name)).map(|l| (l.stats, l.exports.into_keys().collect::<Vec<_>>()))
        })
    };
    match result {
        Ok((s, exports)) => println!(
            "{}: {} objects LINK: text {} ro {} rw {}, {} sections, {} dropped, {} relocations, {} of the runtime, {} C, {} slots, {} stubs, {} unwind entries, {} without DWARF unwind, tls {}; entries: {:?}",
            args[0], files.len(), s.text, s.ro, s.rw, s.sections, s.dropped, s.relocations, s.from_runtime, s.from_system, s.got_slots, s.stubs, s.unwind_entries, s.no_dwarf, s.tls,
            exports.iter().filter(|k| k.starts_with("goofi_") || k.starts_with("probe_")).collect::<BTreeSet<_>>()
        ),
        Err(e) => println!("{}: REFUSED: {e}", args[0]),
    }
    println!("  C and system names: {}", fake.c.into_iter().collect::<Vec<_>>().join(" "));
    println!("  names not on the list (only an error when a relocation uses one): {}", fake.unknown.into_iter().collect::<Vec<_>>().join(" "));
    // What the loader decides before it maps memory: the linker directives and the classes.
    let decided = objload::caps::directives(&slices).and_then(|_| objload::caps::inspect(&slices));
    match decided {
        Ok(report) => println!("  capabilities: asks `{}`; under grant none: {}", report.caps(), report.refusal(objload::caps::Caps::default()).unwrap_or_else(|| "loads".into())),
        Err(why) => println!("  capabilities: REFUSED before mapping: {why}"),
    }
}

struct Fake {
    next: u64,
    c: BTreeSet<String>,
    unknown: BTreeSet<String>,
    system: objload::System,
    /// r7/H: answer the names of the system class, as the grant's libraries would.
    granted: bool,
}

impl Fake {
    fn lookup(&mut self, name: &str) -> Option<(u64, bool)> {
        self.next += 64;
        // The runtime's own C exports: the emulated-TLS entry and its bridge.
        if objload::rust_symbol(name) || name == objload::elf::BRIDGE_FN || name == "__emutls_get_address" {
            Some((self.next, true))
        } else if objload::system_symbol(name, self.system) || (self.granted && objload::caps::system_import(name, self.system)) {
            self.c.insert(name.to_string());
            Some((self.next, false))
        } else {
            self.unknown.insert(name.to_string());
            None
        }
    }
}

impl objload::elf::Host for Fake {
    fn find(&mut self, name: &str) -> Option<(u64, bool)> {
        self.lookup(name)
    }
    fn tls_template(&mut self, _bytes: Vec<u8>, _align: usize) -> u64 {
        1 << 63
    }
    fn tls_runtime(&mut self, name: &str) -> Option<(u64, u64)> {
        objload::rust_symbol(name).then_some((1, 64))
    }
    fn tls_entry(&mut self) -> u64 {
        self.next += 64;
        self.next
    }
    fn granted(&mut self, name: &str) -> Option<Result<u64, String>> {
        (self.granted && objload::caps::system_import(name, self.system)).then(|| Ok(self.lookup(name).map_or(0, |f| f.0)))
    }
}

impl objload::macho::Host for Fake {
    fn find(&mut self, name: &str) -> Option<(u64, bool)> {
        self.lookup(name)
    }
    fn selector(&mut self, _name: &str) -> Option<u64> {
        self.granted.then_some(0x1000)
    }
    fn granted(&mut self, name: &str) -> Option<Result<u64, String>> {
        (self.granted && objload::caps::system_import(name, self.system)).then(|| Ok(self.lookup(name).map_or(0, |f| f.0)))
    }
    fn tlv(&mut self, name: &str) -> Option<u64> {
        self.lookup(name).map(|f| f.0)
    }
}
