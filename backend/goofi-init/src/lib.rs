//! `cargo run -p goofi-init`: what a development checkout needs that cargo cannot provide — the
//! tools on PATH, the system libraries, the two Python interpreters with the goofi wheel built from
//! source, the cargo config pointing pyo3 at one, the frontend's dependencies. No pyo3 here.

use std::path::{Path, PathBuf};
#[cfg(any(target_os = "linux", windows))]
use std::process::Command;
use std::time::Duration;

use goofi_supervisor::layout::{self, Tool};
use goofi_supervisor::progress;

pub mod dist;
pub mod python;
pub mod screen;
use python::{answers, query, run, uv};

/// The repo root. Nothing is resolved, so a checkout reached through a symlink stays spelled the
/// way the caller reached it.
pub fn repo_root() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest.ancestors().nth(2).unwrap_or(manifest).to_path_buf()
}

/// The interpreter this build links against, as cargo resolved it — `None` until [`init`] has run.
/// Read from the ENVIRONMENT, which cargo has already expanded, not from the config file's text.
pub fn interpreter() -> Option<PathBuf> {
    std::env::var_os("PYO3_PYTHON").map(PathBuf::from).filter(|p| p.is_file())
}

/// A DLL of the interpreter's install that the program loads on Windows: the interpreter and the
/// C runtime it carries. The build stages them beside the program, and a distribution holds them.
pub fn interpreter_dll(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    name.ends_with(".dll") && (name.starts_with("python") || name.starts_with("vcruntime"))
}

/// The instruction printed wherever readiness is demanded, so the wording exists once.
pub const RUN_ME: &str = "run `cargo run -p goofi-init` first — it provisions the Python \
                          interpreters in goofi's runtime and the frontend's dependencies \
                          (needs `uv` and `npm` on PATH)";

/// Provision everything, from nothing, idempotently.
pub fn init(root: &Path) -> Result<(), String> {
    let runtime = layout::runtime();
    progress::report("Checking the tools goofi builds with");
    require_uv(&runtime)?;

    // Both tools asked for BEFORE either is used, so a long provision cannot stop for want of npm.
    let frontend = root.join("frontend");
    let needs_npm = frontend.join("package.json").is_file();
    if needs_npm {
        require_npm()?;
    }
    require_audio_libs()?;

    progress::report("Checking goofi's Python interpreters");
    let ft = python::ensure_venv(&runtime, &runtime.python_ft(), python::PYTHON_FT)?;
    let gil = python::ensure_venv(&runtime, &runtime.python_gil(), python::PYTHON_GIL)?;

    // The config BEFORE the wheels, so a failed wheel build still leaves a config a re-run can use.
    write_config(root, &ft)?;

    // The bundles' packages every time, never gated on presence: a bundle added since the last
    // run names new ones, and uv answers a satisfied list in milliseconds.
    let dirs = bundle_dirs(root);
    let (shared, gil_only) = python::requirement_sets(&dirs);
    for (label, py, reqs) in [("ft", &ft, &shared), ("gil", &gil, &gil_only)] {
        if !python::has_goofi(py) {
            let wheels = ensure_wheel(root, &runtime, label, py)?;
            python::install_wheel(&runtime, py, &wheels)?;
        }
        if !reqs.is_empty() {
            progress::report(format!("Installing the node bundles' packages into {label}"));
            python::install_packages(&runtime, py, reqs)?;
        }
    }

    // Run every time, never gated on `node_modules`: no lockfile ships, so `npm install` IS the
    // resolve step and a presence check would sail past a new dependency.
    if needs_npm {
        progress::report("Installing the frontend's dependencies");
        run(layout::command(Tool::Npm).args(["install", "--no-fund", "--no-audit"]).current_dir(&frontend), "install the frontend's dependencies")?;
    }
    let build = runtime.build();
    let swept = [
        sweep_target(&root.join("target"), STALE_AFTER),
        sweep_target(&build.join("target"), STALE_AFTER),
        sweep_entries(&build.join("out"), STALE_AFTER),
        sweep_entries(&build.join("crates"), STALE_AFTER),
    ];
    let (entries, bytes) = swept.iter().fold((0, 0), |(n, b), (en, eb)| (n + en, b + eb));
    if entries > 0 {
        progress::note(format!("removed {entries} build artifacts untouched for {} days ({} MB)", STALE_AFTER.as_secs() / 86_400, bytes >> 20));
    }
    Ok(())
}

/// How long a build artifact may go unused before the next provision removes it.
pub const STALE_AFTER: Duration = Duration::from_secs(3 * 86_400);

/// Remove every artifact under `target/<profile>/{incremental,deps,build,.fingerprint}` that no
/// build has touched for `stale`. Cargo never removes a superseded one, so a hash that moved on —
/// a feature set, a profile, a dependency — leaves its whole output behind; cargo rebuilds what
/// this takes and it still needs. Answers how many entries went and how many bytes with them.
pub fn sweep_target(target: &Path, stale: Duration) -> (usize, u64) {
    let Ok(profiles) = std::fs::read_dir(target) else { return (0, 0) };
    let kinds = profiles.flatten().filter(|p| p.path().is_dir()).flat_map(|profile| {
        ["incremental", "deps", "build", ".fingerprint"].map(|kind| sweep_entries(&profile.path().join(kind), stale))
    });
    kinds.fold((0, 0), |(n, b), (en, eb)| (n + en, b + eb))
}

/// Remove every entry of `dir` untouched for `stale`: a node build's `out/<key>` and `crates/<key>`
/// are never reused once its source or the SDK moves on. Answers entries and bytes removed.
pub fn sweep_entries(dir: &Path, stale: Duration) -> (usize, u64) {
    let Ok(artifacts) = std::fs::read_dir(dir) else { return (0, 0) };
    let now = std::time::SystemTime::now();
    let (mut entries, mut bytes) = (0, 0);
    for artifact in artifacts.flatten() {
        let path = artifact.path();
        let touched = artifact.metadata().and_then(|m| m.modified()).ok();
        let old = touched.and_then(|t| now.duration_since(t).ok()).is_some_and(|age| age > stale);
        if !old {
            continue;
        }
        let size = size_of(&path);
        let removed = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
        if removed.is_ok() {
            entries += 1;
            bytes += size;
        }
    }
    (entries, bytes)
}

fn size_of(path: &Path) -> u64 {
    match std::fs::metadata(path) {
        Ok(m) if m.is_dir() => std::fs::read_dir(path).map(|d| d.flatten().map(|e| size_of(&e.path())).sum()).unwrap_or(0),
        Ok(m) => m.len(),
        Err(_) => 0,
    }
}

fn require_npm() -> Result<(), String> {
    answers(layout::command(Tool::Npm).arg("--version")).then_some(()).ok_or_else(|| {
        "goofi needs a working `npm` on PATH — the app is compiled into the binary, so building it \
         is part of building goofi. Install Node.js from https://nodejs.org and re-run."
            .to_string()
    })
}

/// The system libraries cpal's Linux hosts link, each with the Debian package that carries it.
/// Linux only: `jack` dlopens on Windows and macOS, and cpal target-gates the rest.
#[cfg(target_os = "linux")]
const AUDIO_LIBS: &[(&str, &str)] = &[("alsa", "libasound2-dev"), ("jack", "libjack-jackd2-dev")];

#[cfg(target_os = "linux")]
fn pkg_config(args: &[&str]) -> bool {
    answers(Command::new("pkg-config").args(args))
}

/// goofi offers every audio host the machine runs, and on Linux each links a system library. A
/// missing one surfaces as a `pkg-config` failure deep in someone else's build script — a setup
/// step in disguise — so they are named here together, with the command that installs them.
#[cfg(target_os = "linux")]
fn require_audio_libs() -> Result<(), String> {
    if !pkg_config(&["--version"]) {
        return Err("goofi needs `pkg-config` on PATH to find the audio libraries its hosts link. \
                    Install it (`sudo apt install pkg-config`) and re-run."
            .to_string());
    }
    let missing: Vec<&str> =
        AUDIO_LIBS.iter().filter(|(lib, _)| !pkg_config(&["--exists", lib])).map(|(_, pkg)| *pkg).collect();
    if missing.is_empty() {
        return Ok(());
    }
    Err(format!(
        "goofi plays through every audio host this machine runs, and each links a system library. \
         Install the missing ones and re-run:\n  sudo apt install {}",
        missing.join(" ")
    ))
}

/// The same statement for Windows, where the library the audio hosts need is a BUILD one: ASIO is
/// the only way past an interface's first stereo pair, and its binding is generated by bindgen,
/// which loads libclang. Nothing else is asked of the user — asio-sys downloads its own SDK — so
/// this one library is the whole of the opt-out, and `--no-default-features` is it.
#[cfg(windows)]
fn require_audio_libs() -> Result<(), String> {
    let named = std::env::var_os("LIBCLANG_PATH").is_some();
    let installed = ["C:/Program Files/LLVM/bin/libclang.dll", "C:/Program Files (x86)/LLVM/bin/libclang.dll"]
        .iter()
        .any(|p| Path::new(p).is_file());
    let on_path = answers(Command::new("clang").arg("--version"));
    if named || installed || on_path {
        return Ok(());
    }
    Err("goofi reaches a multi-channel interface through ASIO, whose binding is generated at build \
         time by bindgen — so it needs libclang. Install LLVM (`winget install LLVM.LLVM`) and \
         re-run, or build without it: `cargo run --no-default-features --features python`."
        .to_string())
}

#[cfg(not(any(target_os = "linux", windows)))]
fn require_audio_libs() -> Result<(), String> {
    Ok(())
}

fn require_uv(runtime: &layout::Runtime) -> Result<(), String> {
    answers(&mut uv(runtime, ["--version"])).then_some(()).ok_or_else(|| {
        "goofi needs a working `uv` on PATH — it owns the Python interpreters the node tiers run \
         on. Install it from https://docs.astral.sh/uv/ and re-run."
            .to_string()
    })
}

/// What the wheel is built from, as one key: the pymod crate, the workspace crates it links and
/// the lock, by content. A wheel built from these bytes is this wheel, whenever it was built.
fn wheel_key(root: &Path) -> String {
    let mut sources: Vec<PathBuf> = [
        "backend/goofi-pymod",
        "backend/goofi-supervisor",
        "backend/goofi-core",
        "backend/goofi-codec",
        "backend/goofi-transport",
    ]
    .iter()
    .map(|d| root.join(d))
    .collect();
    sources.push(root.join("Cargo.lock"));
    python::tree_digest(env!("CARGO_PKG_VERSION"), &sources)
}

/// The wheel for THIS interpreter: the one under `target/wheels/<label>` when it was built from
/// these very sources, else built now. Answers its directory.
fn ensure_wheel(root: &Path, runtime: &layout::Runtime, label: &str, py: &Path) -> Result<PathBuf, String> {
    let out = root.join("target").join("wheels").join(label);
    let key = wheel_key(root);
    let stamp = out.join("built-from");
    let held = std::fs::read_to_string(&stamp).is_ok_and(|k| k == key)
        && std::fs::read_dir(&out).is_ok_and(|mut d| d.any(|e| e.is_ok_and(|e| e.path().extension().is_some_and(|x| x == "whl"))));
    if held {
        progress::note(format!("the goofi wheel for {label} is built from these sources already"));
        return Ok(out);
    }
    progress::report(format!("Building the goofi wheel for {label}"));
    // Emptied first, so the wheel just built is the only file in it.
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).map_err(|e| format!("wheel output directory: {e}"))?;
    run(
        uv(runtime, ["tool", "run", "maturin", "build", "--release", "-i"])
            .arg(py)
            .arg("-o")
            .arg(&out)
            .arg("-m")
            .arg(root.join("backend").join("goofi-pymod").join("Cargo.toml"))
            // Run from OUTSIDE the repo, or maturin's nested cargo picks `.cargo/config.toml` up
            // and builds against the free-threaded interpreter's home. Hence the absolute paths.
            .current_dir(std::env::temp_dir()),
        "build the goofi wheel",
    )?;
    std::fs::write(&stamp, key).map_err(|e| format!("{}: {e}", stamp.display()))?;
    Ok(out)
}

/// The bundles this repo ships: every directory under `node-bundles/`, sorted.
pub fn bundle_dirs(root: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(root.join("node-bundles"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    dirs
}

/// Point pyo3 at the free-threaded venv, for every cargo command from here on. The link step is
/// all this serves: goofi finds its interpreter and its home from the layout at run time.
fn write_config(root: &Path, ft: &Path) -> Result<(), String> {
    // `-Wl,-rpath` is a GNU/Clang flag `link.exe` rejects, so this is keyed on the TARGET's linker
    // rather than on the reported libdir: a Windows CPython reports one and cannot use it.
    let host = host_triple()?;
    let rpath = query(ft, "import sysconfig;print(sysconfig.get_config_var('LIBDIR'))")
        .filter(|d| d != "None" && !host.ends_with("windows-msvc"))
        .map(|libdir| {
            // First where a distribution holds this install (`layout::Dist::python`): a
            // development build has no such directory, and takes the second. Not on macOS,
            // where the library is linked by an absolute name (`dist` renames it).
            let install = Path::new(&libdir).canonicalize().ok().and_then(|lib| Some(lib.parent()?.file_name()?.to_string_lossy().into_owned()));
            let held = install.filter(|_| !host.contains("apple")).map(|install| format!("$ORIGIN/python/{install}/lib"));
            // Debug-quoted: a raw Windows libdir makes `\U` an invalid TOML escape.
            let flags: Vec<String> = held.into_iter().chain([libdir]).map(|dir| format!("\"-C\", {:?}", format!("link-arg=-Wl,-rpath,{dir}"))).collect();
            format!("\n[target.{host}]\nrustflags = [{}]\n", flags.join(", "))
        })
        .unwrap_or_default();
    let contents = format!(
        "# Generated by `cargo run -p goofi-init` — machine-specific, gitignored, never committed.\n\
         # Points pyo3 at the free-threaded interpreter in goofi's runtime so cargo needs no env\n\
         # vars. Delete this file and re-run goofi-init to reprovision.\n\
         [env]\n\
         PYO3_PYTHON = {ft:?}\n\
         {rpath}",
    );
    let config = root.join(".cargo").join("config.toml");
    if let Some(parent) = config.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::write(&config, contents).map_err(|e| format!("{}: {e}", config.display()))
}

/// The triple cargo will build for, asked of `rustc` rather than assumed.
fn host_triple() -> Result<String, String> {
    let out = layout::command(Tool::Rustc).arg("-vV").output().map_err(|e| format!("run rustc: {e}"))?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find_map(|l| l.strip_prefix("host: ").map(str::to_string))
        .ok_or_else(|| "`rustc -vV` reported no host triple".to_string())
}
