//! The one pipeline from a node file to what goofi runs. An `.rs` file: one `rustc --emit=obj`
//! call against the SDK, which the runtime library holds, makes the node's objects; the loader
//! links them in memory against that library. No linker runs and no library of a node is made.
//! The composition root's build script runs it over the shipped folders, and a scan over a root.
//!
//! The runtime library (`goofi-rt`: std, the SDK and the crates a node may use, as one Rust
//! `dylib`) is built once by cargo from the SDK sources embedded here, into one version's build
//! directory. Its build gives the rlibs a node compiles against and the build tag that a node's
//! wrapper names, so the loader refuses an object of another build by name.

use std::collections::HashMap;
use std::ffi::{c_char, CStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, LazyLock, OnceLock};
use goofi_supervisor::layout::{self, Tool};
use goofi_supervisor::sync::Mutex;

use sha2::{Digest, Sha256};

include!(concat!(env!("OUT_DIR"), "/embedded.rs"));

mod depinfo;
mod objload;
pub use objload::{Caps, Report};

/// The goofi version every build is keyed by.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// One engine as a node file names it: the module of `goofi_sdk` whose `export!` the file
/// spells, and the crates it may name beyond the SDK (each one the runtime library holds).
pub struct Sdk {
    pub engine: &'static str,
    pub allow: &'static [&'static str],
    /// Whether a node built after boot runs in a child, where the engine can call one.
    pub hosted: bool,
}

pub const SIGNAL: Sdk = Sdk { engine: "signal", allow: &["rustfft", "realfft", "libm"], hosted: true };

pub const AUDIO: Sdk = Sdk { engine: "audio", allow: &["libm"], hosted: false };

pub const GRAPHICS: Sdk = Sdk { engine: "graphics", allow: &["libm"], hosted: true };

pub const SDKS: [&Sdk; 3] = [&SIGNAL, &AUDIO, &GRAPHICS];

/// The crates every node compiles against, whatever its engine.
const SDK_CRATES: [&str; 2] = ["goofi_sdk", "goofi_core"];

impl Sdk {
    /// The line of the wrapper that gives the node's image its entries for this engine.
    fn glue(&self) -> String {
        format!("goofi_sdk::{}::entries!(node, {:?});", self.engine, self.engine)
    }
}

/// The SDK an `.rs` node file declares: the one whose `export!` it spells. None for a file that
/// spells none, which is not a node yet.
pub fn sdk_of(source: &str) -> Option<&'static Sdk> {
    SDKS.into_iter().find(|sdk| source.contains(&format!("goofi_sdk::{}::export!", sdk.engine)))
}

/// Why an `.rs` file that names no SDK is not a node.
pub const NO_SDK: &str = "the file exports no node: end it with `goofi_sdk::signal::export!`, `goofi_sdk::audio::export!` or `goofi_sdk::graphics::export!`";

/// How long the build of the runtime library may run: the first one compiles the SDK's
/// dependency tree, which is minutes on a slow machine; a build past this is stuck, not slow.
const RUNTIME_WAIT: std::time::Duration = std::time::Duration::from_secs(1800);

/// How long the compile of one node may run.
const NODE_WAIT: std::time::Duration = std::time::Duration::from_secs(600);

/// The runtime library of this process: its build tag. Set once, by the first of the boot's
/// shipped runtime ([`use_runtime`]) and a build of it ([`runtime`]); every node of the process
/// is built and loaded for this one library.
static TAG: OnceLock<String> = OnceLock::new();

/// The runtime library this process uses: the one whose build tag is `tag`. A later runtime
/// with another tag is refused (see [`runtime`]).
pub fn use_runtime(tag: &str) {
    let _ = TAG.set(tag.to_string());
}

/// What one source builds to, keyed by everything that decides it: the goofi version, the SDK
/// sources, the runtime build the objects are for, the engine, the crates the SDK lets a node
/// name, and the file's own bytes.
fn cache_key(sdk: &Sdk, tag: &str, source: &[u8]) -> String {
    let glue = sdk.glue();
    let allow = sdk.allow.iter().map(|name| name.as_bytes());
    digest([VERSION.as_bytes(), SDK_HASH.as_bytes(), tag.as_bytes(), glue.as_bytes()].into_iter().chain(allow).chain([source]))
}

/// A short content key over `parts`, in order: what a set of files IS, whatever it is called.
pub fn digest<'a>(parts: impl IntoIterator<Item = &'a [u8]>) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part);
    }
    format!("{:x}", hash.finalize())[..16].to_string()
}

/// Why the last `ensure` of a key failed in this process, for `built` to answer. Never on disk:
/// a signal, a full disk or a resolve with no network is retried at the next build, not kept.
static FAILED: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);

fn stem_of(source: &Path) -> &str {
    source.file_stem().and_then(|s| s.to_str()).unwrap_or("node")
}

/// The key of `source` and the directory its objects are placed in: `out/<key>/<stem>`.
fn locate(sdk: &Sdk, tag: &str, source: &Path, base: &Path) -> Result<(String, PathBuf), String> {
    let bytes = std::fs::read(source).map_err(|e| format!("could not read {}: {e}", source.display()))?;
    let key = cache_key(sdk, tag, &bytes);
    let objects = base.join("out").join(&key).join(stem_of(source));
    Ok((key, objects))
}

/// The objects for `source` if they are there, else why the last build of these bytes failed.
/// Never runs a compiler: this is the half a scan may take under the graph lock.
pub fn built(sdk: &Sdk, source: &Path, base: &Path) -> Result<PathBuf, String> {
    let Some(tag) = TAG.get() else {
        return Err("not built yet — refresh the library".into());
    };
    let (key, objects) = locate(sdk, tag, source, base)?;
    if objects.is_dir() {
        return Ok(objects);
    }
    let failed = FAILED.lock();
    Err(failed.get(&key).cloned().unwrap_or_else(|| "not built yet — refresh the library".into()))
}

/// The objects for `source`, built if they are not there — every failure is retried, and what
/// it said is kept for `built`.
pub fn ensure(sdk: &Sdk, source: &Path, base: &Path) -> Result<PathBuf, String> {
    // A runtime that cannot be built is this node's failure too: a machine with no cargo is
    // named as such, under the key of the runtime this process runs.
    let runtime = runtime(base).inspect_err(|why| {
        if let Some((key, _)) = TAG.get().and_then(|tag| locate(sdk, tag, source, base).ok()) {
            FAILED.lock().insert(key, why.clone());
        }
    })?;
    let (key, objects) = locate(sdk, &runtime.tag, source, base)?;
    if objects.is_dir() {
        return Ok(objects);
    }
    let result = compile(sdk, &runtime, source, base, &key, &objects);
    if let Err(why) = &result {
        FAILED.lock().insert(key, why.clone());
    }
    result
}

/// What a build of the runtime library gives a node compile.
#[derive(Clone)]
pub struct Built {
    /// The build tag the library exports and a node's wrapper names.
    pub tag: String,
    /// The library, placed under its tag (`rt/<tag>/`).
    pub library: PathBuf,
    /// Each crate a node may name, with its rlib.
    externs: Vec<(String, PathBuf)>,
    /// The directories of the SDK closure's crates (`-L dependency=`): one `deps` directory in
    /// cargo's older layout, a directory for each crate in its newer one.
    deps: Vec<PathBuf>,
}

/// The runtime library's file name on this system.
pub fn library_file() -> String {
    format!("{}goofi_rt{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX)
}

/// Where the runtime library of build `tag` lies under `base`.
pub fn library_path(base: &Path, tag: &str) -> PathBuf {
    base.join(library_rel(tag))
}

fn library_rel(tag: &str) -> PathBuf {
    Path::new("rt").join(tag).join(library_file())
}

/// The runtime library of build `tag` that a release laid beside the program (`rt/<tag>/`),
/// signed with it. When it is there goofi loads it and writes no copy of its own.
pub fn release_runtime(tag: &str) -> Option<PathBuf> {
    layout::beside_program(&library_rel(tag))
}

/// The runtime library this process opens for build `tag`: the release's, else the one under `base`.
fn runtime_library(base: &Path, tag: &str) -> PathBuf {
    release_runtime(tag).unwrap_or_else(|| library_path(base, tag))
}

/// The runtime library, built by cargo once for each process (cargo answers a fresh build in
/// well under a second), with what a node compile needs from it. A build whose tag is not the
/// one this process runs is refused: the toolchain on PATH is then not the one that built the
/// runtime the process has.
pub fn runtime(base: &Path) -> Result<Built, String> {
    static BUILT: Mutex<Option<Built>> = Mutex::new(None);
    let mut built = BUILT.lock();
    if let Some(known) = &*built {
        return Ok(known.clone());
    }
    let fresh = build_runtime(base)?;
    let have = TAG.get_or_init(|| fresh.tag.clone());
    if *have != fresh.tag {
        return Err(format!(
            "the Rust toolchain on PATH builds the runtime library `{}`, and this goofi runs `{have}`: build goofi again with this toolchain, or use the toolchain that built it",
            fresh.tag
        ));
    }
    *built = Some(fresh.clone());
    Ok(fresh)
}

/// The compiler cargo and every node compile use: the one `rustc` on PATH names as its own,
/// so a toolchain manager's shim resolves once and both use the same program.
fn rustc() -> Option<PathBuf> {
    let out = layout::command(Tool::Rustc).args(["--print", "sysroot"]).output().ok().filter(|o| o.status.success())?;
    let sysroot = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    let rustc = sysroot.join("bin").join(format!("rustc{}", std::env::consts::EXE_SUFFIX));
    rustc.is_file().then_some(rustc)
}

/// PATH's cargo, when it answers.
fn cargo() -> Option<Command> {
    let answers = layout::command(Tool::Cargo).arg("--version").output().ok().filter(|o| o.status.success());
    answers.map(|_| layout::command(Tool::Cargo))
}

/// The code generation flags of the runtime library and of every node, for this system: the
/// static C runtime on Windows (the runtime library is one DLL with no C runtime DLL beside it),
/// and on macOS a frame entry for every function, which the loader registers (compact unwind
/// alone cannot be).
fn system_flags() -> &'static [&'static str] {
    if cfg!(all(windows, target_env = "msvc")) {
        &["-C", "target-feature=+crt-static"]
    } else if cfg!(target_os = "macos") {
        &["-C", "llvm-args=--emit-dwarf-unwind=always"]
    } else {
        &[]
    }
}

/// A child's environment without the knobs of an outer build: a cargo or rustc inside a build
/// script must not inherit `OUT_DIR`, encoded rustflags or a target triple, only the jobserver,
/// the home, and the machine's own fetch settings.
fn clean(cmd: &mut Command) {
    for (k, _) in std::env::vars_os() {
        let k = k.to_string_lossy();
        let machine = matches!(&*k, "CARGO_HOME" | "CARGO_MAKEFLAGS")
            || k.starts_with("CARGO_NET_")
            || k.starts_with("CARGO_HTTP_")
            || k.starts_with("CARGO_REGISTRIES_");
        let outer = k.starts_with("CARGO_") && !machine;
        if outer || matches!(&*k, "OUT_DIR" | "TARGET" | "HOST" | "PROFILE" | "OPT_LEVEL" | "DEBUG" | "NUM_JOBS" | "RUSTC" | "RUSTDOC" | "RUSTC_LINKER" | "RUSTC_WORKSPACE_WRAPPER" | "RUSTFLAGS" | "RUSTC_BOOTSTRAP") {
            cmd.env_remove(&*k);
        }
    }
}

fn build_runtime(base: &Path) -> Result<Built, String> {
    let Some(mut cmd) = cargo() else {
        return Err("needs `cargo` to build — install a Rust toolchain, or use a shipped node".into());
    };
    let rustc = rustc().ok_or("needs `rustc` to build — install a Rust toolchain, or use a shipped node")?;
    let root = sdk_root(base);
    goofi_supervisor::progress::report("Building goofi's runtime library for native nodes");
    cmd.args(["build", "--release", "-p", "goofi-rt", "--message-format", "json-render-diagnostics", "--color", "never"]).current_dir(&root);
    clean(&mut cmd);
    cmd.env("CARGO_TARGET_DIR", base.join("target")).env("RUSTC", &rustc).env("RUSTFLAGS", system_flags().join(" "));
    let output = goofi_supervisor::child::output("cargo build goofi-rt", &mut cmd, RUNTIME_WAIT).map_err(|e| format!("could not run cargo: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    let (mut tag, mut library, mut externs, mut deps) = (None, None, Vec::new(), Vec::new());
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let Ok(message) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let target = message["target"]["name"].as_str().unwrap_or_default().replace('-', "_");
        let files: Vec<PathBuf> = message["filenames"].as_array().into_iter().flatten().filter_map(|f| f.as_str()).map(PathBuf::from).collect();
        if message["reason"] == "compiler-artifact" {
            for dir in files.iter().filter_map(|f| f.parent()) {
                if !deps.iter().any(|d: &PathBuf| d == dir) {
                    deps.push(dir.to_path_buf());
                }
            }
        }
        match message["reason"].as_str() {
            Some("build-script-executed") if message["package_id"].as_str().is_some_and(|id| id.contains("goofi-rt")) => {
                let out = PathBuf::from(message["out_dir"].as_str().unwrap_or_default());
                tag = std::fs::read_to_string(out.join("tag")).ok();
            }
            Some("compiler-artifact") if target == "goofi_rt" => {
                library = files.into_iter().find(|f| f.extension() == Path::new(&library_file()).extension());
            }
            Some("compiler-artifact") if SDK_CRATES.contains(&&*target) || SDKS.iter().any(|sdk| sdk.allow.contains(&&*target)) => {
                if let Some(rlib) = files.into_iter().find(|f| f.extension().is_some_and(|x| x == "rlib")) {
                    externs.push((target, rlib));
                }
            }
            _ => {}
        }
    }
    let tag = tag.ok_or("the runtime library's build gave no build tag")?;
    let built = library.ok_or("the runtime library's build named no library")?;
    if let Some(library) = release_runtime(&tag) {
        return Ok(Built { tag, library, externs, deps });
    }
    let library = library_path(base, &tag);
    std::fs::read(&built)
        .and_then(|bytes| place(&library, &bytes))
        .map_err(|e| format!("built the runtime library, but could not place {}: {e}", library.display()))?;
    Ok(Built { tag, library, externs, deps })
}

/// The wrapper goofi writes around a node file: the node as a module that may not use `unsafe`,
/// the entries of its engine, and the runtime build the objects are for, named so the loader
/// refuses them against another build.
fn wrapper(sdk: &Sdk, source: &Path, tag: &str) -> Result<String, String> {
    let slash = |p: &Path| p.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/");
    Ok(format!(
        "//! Generated by goofi-build around {}.\n\
         #[forbid(unsafe_code)]\n#[path = {:?}]\nmod node;\n{}\n\
         extern \"C\" {{\n    #[link_name = {tag:?}]\n    static RT_TAG: u8;\n}}\n\
         #[used]\nstatic RT_TAG_REF: &u8 = unsafe {{ &RT_TAG }};\n",
        source.display(),
        slash(&std::path::absolute(source).map_err(|e| e.to_string())?),
        sdk.glue(),
    ))
}

/// One node compile: ONE rustc call that writes the objects (one for each codegen unit) and the
/// dep-info, the check of what the compile read, and the objects placed whole under `objects`.
/// The profile is today's node profile: opt-level 3, 16 codegen units, unwinding panics, and an
/// incremental directory (rustc partitions code differently without one, and slower).
fn compile(sdk: &Sdk, runtime: &Built, source: &Path, base: &Path, key: &str, objects: &Path) -> Result<PathBuf, String> {
    let rustc = rustc().ok_or("needs `rustc` to build — install a Rust toolchain, or use a shipped node")?;
    static BUILDING: Mutex<()> = Mutex::new(());
    let _one_at_a_time = BUILDING.lock();
    if objects.is_dir() {
        return Ok(objects.to_path_buf());
    }
    goofi_supervisor::progress::report(format!("Building native node {}", source.file_name().unwrap_or_default().to_string_lossy()));
    let crate_name = format!("goofi_node_{}_{}", stem_of(source).to_lowercase(), &key[..12]);
    let work = base.join("crates").join(key);
    let wrap = work.join("lib.rs");
    write_if_changed(&wrap, wrapper(sdk, source, &runtime.tag)?.as_bytes());
    let part = objects.with_file_name(format!(".{}.{}", stem_of(source), goofi_supervisor::session::tag()));
    let _ = std::fs::remove_dir_all(&part);
    std::fs::create_dir_all(&part).map_err(|e| format!("{}: {e}", part.display()))?;
    let mut args: Vec<OsString> = ["--edition", "2021", "--crate-name", &crate_name, "--crate-type", "cdylib", "--emit=obj,dep-info"].map(OsString::from).to_vec();
    args.extend(["-C", "opt-level=3", "-C", "codegen-units=16", "-C", "panic=unwind", "-C", "debuginfo=0"].map(OsString::from));
    args.extend(system_flags().iter().map(OsString::from));
    args.push("-C".into());
    args.push(format!("incremental={}", base.join("incremental").join(&crate_name).display()).into());
    for (name, rlib) in runtime.externs.iter().filter(|(name, _)| SDK_CRATES.contains(&&**name) || sdk.allow.contains(&&**name)) {
        args.push("--extern".into());
        args.push(format!("{name}={}", rlib.display()).into());
    }
    for dir in &runtime.deps {
        args.push("-L".into());
        args.push(format!("dependency={}", dir.display()).into());
    }
    args.push("--out-dir".into());
    args.push(part.clone().into());
    args.push(wrap.clone().into());
    let mut cmd = Command::new(&rustc);
    cmd.args(&args);
    clean(&mut cmd);
    let output = goofi_supervisor::child::output(format!("rustc {crate_name}"), &mut cmd, NODE_WAIT).map_err(|e| format!("could not run rustc: {e}"))?;
    let made = || -> Result<(), String> {
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
        }
        let mut files: Vec<PathBuf> = std::fs::read_dir(&part).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).collect();
        files.sort();
        let depinfo = files.iter().find(|f| f.extension().is_some_and(|x| x == "d")).ok_or("rustc wrote no dep-info file")?;
        let reads = depinfo::parse(&std::fs::read_to_string(depinfo).map_err(|e| e.to_string())?);
        let node_dir = source.parent().unwrap_or(Path::new("."));
        depinfo::check(&reads, &[node_dir, &wrap, &sdk_root(base)])?;
        std::fs::remove_file(depinfo).map_err(|e| e.to_string())?;
        if !files.iter().any(|f| f.extension().is_some_and(|x| x == "o")) {
            return Err("rustc wrote no object file".into());
        }
        std::fs::write(part.join("tag"), &runtime.tag).map_err(|e| e.to_string())?;
        Ok(())
    };
    if let Err(why) = made() {
        let _ = std::fs::remove_dir_all(&part);
        return Err(why);
    }
    // A lost race is not a failure: another builder placed the same objects.
    if let Err(e) = std::fs::rename(&part, objects) {
        let _ = std::fs::remove_dir_all(&part);
        if !objects.is_dir() {
            return Err(format!("built, but could not place {}: {e}", objects.display()));
        }
    }
    Ok(objects.to_path_buf())
}

/// The embedded SDK, written out under `base` — each file only when its bytes differ, so an
/// unchanged tree never re-dirties cargo's view of it. The base is one version's already.
pub fn sdk_root(base: &Path) -> PathBuf {
    let root = base.join("sdk");
    for (rel, bytes) in SOURCES {
        write_if_changed(&root.join(rel), bytes);
    }
    write_if_changed(&root.join("Cargo.toml"), workspace_manifest().as_bytes());
    // The repo's own lock seeds the resolution, so the runtime builds against the versions goofi did.
    if !root.join("Cargo.lock").exists() {
        write_if_changed(&root.join("Cargo.lock"), LOCK);
    }
    root
}

/// The SDK workspace's manifest: the repo's own `[workspace.package]` table, so the version and
/// edition have one owner, over the embedded members, and the profile of the runtime library:
/// the code generation of today's node profile.
fn workspace_manifest() -> String {
    let package: String = WORKSPACE_MANIFEST
        .split("[workspace.package]")
        .nth(1)
        .unwrap_or("")
        .lines()
        .take_while(|l| !l.starts_with('['))
        .filter(|l| !l.trim_start().starts_with('#') && l.contains('='))
        .map(|l| format!("{l}\n"))
        .collect();
    let members: Vec<String> = SOURCES
        .iter()
        .filter_map(|(rel, _)| rel.strip_suffix("/Cargo.toml"))
        .map(|dir| format!("{dir:?}"))
        .collect();
    format!(
        "[workspace]\nresolver = \"2\"\nmembers = [{}]\n\n[workspace.package]\n{package}\n\
         [profile.release]\nopt-level = 3\ndebug = false\ncodegen-units = 16\npanic = \"unwind\"\n",
        members.join(", ")
    )
}

/// Write `bytes` at `path` unless they are already there, so an unchanged file keeps its mtime.
pub fn write_if_changed(path: &Path, bytes: &[u8]) {
    if std::fs::read(path).is_ok_and(|have| have == bytes) {
        return;
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, bytes);
}

/// Put `bytes` at `path` unless something is already there. A file under its key is whole or
/// absent and never rewritten: a process may have the one that is there mapped.
pub fn place(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if path.exists() {
        return Ok(());
    }
    let dir = path.parent().expect("a placed file has a directory");
    std::fs::create_dir_all(dir)?;
    // Named by the session, so the boot pass can sweep what a crash left here.
    let part = dir.join(format!(".{}.{}", path.file_name().unwrap().to_string_lossy(), goofi_supervisor::session::tag()));
    std::fs::write(&part, bytes)?;
    // A lost race is not a failure: another builder put the file there. Windows refuses to
    // rename onto a mapped DLL, which is that same case seen from the loser's side.
    std::fs::rename(&part, path).or_else(|e| {
        let _ = std::fs::remove_file(&part);
        path.exists().then_some(()).ok_or(e)
    })
}

/// Put a directory of `files` (names and bytes) at `dir` unless it is there, whole or not at
/// all: the files are written beside it and the directory is renamed in.
pub fn place_dir(dir: &Path, files: &[(&str, &[u8])]) -> std::io::Result<()> {
    if dir.exists() {
        return Ok(());
    }
    let parent = dir.parent().expect("a placed directory has a parent");
    let part = parent.join(format!(".{}.{}", dir.file_name().unwrap().to_string_lossy(), goofi_supervisor::session::tag()));
    let _ = std::fs::remove_dir_all(&part);
    std::fs::create_dir_all(&part)?;
    for (name, bytes) in files {
        std::fs::write(part.join(name), bytes)?;
    }
    std::fs::rename(&part, dir).or_else(|e| {
        let _ = std::fs::remove_dir_all(&part);
        dir.exists().then_some(()).ok_or(e)
    })
}

/// A node's image, linked in memory, and what it says it is. One image for each build in the
/// process, shared by every instance of the node.
pub struct Opened {
    image: objload::Image,
    pub describe: String,
    /// What the node's objects ask of the system, by capability class.
    pub report: Report,
}

impl Opened {
    /// The table a `fn() -> *const T` entry of the image hands out; null is a refusal.
    /// # Safety
    /// The entry `name` returns a `T` laid out as this process expects.
    pub unsafe fn vtable<T>(&self, name: &str) -> Result<&'static T, String> {
        let entry: unsafe extern "C" fn() -> *const T = self.entry(name)?;
        let table = entry();
        if table.is_null() {
            return Err(format!("`{name}` answered null"));
        }
        // The image is never unmapped while the process holds it (see [`load`]).
        Ok(&*table)
    }

    /// # Safety
    /// `F` is the entry's real signature and calling convention.
    unsafe fn entry<F: Copy>(&self, name: &str) -> Result<F, String> {
        let address = self.image.symbol(name).ok_or_else(|| format!("the node's objects define no `{name}`"))?;
        Ok(std::mem::transmute_copy::<*const u8, F>(&address))
    }

    /// Make the node's own thread-locals ready on the calling thread, before node code runs on
    /// it: one comparison on a thread that is ready, and on every thread of a node with none.
    pub fn enter(&self) {
        self.image.enter();
    }

    /// The bytes of the thread-local arena the image takes in each thread.
    pub fn tls(&self) -> usize {
        self.image.stats().tls
    }
}

/// The runtime library of this process, opened once from the build directory of `base`, under
/// the tag that the first node loaded names.
fn opened_runtime(base: &Path, tag: &str) -> Result<&'static objload::Runtime, String> {
    static RUNTIME: OnceLock<objload::Runtime> = OnceLock::new();
    if let Some(rt) = RUNTIME.get() {
        return Ok(rt);
    }
    static OPENING: Mutex<()> = Mutex::new(());
    let _one = OPENING.lock();
    if let Some(rt) = RUNTIME.get() {
        return Ok(rt);
    }
    let rt = objload::Runtime::open(&[runtime_library(base, tag)]).map_err(|e| format!("the runtime library: {e}"))?;
    Ok(RUNTIME.get_or_init(|| rt))
}

/// The grant every node gets: each class a grant may hold but `system`, which comes only with
/// a list of system libraries. A node file names the SDK and its allowed crates alone, so this is
/// what it could do before objects: never a process-wide hook, a change of the environment or the
/// directory, or an exit of the process.
fn grant() -> Caps {
    Caps::grantable()
}

/// The node's image for the objects at `objects`: linked once in the process and kept for its
/// life, as a library goofi opened was before. A refusal names why.
pub fn load(objects: &Path) -> Result<Arc<Opened>, String> {
    let name = objects.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if let Some(known) = LOADED.lock().get(objects) {
        return Ok(known.clone());
    }
    let tag = std::fs::read_to_string(objects.join("tag")).map_err(|e| format!("{name}: no build tag beside the objects: {e}"))?;
    let base = objects.ancestors().nth(3).ok_or_else(|| format!("{name}: objects outside a build directory"))?;
    let rt = opened_runtime(base, &tag)?;
    let mut files: Vec<PathBuf> = std::fs::read_dir(objects).map_err(|e| format!("{name}: {e}"))?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "o")).collect();
    files.sort();
    let bytes = files.iter().map(|f| std::fs::read(f).map_err(|e| format!("{}: {e}", f.display()))).collect::<Result<Vec<_>, _>>()?;
    let slices: Vec<&[u8]> = bytes.iter().map(|b| &**b).collect();
    let (image, report) = objload::load(&slices, rt, grant()).map_err(|e| format!("{name}: could not load: {e}"))?;
    let mut opened = Opened { image, describe: String::new(), report };
    // SAFETY: `goofi_describe` is the entry the SDK's `entries!` gives, with this signature.
    let describe = unsafe { opened.entry::<unsafe extern "C" fn() -> *const c_char>("goofi_describe") }?;
    let text = unsafe { describe() };
    if text.is_null() {
        return Err(format!("{name}: `goofi_describe` answered null"));
    }
    opened.describe = unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned();
    let opened = Arc::new(opened);
    Ok(LOADED.lock().entry(objects.to_path_buf()).or_insert(opened).clone())
}

/// Whether [`load`] has linked `objects` in this process — an image that is, is current for its
/// bytes, since the objects' path is a key over them.
pub fn is_loaded(objects: &Path) -> bool {
    LOADED.lock().contains_key(objects)
}

/// Every image [`load`] linked, by the path of its objects: kept for the life of the process.
static LOADED: LazyLock<Mutex<HashMap<PathBuf, Arc<Opened>>>> = LazyLock::new(Default::default);

/// The library at `path`, opened once per process and never unloaded: its symbols resolved NOW,
/// kept private, and its own folder searched first. A plug-in of another vendor (VST3) loads
/// through here; a node never does.
pub fn library(path: &Path) -> Result<&'static libloading::Library, String> {
    let mut opened = opened();
    if let Some(entry) = opened.get(path) {
        return Ok(entry.0);
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (library, handle) = open_library(path).map_err(|e| format!("{name}: could not load: {e}"))?;
    let library: &'static libloading::Library = Box::leak(Box::new(library));
    opened.insert(path.to_path_buf(), (library, handle));
    Ok(library)
}

/// The OS handle of a library [`library`] opened — what a module's own entry hook is handed.
#[cfg(unix)]
pub fn handle(path: &Path) -> Option<*mut std::ffi::c_void> {
    opened().get(path).map(|(_, handle)| *handle as *mut std::ffi::c_void)
}

/// Sendable across the map: a handle is an address the loader owns for the life of the process.
type Handle = usize;

/// Each opened library and its handle.
type Entry = (&'static libloading::Library, Handle);

fn opened() -> std::sync::MutexGuard<'static, HashMap<PathBuf, Entry>> {
    static OPENED: OnceLock<Mutex<HashMap<PathBuf, Entry>>> = OnceLock::new();
    OPENED.get_or_init(Default::default).lock()
}

/// A symbol of `library` as the function type `F`.
/// # Safety
/// `F` is the symbol's real signature and calling convention.
pub unsafe fn symbol<F: Copy>(library: &'static libloading::Library, name: &CStr) -> Result<F, String> {
    let symbol: libloading::Symbol<F> =
        library.get(name.to_bytes_with_nul()).map_err(|e| format!("no `{}` symbol: {e}", name.to_string_lossy()))?;
    Ok(*symbol)
}

#[cfg(unix)]
fn open_library(path: &Path) -> Result<(libloading::Library, Handle), libloading::Error> {
    use libloading::os::unix::{Library, RTLD_LOCAL, RTLD_NOW};
    // NOW, not the default LAZY: the first call into a fresh library must not run the resolver.
    let handle = unsafe { Library::open(Some(path), RTLD_NOW | RTLD_LOCAL) }?.into_raw();
    // SAFETY: the handle `into_raw` just released, taken back by the same type.
    Ok((unsafe { Library::from_raw(handle) }.into(), handle as Handle))
}

/// The binary's OWN folder first: a plug-in ships its dependencies beside it, and the default
/// order looks in goofi's folder instead. The flag wants an absolute path, so one is made.
#[cfg(windows)]
fn open_library(path: &Path) -> Result<(libloading::Library, Handle), libloading::Error> {
    use libloading::os::windows::{Library, LOAD_WITH_ALTERED_SEARCH_PATH};
    // `absolute` fails only on an empty path, which no loader could open either.
    let path = std::path::absolute(path).map_err(|_| libloading::Error::LoadLibraryExWUnknown)?;
    unsafe { Library::load_with_flags(&path, LOAD_WITH_ALTERED_SEARCH_PATH) }.map(|l| (l.into(), 0))
}
