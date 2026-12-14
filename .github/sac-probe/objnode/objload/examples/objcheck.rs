//! objcheck: link the objects of a directory against made-up addresses, for any target: what a
//! machine without that target's system can check of the objects rustc makes for it. Every
//! section, symbol and relocation is one the linker takes; the names wanted from outside.
//! usage: objcheck <dir of .o> [near|old|far] [system]
//!   near: the runtime 64 MiB above the image (the placement the loader asks for)
//!   old:  the runtime 1.75 GiB above the image (the Windows placement before round 5: beyond
//!         the reach of an ARM64 `BL`, within that of `ADRP` and of an x86-64 `rel32`)
//!   far:  the runtime 6 GiB above the image (beyond the reach of every short form)
//!   system: (r7/H) a name of the system class gets a made-up address, as under the system grant
use objload::link::{Block, Var};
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
    let mut fake = Fake { base, next: start, c: BTreeSet::new(), unknown: BTreeSet::new(), system: objload::System::Linux, granted };
    let result = objload::plan::Plan::new(&slices).and_then(|plan| {
        fake.system = plan.format.system();
        let mut image = vec![0u8; plan.size()];
        // macOS: the data mapping lies just above the code mapping.
        let data = base + plan.text as u64 + if fake.system == objload::System::Macos { 0x10_0000 } else { 0 };
        plan.write(base, data, &mut image, &mut fake).map(|l| (l.stats, l.exports.into_keys().collect::<Vec<_>>()))
    });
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
    base: u64,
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
        if objload::rust_symbol(name) || name == objload::plan::BRIDGE_FN || name == "__emutls_get_address" {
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

impl objload::link::Host for Fake {
    fn find(&mut self, name: &str) -> Option<(u64, bool)> {
        self.lookup(name)
    }
    /// A made-up block of each system: what the system's own `tls_block` answers.
    fn tls_block(&mut self, _template: &[u8], _at: u64, _align: usize) -> Result<Block, String> {
        Ok(match self.system {
            objload::System::Linux => Block::Fixed(-0x1000),
            objload::System::Windows => Block::Index(7, 0x40),
            objload::System::Macos => Block::Key(self.base + 0x8000_0000, 7, 0x40),
        })
    }
    fn thread_local(&mut self, name: &str) -> Option<Var> {
        match self.system {
            objload::System::Macos => self.lookup(name).map(|f| Var::Descriptor(f.0)),
            _ => objload::rust_symbol(name).then_some(Var::Pair(1, 64)),
        }
    }
    fn tls_entry(&mut self) -> Option<u64> {
        self.next += 64;
        Some(self.next)
    }
    fn granted(&mut self, name: &str) -> Option<Result<u64, String>> {
        (self.granted && objload::caps::system_import(name, self.system)).then(|| Ok(self.lookup(name).map_or(0, |f| f.0)))
    }
    fn selector(&mut self, _name: &str) -> Option<u64> {
        self.granted.then_some(0x1000)
    }
}
