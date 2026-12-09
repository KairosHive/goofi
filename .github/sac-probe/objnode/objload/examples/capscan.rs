//! capscan: what the objects of a node ask for, for any of the six targets, with no memory mapped.
//! usage:
//!   capscan <dir of .o and .rlib> ...                one line for each node: its classes, and the names of each
//!   capscan --imports <dir of .o> ...      every import: its classes and its name as a person reads it
//!   capscan --grant <classes> <dir> ...    OK or REFUSED, as the loader decides before mapping
//!   capscan --dlls <dir> ...               (r7/G) each `system` C name and the DLL its import record
//!                                          in the directory's archives names (Windows objects)
use std::path::Path;

fn objects(dir: &Path) -> Vec<Vec<u8>> {
    let mut paths: Vec<_> = std::fs::read_dir(dir).expect("a directory").filter_map(|e| Some(e.ok()?.path())).filter(|p| p.extension().is_some_and(|x| x == "o" || x == "rlib")).collect();
    paths.sort();
    let mut out = Vec::new();
    for p in &paths {
        let bytes = std::fs::read(p).expect("an object");
        if p.extension().is_some_and(|x| x == "rlib") {
            out.extend(objload::archive::objects(&bytes).expect("an rlib").into_iter().map(|(_, d)| d.to_vec()));
        } else {
            out.push(bytes);
        }
    }
    out
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--dlls") {
        args.remove(0);
        args.iter().for_each(|dir| dlls(Path::new(dir)));
        return;
    }
    let imports = args.first().is_some_and(|a| a == "--imports");
    let grant = if args.first().is_some_and(|a| a == "--grant") {
        let g = objload::caps::Caps::parse_grant(&args[1]).expect("a grant");
        args.drain(..2);
        Some(g)
    } else {
        None
    };
    if imports {
        args.remove(0);
    }
    for dir in &args {
        let files = objects(Path::new(dir));
        let slices: Vec<&[u8]> = files.iter().map(|f| &**f).collect();
        let label = Path::new(dir).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let (system, names) = match objload::caps::imports(&slices) {
            Ok(x) => x,
            Err(e) => {
                println!("{label}\tERROR\t{e}");
                continue;
            }
        };
        if imports {
            for name in &names {
                let bare = objload::caps::undecorate(name, system);
                let class = if objload::caps::tag_of(bare).is_some() { "tag".to_string() } else { objload::caps::classify(bare, system).to_string() };
                println!("{label}\t{class}\t{}\t{name}", objload::caps::readable(bare));
            }
            continue;
        }
        let report = objload::caps::Report::of(names.iter().map(String::as_str), system);
        if let Some(grant) = grant {
            let directives = objload_directives(&slices);
            match (directives, report.refusal(grant)) {
                (Err(e), _) | (Ok(()), Some(e)) => println!("{label}\tREFUSED\t{e}"),
                (Ok(()), None) => println!("{label}\tOK\t{}", report.caps()),
            }
            continue;
        }
        let needs: Vec<String> = report.needs.values().map(|(c, n)| format!("{c}: {}", n.join(" | "))).collect();
        println!("{label}\t{}\tpure={}\t{}", report.caps(), report.pure, needs.join(" ;; "));
    }
}

/// The linker-directive rule, through the public check of a dry run.
fn objload_directives(slices: &[&[u8]]) -> Result<(), String> {
    objload::caps::directives(slices)
}

/// r7/G: the `system` C names of a directory's objects, each with the DLL of its import record.
fn dlls(dir: &Path) {
    let files = objects(dir);
    let slices: Vec<&[u8]> = files.iter().map(|f| &**f).collect();
    let (system, names) = objload::caps::imports(&slices).expect("the imports");
    let mut records = std::collections::HashMap::new();
    for entry in std::fs::read_dir(dir).expect("a directory").flatten() {
        let p = entry.path();
        if p.extension().is_some_and(|x| x == "rlib" || x == "lib") {
            for i in objload::archive::imports(&std::fs::read(&p).expect("an archive")).expect("the records") {
                records.insert(i.symbol.clone(), i.dll.to_ascii_lowercase());
            }
        }
    }
    let mut by_dll = std::collections::BTreeMap::<String, Vec<String>>::new();
    for name in &names {
        let bare = objload::caps::undecorate(name, system);
        if objload::caps::tag_of(bare).is_some() || objload::caps::classify(bare, system).to_string() != "system" || !(bare.is_ascii() && !bare.starts_with('_') || bare.starts_with("__imp_")) {
            continue;
        }
        let c = bare.trim_start_matches("__imp_");
        by_dll.entry(records.get(c).cloned().unwrap_or_else(|| "(no import record)".into())).or_default().push(c.to_string());
    }
    for (dll, names) in by_dll {
        println!("{}\t{dll}\t{}\t{}", dir.display(), names.len(), names.join(" "));
    }
}
