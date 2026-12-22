//! Build the SPA this crate serves and the shipped node folders, and embed both.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

fn main() {
    // A moment before this run, for what it builds: cargo's reference for a watched path is the
    // run's start, so a product dated later would call this script stale on every build after,
    // and one dated at the start would tie, which is read as newer.
    let started = SystemTime::now() - std::time::Duration::from_secs(2);
    prebuild_nodes(started);
    embed_skills();
    // Outside every early return below, or the headless verdict outlives the change that revoked it.
    println!("cargo:rerun-if-env-changed=GOOFI_HEADLESS");
    let frontend = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../frontend");
    if headless() {
        println!("cargo:warning=GOOFI_HEADLESS: built without the frontend — this binary serves the API alone");
        return embed_spa(&frontend.join("build"), true);
    }
    sync_frontend(&frontend, started);
    embed_spa(&frontend.join("build"), false);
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
/// scan runs, into the runtime's build dir, and emit `$OUT_DIR/shipped.rs`: every file of every
/// bundle, the runtime library under its build tag, every node's objects under the cache key a
/// scan will look them up by, and a key over the files themselves. A shipped node that does not
/// compile fails THIS build, so a binary never ships a node it cannot load.
fn prebuild_nodes(started: SystemTime) {
    let bundles = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../node-bundles");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    // The runtime a goofi from this build loads from, so a boot finds what this step built.
    println!("cargo:rerun-if-env-changed={}", goofi_supervisor::layout::RUNTIME_ENV);
    println!("cargo:rerun-if-env-changed={}", goofi_supervisor::layout::HOME_ENV);
    let base = goofi_supervisor::layout::runtime().build();
    let runtime = goofi_build::runtime(&base).unwrap_or_else(|why| panic!("the runtime library of native nodes does not build:\n{why}"));
    // Watched as the objects are, and dated as this run's product when this run placed it.
    if std::fs::metadata(&runtime.library).and_then(|m| m.modified()).is_ok_and(|placed| placed > started) {
        date_tree(&runtime.library, started);
    }
    println!("cargo:rerun-if-changed={}", runtime.library.display());
    let (mut sources, mut objects) = (String::new(), String::new());
    let mut key: Vec<Vec<u8>> = Vec::new();
    for (name, path) in tree(&bundles) {
        sources += &row(&name, &path);
        key.push(name.into_bytes());
        key.push(std::fs::read(&path).expect("a bundle file reads"));
        let Some(sdk) = sdk_of(&path) else { continue };
        let held = goofi_build::built(sdk, &path, &base).is_ok();
        let dir = goofi_build::ensure(sdk, &path, &base)
            .unwrap_or_else(|why| panic!("the shipped node {} does not build:\n{why}", path.display()));
        // Watched, so objects removed or replaced by hand re-run this script; those built here
        // are dated as this run's product, so a build after reads them as current.
        if !held {
            date_tree(&dir, started);
        }
        println!("cargo:rerun-if-changed={}", dir.display());
        let key = dir.parent().unwrap().file_name().unwrap().to_string_lossy().into_owned();
        let stem = dir.file_name().unwrap().to_string_lossy().into_owned();
        for (file, path) in files_under(&dir) {
            objects += &format!("    ({key:?}, {stem:?}, {file:?}, include_bytes!({:?})),\n", path.display().to_string());
        }
    }
    std::fs::write(
        out.join("shipped.rs"),
        format!(
            "pub static SHIPPED_SOURCES: &[(&str, &[u8])] = &[\n{sources}];\n\
             pub static SHIPPED_RUNTIME: (&str, &[u8]) = ({:?}, include_bytes!({:?}));\n\
             pub static SHIPPED_OBJECTS: &[(&str, &str, &str, &[u8])] = &[\n{objects}];\n\
             pub static SHIPPED_KEY: &str = {:?};\n",
            runtime.tag,
            runtime.library.display().to_string(),
            goofi_build::digest(key.iter().map(Vec::as_slice))
        ),
    )
    .expect("write shipped.rs");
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

/// Whether this is a headless build; only a truthy value opts in, so `=0` asks for the app.
fn headless() -> bool {
    matches!(std::env::var("GOOFI_HEADLESS").as_deref(), Ok("1") | Ok("true"))
}

/// Frontend inputs that trigger a rebuild — never `build/`, `.svelte-kit/` or `node_modules/`,
/// which self-retrigger or are enormous.
const INPUTS: &[&str] = &[
    "src",
    "static",
    "package.json",
    "package-lock.json",
    "svelte.config.js",
    "vite.config.ts",
    "tsconfig.json",
];

/// Rebuild the served SPA when its sources are newer than the last build; a build that cannot be
/// made current panics, because by here the caller has asked for an app.
fn sync_frontend(frontend: &Path, started: SystemTime) {
    if !frontend.join("src").is_dir() {
        return;
    }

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

    // Asked before npm runs: without it a fresh clone fails as `svelte-kit: not found`, exit 127.
    assert!(
        frontend.join("node_modules").is_dir(),
        "the frontend's dependencies are not installed — {}",
        goofi_init::RUN_ME
    );

    // The npm goofi-init installed with, as the layout names it.
    let npm = goofi_supervisor::layout::tool(goofi_supervisor::layout::Tool::Npm).display().to_string();
    match goofi_supervisor::layout::command(goofi_supervisor::layout::Tool::Npm).args(["run", "build"]).current_dir(frontend).status() {
        // Built here, so dated as this run's product (see `main`), or every build after would
        // find the app newer than this run and run this script again.
        Ok(s) if s.success() => date_tree(&frontend.join("build"), started),
        Ok(s) => panic!("`npm run build` failed in frontend/ ({s})"),
        Err(e) => panic!(
            "could not run `{npm}` ({e}) — it builds the SPA compiled into this binary. Install \
             Node.js, or set GOOFI_HEADLESS=1 to build the API-only binary, which needs none"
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
/// with its gzip where one is worth it, plus the `HEADLESS_BUILD` stamp that tells an empty table
/// that was asked for from a broken build.
///
/// Every embedded file is watched: `include_bytes!` names an absolute path, so a `build/` rewritten
/// behind cargo's back would leave this table naming hashed files that are gone.
fn embed_spa(build: &Path, headless: bool) {
    let files = if headless { Vec::new() } else { files_under(build) };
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
    std::fs::write(
        out.join("spa.rs"),
        format!(
            "pub static SPA: Spa = &[\n{rows}];\n\
             /// Built with `GOOFI_HEADLESS`: no app is compiled in, BY REQUEST. An empty [`SPA`] \
             without this is a broken build, not a mode.\n\
             pub static HEADLESS_BUILD: bool = {headless};\n"
        ),
    )
    .expect("write spa.rs");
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
