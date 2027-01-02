//! Build the SPA this crate serves, which it embeds, and the Rust nodes of the shipped bundles.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

fn main() {
    // A moment before this run, for what it builds: cargo's reference for a watched path is the
    // run's start, so a product dated later would call this script stale on every build after,
    // and one dated at the start would tie, which is read as newer.
    let started = SystemTime::now() - std::time::Duration::from_secs(2);
    prebuild_nodes(started);
    embed_skills();
    let frontend = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../frontend");
    sync_frontend(&frontend, started);
    embed_spa(&frontend.join("build"));
}

/// Date `path` and everything under it at `at`: what this run built is this run's product.
fn date_tree(path: &Path, at: SystemTime) {
    let mut options = std::fs::File::options();
    options.write(true);
    // A directory opens for writing only with backup semantics on Windows.
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::custom_flags(&mut options, 0x0200_0000);
    let _ = options.open(path).or_else(|_| std::fs::File::open(path)).and_then(|f| f.set_modified(at));
    if path.is_dir() {
        for entry in std::fs::read_dir(path).into_iter().flatten().flatten() {
            date_tree(&entry.path(), at);
        }
    }
}

/// Build the runtime library and every `node-bundles/<bundle>/*.rs` through the one pipeline a
/// scan runs, into the runtime's build dir, where a boot finds them, and hand the program the
/// build tag of that library. A shipped node that does not compile fails THIS build, so goofi
/// never ships a node it cannot load.
fn prebuild_nodes(started: SystemTime) {
    // A frame crosses between the program and the runtime library as it lies in memory (the
    // node boundary of `goofi_sdk`): one compiler lays it out for both.
    let said = |mut rustc: std::process::Command| rustc.arg("-vV").output().ok().filter(|out| out.status.success()).map(|out| String::from_utf8_lossy(&out.stdout).into_owned());
    let program = std::env::var_os("RUSTC").and_then(|rustc| said(std::process::Command::new(rustc)));
    let library = said(goofi_supervisor::layout::command(goofi_supervisor::layout::Tool::Rustc));
    if program.is_none() || program != library {
        let named = |compiler: &Option<String>| compiler.as_deref().and_then(|text| text.lines().next()).unwrap_or("none that answers").to_string();
        panic!(
            "one compiler must build the program and the runtime library of native nodes: cargo builds the program with {}, and PATH's rustc, which builds the library, is {}. Unset RUSTC, or put cargo's rustc first on PATH.",
            named(&program),
            named(&library)
        );
    }
    let runtime = goofi_build::runtime().unwrap_or_else(|why| panic!("the runtime library of native nodes does not build:\n{why}"));
    // The build tag is of these crates, the lock and the workspace manifest, so a change of one
    // runs this again.
    let checkout = goofi_supervisor::layout::checkout();
    for watched in runtime.sources.iter().chain(&[checkout.join("Cargo.lock"), checkout.join("Cargo.toml")]) {
        println!("cargo:rerun-if-changed={}", watched.display());
    }
    // Watched as the nodes are, and dated as this run's product when this run placed it.
    if std::fs::metadata(&runtime.library).and_then(|m| m.modified()).is_ok_and(|placed| placed > started) {
        date_tree(&runtime.library, started);
    }
    println!("cargo:rerun-if-changed={}", runtime.library.display());
    for (_, path) in tree(&goofi_supervisor::layout::bundles()) {
        let Some(sdk) = sdk_of(&path) else { continue };
        let held = goofi_build::built(sdk, &path).is_ok();
        let dir = goofi_build::ensure(sdk, &path)
            .unwrap_or_else(|why| panic!("the shipped node {} does not build:\n{why}", path.display()));
        // Watched, so a library removed or replaced by hand re-run this script; one built here
        // is dated as this run's product, so a build after reads them as current.
        if !held {
            date_tree(&dir, started);
        }
        println!("cargo:rerun-if-changed={}", dir.display());
    }
    println!("cargo:rustc-env=GOOFI_SHIPPED_TAG={}", runtime.tag);
}

/// The SDK a `.rs` node file is built with: the one whose `export!` it spells.
fn sdk_of(path: &Path) -> Option<&'static goofi_build::Sdk> {
    if path.extension().is_none_or(|e| e != "rs") {
        return None;
    }
    goofi_build::sdk_of(&std::fs::read_to_string(path).ok()?)
}

/// Emit `$OUT_DIR/skills.rs`: every file of every `skills/<name>/`, keyed `<name>/<within>`, so a
/// workspace can be seeded with them and an agent spawned into it reads them from its own cwd.
fn embed_skills() {
    let files: String = tree(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../skills")).iter().map(|(key, path)| row(key, path)).collect();
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR")).join("skills.rs");
    std::fs::write(out, format!("pub static SHIPPED_SKILLS: &[(&str, &[u8])] = &[\n{files}];\n"))
        .expect("write skills.rs");
}

/// Every file of every folder directly under `root`, keyed `<folder>/<within>` and watched with
/// its folder. Sorted by `dirs_under`/`files_under`, so a table of them is stable across builds.
fn tree(root: &Path) -> Vec<(String, PathBuf)> {
    println!("cargo:rerun-if-changed={}", root.display());
    let mut files = Vec::new();
    for dir in dirs_under(root) {
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        files.extend(files_under(&dir).into_iter().map(|(within, path)| (format!("{name}/{within}"), path)));
    }
    files
}

/// One `(key, bytes)` row of an embedded table.
fn row(key: &str, path: &Path) -> String {
    format!("    ({key:?}, include_bytes!({:?})),\n", path.display().to_string())
}

/// The directories directly under `dir`, sorted.
fn dirs_under(dir: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> =
        std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    dirs.sort();
    dirs
}

/// Every file under `dir` at any depth, keyed by its slash path within `dir` and sorted by path,
/// skipping what git skips: `__pycache__` and dot-files. Each directory and file is watched: a
/// file APPEARING in a directory changes no file's own mtime.
fn files_under(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut files = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(d) = pending.pop() {
        println!("cargo:rerun-if-changed={}", d.display());
        for entry in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || name == "__pycache__" {
                continue;
            }
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else {
                println!("cargo:rerun-if-changed={}", path.display());
                let within = path.strip_prefix(dir).unwrap().to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/");
                files.push((within, path));
            }
        }
    }
    files.sort_by(|a, b| a.1.cmp(&b.1));
    files
}

/// Frontend inputs that trigger a rebuild — never `build/`, `.svelte-kit/` or `node_modules/`,
/// which self-retrigger or are enormous.
const INPUTS: &[&str] = &[
    "src",
    "static",
    "package.json",
    "package-lock.json",
    "vite.config.ts",
    "tsconfig.json",
];

/// Rebuild the served SPA when its sources are newer than the last build; a build that cannot be
/// made current panics: every goofi holds the app, and `--headless` is a choice of a start.
fn sync_frontend(frontend: &Path, started: SystemTime) {
    assert!(frontend.join("src").is_dir(), "{} is not in this checkout: the app is compiled into every goofi", frontend.join("src").display());

    let mut newest_src: Option<SystemTime> = None;
    for input in INPUTS {
        if let Some(t) = newest_mtime(&frontend.join(input), true) {
            if newest_src.is_none_or(|n| t > n) {
                newest_src = Some(t);
            }
        }
    }

    let built = newest_mtime(&frontend.join("build"), false);

    let stale = match (newest_src, built) {
        (_, None) => true,                 // no build yet
        (Some(src), Some(out)) => src > out, // a source is newer than the build
        (None, Some(_)) => false,          // nothing to build from
    };
    if !stale {
        return;
    }

    // The install is the resolve step: no lockfile ships, and a manifest that changed is a
    // source newer than the build.
    let npm = goofi_supervisor::layout::tool(goofi_supervisor::layout::Tool::Npm).display().to_string();
    let run = |args: &[&str]| goofi_supervisor::layout::command(goofi_supervisor::layout::Tool::Npm).args(args).current_dir(frontend).status();
    match run(&["install", "--no-fund", "--no-audit"]).and_then(|s| if s.success() { run(&["run", "build"]) } else { Ok(s) }) {
        // Built here, so dated as this run's product (see `main`), or every build after would
        // find the app newer than this run and run this script again.
        Ok(s) if s.success() => ["build", "package-lock.json"].iter().for_each(|made| date_tree(&frontend.join(made), started)),
        Ok(s) => panic!("`npm install` or `npm run build` failed in frontend/ ({s})"),
        Err(e) => panic!(
            "could not run `{npm}` ({e}) — it builds the SPA compiled into this binary. Install Node.js"
        ),
    }
}


/// Newest modification time of `path` or anything under it, or `None` if absent. `watch` emits
/// `cargo:rerun-if-changed` per path visited — cargo versions differ on recursing a watched dir.
fn newest_mtime(path: &Path, watch: bool) -> Option<SystemTime> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if watch {
        println!("cargo:rerun-if-changed={}", path.display());
    }
    let mut newest = meta.modified().ok();
    if meta.is_dir() {
        if let Ok(entries) = std::fs::read_dir(path) {
            for entry in entries.flatten() {
                if let Some(t) = newest_mtime(&entry.path(), watch) {
                    if newest.is_none_or(|n| t > n) {
                        newest = Some(t);
                    }
                }
            }
        }
    }
    newest
}

/// Emit `$OUT_DIR/spa.rs`: every file under `build/`, keyed by the URL path it is served at and
/// with its gzip where one is worth it.
///
/// Every embedded file is watched: `include_bytes!` names an absolute path, so a `build/` rewritten
/// behind cargo's back would leave this table naming hashed files that are gone.
fn embed_spa(build: &Path) {
    let files = files_under(build);
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("cargo sets OUT_DIR"));
    let rows: String = files
        .iter()
        .enumerate()
        .map(|(i, (url, path))| {
            let gzip = match gzipped(path) {
                Some(bytes) => {
                    let packed = out.join(format!("spa-{i}.gz"));
                    std::fs::write(&packed, bytes).expect("write a gzipped app file");
                    format!("Some(include_bytes!({:?}))", packed.display().to_string())
                }
                None => "None".to_string(),
            };
            format!("    ({url:?}, include_bytes!({:?}), {gzip}),\n", path.display().to_string())
        })
        .collect();
    std::fs::write(out.join("spa.rs"), format!("pub static SPA: Spa = &[\n{rows}];\n")).expect("write spa.rs");
}

/// The gzip of a file, when it saves a tenth or more: text does, a font or a picture does not.
fn gzipped(path: &Path) -> Option<Vec<u8>> {
    use std::io::Write;
    let body = std::fs::read(path).expect("read a built app file");
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    encoder.write_all(&body).expect("gzip to memory");
    let gzip = encoder.finish().expect("gzip to memory");
    (gzip.len() * 10 <= body.len() * 9).then_some(gzip)
}
