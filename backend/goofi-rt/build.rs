//! The build tag of this runtime library: one exported symbol whose NAME is a hash of what a node
//! compiled against this build depends on. A node wrapper names it, so the system refuses a node
//! of another build by name before any of its code runs.
//!
//! The hash covers: the compiler (`rustc -vV`: version, commit, LLVM), the target, the flags that
//! change the code's ABI (the encoded RUSTFLAGS, the target features, the panic strategy, the
//! profile), this crate's own files, and the SDK closure: every file of each path dependency
//! this manifest names (the SDK's sources), the lock file (each registry crate's version and
//! checksum) and the workspace manifest (the profile). Rust symbol names alone do not change
//! when a struct of the SDK changes its layout, and a library is placed once under its tag, so
//! a change of this crate is a new tag too.
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if name == "target" || name.to_string_lossy().starts_with('.') {
            continue;
        }
        if path.is_dir() {
            files(&path, out);
        } else {
            out.push(path);
        }
    }
}

/// The directories of the path dependencies the manifest at `here` names (`path = "..."`), and
/// theirs, each once.
fn path_dependencies(here: &Path, out: &mut Vec<PathBuf>) {
    let manifest = std::fs::read_to_string(here.join("Cargo.toml")).unwrap_or_default();
    let named = manifest.split("path").skip(1).filter_map(|rest| rest.trim_start().strip_prefix('=')?.trim_start().strip_prefix('"')?.split('"').next());
    for dir in named.map(|p| here.join(p)).filter_map(|p| p.canonicalize().ok()).collect::<Vec<_>>() {
        if !out.contains(&dir) {
            out.push(dir.clone());
            path_dependencies(&dir, out);
        }
    }
}

fn main() {
    let here = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let mut sdk = vec![here.canonicalize().unwrap_or_else(|_| here.clone())];
    path_dependencies(&here, &mut sdk);
    let lock = here.ancestors().map(|dir| dir.join("Cargo.lock")).find(|p| p.exists()).and_then(|p| p.canonicalize().ok()).unwrap_or_default();
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    let version = std::process::Command::new(&rustc).arg("-vV").output().map(|o| o.stdout).unwrap_or_default();
    // Two hashers with different seeds give 128 bits. `DefaultHasher` is stable within one
    // build of std, which is all a tag needs: the wrapper takes the tag from this library.
    let mut h = [DefaultHasher::new(), DefaultHasher::new()];
    1u8.hash(&mut h[1]);
    let mut feed = |bytes: &[u8]| h.iter_mut().for_each(|h| bytes.hash(h));
    feed(&version);
    feed(env!("CARGO_PKG_VERSION").as_bytes());
    for var in ["TARGET", "CARGO_ENCODED_RUSTFLAGS", "CARGO_CFG_TARGET_FEATURE", "CARGO_CFG_PANIC", "PROFILE", "OPT_LEVEL"] {
        feed(var.as_bytes());
        feed(std::env::var(var).unwrap_or_default().as_bytes());
        println!("cargo:rerun-if-env-changed={var}");
    }
    let mut sources = Vec::new();
    for dir in &sdk {
        files(dir, &mut sources);
        println!("cargo:rerun-if-changed={}", dir.display());
    }
    // The workspace manifest holds the profile of this build.
    let manifest = lock.with_file_name("Cargo.toml");
    sources.extend([lock.clone(), manifest.clone()]);
    sources.sort();
    for path in &sources {
        // Relative to the workspace, so the same sources give the same tag wherever they lie.
        let root = lock.parent().unwrap_or(&here);
        feed(path.strip_prefix(root).unwrap_or(path).to_string_lossy().replace('\\', "/").as_bytes());
        feed(&std::fs::read(path).unwrap_or_default());
    }
    for watched in [&lock, &manifest] {
        println!("cargo:rerun-if-changed={}", watched.display());
    }
    let tag = format!("goofi_rt_tag_{:016x}{:016x}", h[0].finish(), h[1].finish());
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    // The tag alone, for the build step that writes a node wrapper (`goofi_build`).
    std::fs::write(out.join("tag"), &tag).unwrap();
    std::fs::write(out.join("tag.rs"), format!("/// The symbol a node wrapper names.\n#[export_name = \"{tag}\"]\npub static RT_TAG: u8 = 1;\n")).unwrap();
    match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        // A node calls the C math library and this library does not: it stays one of its own, where
        // the system finds it for the node.
        Ok("linux") => println!("cargo:rustc-link-arg=-Wl,--push-state,--no-as-needed,-lm,--pop-state"),
        // The name a node asks the system for, wherever this library lies.
        Ok("macos") => println!("cargo:rustc-link-arg=-Wl,-install_name,@rpath/libgoofi_rt.dylib"),
        // What the compiler names in a function that a panic unwinds or stops in: one C runtime
        // throws the panic and handles its frames, the one this library holds.
        Ok("windows") => ["__CxxFrameHandler3", "??_7type_info@@6B@,DATA"].iter().for_each(|name| println!("cargo:rustc-link-arg=/EXPORT:{name}")),
        _ => {}
    }
}
