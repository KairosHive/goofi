//! coffcheck: link the COFF objects of a directory against made-up addresses. What a machine
//! without Windows can check of the objects rustc makes for Windows: every section, symbol and
//! relocation is one the linker takes, and which names the objects want from outside.
//! usage: coffcheck <dir of .o> [far]      `far` puts the runtime 4 GiB away from the image.
use std::collections::BTreeSet;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let far = args.get(1).is_some_and(|a| a == "far");
    let mut paths: Vec<_> = std::fs::read_dir(&args[0]).expect("the directory").filter_map(|e| Some(e.ok()?.path())).filter(|p| p.extension().is_some_and(|x| x == "o")).collect();
    paths.sort();
    let files: Vec<Vec<u8>> = paths.iter().map(|p| std::fs::read(p).expect("an object")).collect();
    let slices: Vec<&[u8]> = files.iter().map(|f| &**f).collect();
    let plan = match objload::coff::Plan::new(&slices) {
        Ok(plan) => plan,
        Err(e) => return println!("{}: REFUSED at parse: {e}", args[0]),
    };
    let base = 0x7ff8_1000_0000u64;
    let mut next = base + if far { 0x1_0000_0000 } else { 0x1000_0000 };
    let (mut c, mut unknown) = (BTreeSet::new(), BTreeSet::new());
    let mut image = vec![0u8; plan.size()];
    let linked = plan.write(base, &mut image, &mut |name| {
        next += 64;
        let rust = name.starts_with("_ZN") || name.starts_with("_R") || name.starts_with("__rust") || name.starts_with("__rdl") || name.contains("_rt_tag_") || name == "rust_eh_personality" || name == "rust_begin_unwind";
        if rust {
            Some((next, true))
        } else if objload::system_symbol(name, true) {
            c.insert(name.to_string());
            Some((next, false))
        } else {
            unknown.insert(name.to_string());
            None
        }
    });
    match linked {
        Ok(l) => {
            let s = l.stats;
            println!(
                "{}: {} objects LINK: text {} ro {} rw {}, {} sections, {} relocations, {} of the runtime, {} C, {} slots, {} stubs, {} unwind entries; entries: {:?}",
                args[0], files.len(), s.text, s.ro, s.rw, s.sections, s.relocations, s.from_runtime, s.from_system, s.got_slots, s.stubs, s.unwind_entries,
                l.exports.keys().filter(|k| k.starts_with("goofi_") || k.starts_with("probe_")).collect::<BTreeSet<_>>()
            );
        }
        Err(e) => println!("{}: REFUSED: {e}", args[0]),
    }
    println!("  C and system names: {}", c.into_iter().collect::<Vec<_>>().join(" "));
    println!("  names not on the list (only an error when a relocation uses one): {}", unknown.into_iter().collect::<Vec<_>>().join(" "));
}
