//! The one pipeline from a node file to what goofi loads. An `.rs` file: generate a crate
//! against the embedded SDK, build it with cargo, cache the artifact by content, load it behind a
//! version symbol. The composition root's build script runs it over the shipped folders, and a scan over a root.

use std::collections::HashMap;
use std::ffi::{c_char, CStr};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{LazyLock, OnceLock};
use goofi_supervisor::layout::{self, Tool};
use goofi_supervisor::sync::Mutex;

use sha2::{Digest, Sha256};



include!(concat!(env!("OUT_DIR"), "/embedded.rs"));

/// The goofi version every artifact is stamped with and checked against.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// One engine as a node file names it: the module of `goofi_sdk` whose `export!` the file
/// spells, and the crates it may reach beyond the SDK.
pub struct Sdk {
    pub engine: &'static str,
    pub allow: &'static [(&'static str, &'static str)],
    /// Whether a library built after boot runs in a child, where the engine can call one.
    pub hosted: bool,
}

pub const SIGNAL: Sdk = Sdk {
    engine: "signal",
    allow: &[("rustfft", "6.4.1"), ("realfft", "3"), ("libm", "0.2")],
    hosted: true,
};

pub const AUDIO: Sdk = Sdk { engine: "audio", allow: &[("libm", "0.2")], hosted: false };

pub const GRAPHICS: Sdk = Sdk { engine: "graphics", allow: &[("libm", "0.2")], hosted: true };

pub const SDKS: [&Sdk; 3] = [&SIGNAL, &AUDIO, &GRAPHICS];

impl Sdk {
    /// The line that makes the generated crate a cdylib of this engine.
    fn glue(&self) -> String {
        format!("goofi_sdk::{}::cdylib!(node, {:?}, {SDK_HASH:?});", self.engine, self.engine)
    }
}

/// The SDK an `.rs` node file declares: the one whose `export!` it spells. None for a file that
/// spells none, which is not a node yet.
pub fn sdk_of(source: &str) -> Option<&'static Sdk> {
    SDKS.into_iter().find(|sdk| source.contains(&format!("goofi_sdk::{}::export!", sdk.engine)))
}

/// Why an `.rs` file that names no SDK is not a node.
pub const NO_SDK: &str = "the file exports no node: end it with `goofi_sdk::signal::export!`, `goofi_sdk::audio::export!` or `goofi_sdk::graphics::export!`";

/// How long one node build may run. A first build compiles the SDK's dependency tree, which is
/// minutes on a slow machine; a build past this is stuck, not slow.
const BUILD_WAIT: std::time::Duration = std::time::Duration::from_secs(1800);

/// What one source builds to, keyed by everything that decides it: the goofi version, the SDK
/// sources and the engine (both in the glue), the crates the SDK lets a node reach, the
/// file's own bytes, and the shared files of its folder.
fn cache_key(sdk: &Sdk, source: &[u8], shared: &[(String, Vec<u8>)]) -> String {
    let glue = sdk.glue();
    let allow = sdk.allow.iter().flat_map(|(name, version)| [name.as_bytes(), version.as_bytes()]);
    let shared = shared.iter().flat_map(|(name, bytes)| [name.as_bytes(), bytes.as_slice()]);
    digest([VERSION.as_bytes(), glue.as_bytes()].into_iter().chain(allow).chain([source]).chain(shared))
}

/// The files a node of `dir` can take as a module (`#[path = "_name.rs"] mod name;`): each `.rs`
/// file with a `_` prefix, which a scan does not read as a node. Sorted by name.
fn shared(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let names = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.file_name().to_string_lossy().into_owned());
    let mut files: Vec<(String, Vec<u8>)> = names
        .filter(|name| name.starts_with('_') && name.ends_with(".rs"))
        .filter_map(|name| std::fs::read(dir.join(&name)).ok().map(|bytes| (name, bytes)))
        .collect();
    files.sort();
    files
}

/// A short content key over `parts`, in order: what a set of files IS, whatever it is called.
pub fn digest<'a>(parts: impl IntoIterator<Item = &'a [u8]>) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part);
    }
    format!("{:x}", hash.finalize())[..16].to_string()
}

fn artifact_path(base: &Path, key: &str, stem: &str) -> PathBuf {
    base.join("out").join(key).join(format!("{stem}.{}", std::env::consts::DLL_EXTENSION))
}

/// Why the last `ensure` of a key failed in this process, for `built` to answer. Never on disk:
/// a signal, a full disk or a resolve with no network is retried at the next build, not kept.
static FAILED: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);

fn stem_of(source: &Path) -> &str {
    source.file_stem().and_then(|s| s.to_str()).unwrap_or("node")
}

fn locate(sdk: &Sdk, source: &Path, base: &Path) -> Result<(String, PathBuf), String> {
    let bytes = std::fs::read(source).map_err(|e| format!("could not read {}: {e}", source.display()))?;
    // A bare file name has an empty parent, which is the current directory.
    let dir = source.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let key = cache_key(sdk, &bytes, &shared(dir));
    let artifact = artifact_path(base, &key, stem_of(source));
    Ok((key, artifact))
}

/// The artifact for `source` if it is there, else why the last build of these bytes failed.
/// Never runs cargo: this is the half a scan may take under the graph lock.
pub fn built(sdk: &Sdk, source: &Path, base: &Path) -> Result<PathBuf, String> {
    let (key, artifact) = locate(sdk, source, base)?;
    if artifact.is_file() {
        return Ok(artifact);
    }
    let failed = FAILED.lock();
    Err(failed.get(&key).cloned().unwrap_or_else(|| "not built yet — refresh the library".into()))
}

/// The artifact for `source`, built if it is not there — every failure is retried, and what it
/// said is kept for `built`.
pub fn ensure(sdk: &Sdk, source: &Path, base: &Path) -> Result<PathBuf, String> {
    let (key, artifact) = locate(sdk, source, base)?;
    if artifact.is_file() {
        return Ok(artifact);
    }
    let result = build(sdk, source, base, &key, &artifact);
    if let Err(why) = &result {
        FAILED.lock().insert(key, why.clone());
    }
    result
}

fn build(sdk: &Sdk, source: &Path, base: &Path, key: &str, artifact: &Path) -> Result<PathBuf, String> {
    let Some(mut cmd) = cargo() else {
        return Err("needs `cargo` to build — install a Rust toolchain, or use a shipped node".into());
    };
    static BUILDING: Mutex<()> = Mutex::new(());
    let _one_at_a_time = BUILDING.lock();
    if artifact.is_file() {
        return Ok(artifact.to_path_buf());
    }
    goofi_supervisor::progress::report(format!("Building native node {}", source.file_name().unwrap_or_default().to_string_lossy()));
    let crate_dir = base.join("crates").join(key);
    // The key in the crate name keeps one source's uplift apart from another's in the shared
    // target, so a build never reads back what a concurrent process placed there.
    let crate_name = format!("goofi_node_{}_{}", stem_of(source).to_lowercase(), &key[..12]);
    generate(sdk, source, &sdk_root(base), &crate_dir, &crate_name)?;
    cmd.args(["build", "--release", "--message-format", "short", "--color", "never"]).current_dir(&crate_dir);
    // A nested cargo must not inherit the outer build's own knobs — `OUT_DIR`, encoded rustflags,
    // a target triple — only the jobserver, the home, and the machine's own fetch settings.
    for (k, _) in std::env::vars_os() {
        let k = k.to_string_lossy();
        let machine = matches!(&*k, "CARGO_HOME" | "CARGO_MAKEFLAGS")
            || k.starts_with("CARGO_NET_")
            || k.starts_with("CARGO_HTTP_")
            || k.starts_with("CARGO_REGISTRIES_");
        let outer = k.starts_with("CARGO_") && !machine;
        if outer || matches!(&*k, "OUT_DIR" | "TARGET" | "HOST" | "PROFILE" | "OPT_LEVEL" | "DEBUG" | "NUM_JOBS" | "RUSTC" | "RUSTDOC" | "RUSTC_LINKER" | "RUSTC_WORKSPACE_WRAPPER") {
            cmd.env_remove(&*k);
        }
    }
    cmd.env("CARGO_TARGET_DIR", base.join("target"));
    let output = goofi_supervisor::child::output(format!("cargo build {crate_name}"), &mut cmd, BUILD_WAIT)
        .map_err(|e| format!("could not run cargo: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    let built = base.join("target").join("release").join(format!(
        "{}{crate_name}.{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_EXTENSION
    ));
    std::fs::read(&built)
        .and_then(|bytes| place(artifact, &bytes))
        .map_err(|e| format!("built, but could not place {}: {e}", artifact.display()))?;
    Ok(artifact.to_path_buf())
}

/// PATH's cargo, when it answers.
fn cargo() -> Option<Command> {
    let answers = layout::command(Tool::Cargo).arg("--version").output().ok().filter(|o| o.status.success());
    answers.map(|_| layout::command(Tool::Cargo))
}

/// The embedded SDK, written out under `base` — each file only when its bytes differ, so an
/// unchanged tree never re-dirties cargo's view of it. The base is one version's already.
pub fn sdk_root(base: &Path) -> PathBuf {
    let root = base.join("sdk");
    for (rel, bytes) in SOURCES {
        write_if_changed(&root.join(rel), bytes);
    }
    write_if_changed(&root.join("Cargo.toml"), workspace_manifest().as_bytes());
    root
}

/// The SDK workspace's manifest: the repo's own `[workspace.package]` table, so the version and
/// edition have one owner, over the embedded members.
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
        "[workspace]\nresolver = \"2\"\nmembers = [{}]\n\n[workspace.package]\n{package}",
        members.join(", ")
    )
}

fn generate(sdk: &Sdk, source: &Path, sdk_root: &Path, crate_dir: &Path, crate_name: &str) -> Result<(), String> {
    let slash = |p: &Path| p.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/");
    let deps: String = sdk
        .allow
        .iter()
        .map(|(name, version)| format!("{name} = {version:?}\n"))
        .collect();
    let manifest = format!(
        "[package]\nname = {crate_name:?}\nversion = \"0.0.0\"\nedition = \"2021\"\npublish = false\n\n\
         [lib]\ncrate-type = [\"cdylib\"]\n\n\
         [dependencies]\ngoofi-sdk = {{ path = {:?} }}\ngoofi-core = {{ path = {:?} }}\n{deps}\n\
         [profile.release]\nopt-level = 3\ndebug = false\nincremental = true\ncodegen-units = 16\npanic = \"unwind\"\n\n\
         [workspace]\n",
        slash(&sdk_root.join("backend/goofi-sdk")),
        slash(&sdk_root.join("backend/goofi-core")),
    );
    let lib = format!(
        "//! Generated by goofi-build around {}.\n\
         #[forbid(unsafe_code)]\n#[path = {:?}]\nmod node;\n{}\n",
        source.display(),
        slash(&std::path::absolute(source).map_err(|e| e.to_string())?),
        sdk.glue(),
    );
    std::fs::create_dir_all(crate_dir.join("src")).map_err(|e| e.to_string())?;
    write_if_changed(&crate_dir.join("Cargo.toml"), manifest.as_bytes());
    write_if_changed(&crate_dir.join("src/lib.rs"), lib.as_bytes());
    // The repo's own lock seeds the resolution, so a node builds against the versions goofi did.
    if !crate_dir.join("Cargo.lock").exists() {
        std::fs::write(crate_dir.join("Cargo.lock"), LOCK).map_err(|e| e.to_string())?;
    }
    Ok(())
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

/// Put `bytes` at `path` unless something is already there. An artifact under its key is whole or
/// absent and never rewritten: a process may have the one that is there mapped.
pub fn place(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if path.exists() {
        return Ok(());
    }
    let dir = path.parent().expect("an artifact has a directory");
    std::fs::create_dir_all(dir)?;
    // Named by the session, so the boot pass can sweep what a crash left here.
    let part = dir.join(format!(".{}.{}", path.file_name().unwrap().to_string_lossy(), goofi_supervisor::session::tag()));
    std::fs::write(&part, bytes)?;
    // A lost race is not a failure: another builder put the artifact there. Windows refuses to
    // rename onto a mapped DLL, which is that same case seen from the loser's side.
    std::fs::rename(&part, path).or_else(|e| {
        let _ = std::fs::remove_file(&part);
        path.exists().then_some(()).ok_or(e)
    })
}

/// A loaded artifact: the library, kept for the process lifetime, and what it says it is.
pub struct Opened {
    pub library: &'static libloading::Library,
    pub describe: String,
}

/// Load an artifact: `goofi_version` first — a mismatch of the version or the SDK hash is a
/// refusal naming both, never a call into a stale ABI — then `goofi_describe`.
pub fn open(path: &Path) -> Result<Opened, String> {
    let library = library(path)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // SAFETY: the two symbols are the ones `cdylib!` emits, with these signatures, at every version.
    let version = unsafe { c_string(library, c"goofi_version") }?;
    let expected = format!("{VERSION}+{SDK_HASH}");
    if version != expected {
        return Err(format!("{name}: built for goofi {version}, and this is {expected}"));
    }
    let describe = unsafe { c_string(library, c"goofi_describe") }?;
    Ok(Opened { library, describe })
}

/// The library at `path`, opened once per process and never unloaded: its symbols resolved NOW,
/// kept private, and its own folder searched first. Every dynamic seam loads through here.
pub fn library(path: &Path) -> Result<&'static libloading::Library, String> {
    let mut opened = opened();
    if let Some(entry) = opened.get(path) {
        return Ok(entry.0);
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (library, handle) = load(path).map_err(|e| format!("{name}: could not load: {e}"))?;
    let library: &'static libloading::Library = Box::leak(Box::new(library));
    opened.insert(path.to_path_buf(), (library, handle));
    Ok(library)
}

/// Whether [`library`] has opened `path` in this process — a library that is, is current for
/// its bytes, since an artifact's path is a key over them.
pub fn is_open(path: &Path) -> bool {
    opened().contains_key(path)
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

/// The table a `fn() -> *const T` entry point hands out, for the life of the process; null is a
/// refusal.
/// # Safety
/// The entry point returns a `T` laid out as this process expects — a version was matched first.
pub unsafe fn vtable<T>(library: &'static libloading::Library, name: &CStr) -> Result<&'static T, String> {
    let entry: unsafe extern "C" fn() -> *const T = symbol(library, name)?;
    let table = entry();
    if table.is_null() {
        return Err(format!("`{}` answered null", name.to_string_lossy()));
    }
    Ok(&*table)
}

#[cfg(unix)]
fn load(path: &Path) -> Result<(libloading::Library, Handle), libloading::Error> {
    use libloading::os::unix::{Library, RTLD_LOCAL, RTLD_NOW};
    // NOW, not cargo's default LAZY: the first call into a fresh library must not run the resolver.
    let handle = unsafe { Library::open(Some(path), RTLD_NOW | RTLD_LOCAL) }?.into_raw();
    // SAFETY: the handle `into_raw` just released, taken back by the same type.
    Ok((unsafe { Library::from_raw(handle) }.into(), handle as Handle))
}

/// The binary's OWN folder first: a plugin ships its dependencies beside it, and the default order
/// looks in goofi's folder instead. The flag wants an absolute path, so one is made.
#[cfg(windows)]
fn load(path: &Path) -> Result<(libloading::Library, Handle), libloading::Error> {
    use libloading::os::windows::{Library, LOAD_WITH_ALTERED_SEARCH_PATH};
    // `absolute` fails only on an empty path, which no loader could open either.
    let path = std::path::absolute(path).map_err(|_| libloading::Error::LoadLibraryExWUnknown)?;
    unsafe { Library::load_with_flags(&path, LOAD_WITH_ALTERED_SEARCH_PATH) }.map(|l| (l.into(), 0))
}

unsafe fn c_string(library: &'static libloading::Library, name: &CStr) -> Result<String, String> {
    let f: unsafe extern "C" fn() -> *const c_char = symbol(library, name)?;
    let ptr = f();
    if ptr.is_null() {
        return Err(format!("`{}` answered null", name.to_string_lossy()));
    }
    Ok(CStr::from_ptr(ptr).to_string_lossy().into_owned())
}
