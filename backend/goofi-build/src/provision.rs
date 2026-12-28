//! What a development checkout needs that cargo cannot provide: the tools on PATH, the system
//! libraries, and the two Python interpreters with the goofi wheel built from source. The build
//! of goofi-pymod runs it ([`build`]), so every cargo command provisions what it builds against.

use std::path::{Path, PathBuf};
#[cfg(any(target_os = "linux", windows))]
use std::process::Command;
use std::time::SystemTime;

use goofi_supervisor::layout;
use goofi_supervisor::progress;

use crate::python::{self, answers, run, uv};

/// A library of the interpreter's install that a program of the build loads from beside itself:
/// the interpreter and, on Windows, the C runtime it carries. The build places them there, and a
/// distribution holds them. macOS has none: the program names its library by an absolute path.
pub fn interpreter_library(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    (name.ends_with(".dll") && (name.starts_with("python") || name.starts_with("vcruntime"))) || (name.starts_with("libpython") && name.contains(".so."))
}

/// The build script of the crate that links the interpreter: make the environments ([`environments`]), tell the
/// linker where the library is, and place it beside the programs of this build (the
/// directories cargo writes them to), where the loader of Windows looks and where the rpath of
/// `.cargo/config.toml` points on Linux.
pub fn build(out_dir: &Path) -> Result<(), String> {
    // A moment before this run, for what it makes and cargo watches: a product dated after the
    // run's start would call this script stale at the next build.
    let (runtime, started) = (layout::runtime(), SystemTime::now() - std::time::Duration::from_secs(2));
    let date = |made: &Path| std::fs::File::options().write(true).open(made).and_then(|f| f.set_modified(started));
    // One provision at a time: cargo commands with different target directories share a runtime.
    let lock = std::fs::create_dir_all(runtime.root()).and_then(|()| std::fs::File::create(runtime.root().join(".provision")));
    let _held = lock.and_then(|file| file.lock().map(|()| file)).map_err(|e| format!("{}: {e}", runtime.root().display()))?;
    environments()?;
    let base = layout::venv_prefix(&runtime.python_ft()).ok_or("the free-threaded environment names no install")?;
    let lib = base.join(if cfg!(windows) { "libs" } else { "lib" });
    println!("cargo:rustc-link-search=native={}", lib.display());
    // OUT_DIR is under `<target>/<profile>/build`, at a depth that differs between cargo versions.
    let profile = out_dir.ancestors().find(|dir| dir.ends_with("build")).and_then(Path::parent).ok_or("OUT_DIR is in no build directory")?;
    let found: Vec<PathBuf> = [&base, &lib].iter().flat_map(|dir| std::fs::read_dir(dir).into_iter().flatten().flatten()).map(|e| e.path()).filter(|p| interpreter_library(p)).collect();
    for (dir, found) in ["", "deps", "examples"].iter().flat_map(|dir| found.iter().map(move |found| (profile.join(dir), found))) {
        let placed = dir.join(found.file_name().unwrap_or_default());
        let same = std::fs::metadata(&placed).ok().zip(std::fs::metadata(found).ok()).is_some_and(|(a, b)| a.len() == b.len());
        if !same {
            let _ = std::fs::remove_file(&placed);
            // A copy with a date of its own in `deps`, where the sweep takes what is old, cargo's
            // or not; a link elsewhere, with the date of the install.
            let copy = || std::fs::copy(found, &placed).and_then(|_| date(&placed));
            let link = std::fs::create_dir_all(&dir).and_then(|()| if dir.ends_with("deps") { copy() } else { std::fs::hard_link(found, &placed).or_else(|_| copy()) });
            link.map_err(|e| format!("{}: {e}", placed.display()))?;
        }
        println!("cargo:rerun-if-changed={}", placed.display());
    }
    // What a provision reads, and an environment that is gone. A bundle's new requirements file
    // is the start's to find: it asks at a terminal for what is missing.
    let (_, requirements) = python::requirement_sets(&layout::bundle_dirs());
    let made = [runtime.python_ft(), runtime.python_gil()].map(|venv| venv.join("pyvenv.cfg"));
    // An environment or an install that this run made is its product: no later run dates it.
    for product in made.iter().chain(&found).filter(|made| std::fs::metadata(made).and_then(|m| m.modified()).is_ok_and(|at| at > started)) {
        let _ = date(product);
    }
    for watched in wheel_sources().iter().chain(&requirements).chain(&made) {
        println!("cargo:rerun-if-changed={}", watched.display());
    }
    Ok(())
}

/// The tools checked, the two environments, the wheel in each and the bundles' packages: from
/// nothing, and again with no effect.
fn environments() -> Result<(), String> {
    let runtime = layout::runtime();
    progress::report("Checking the tools goofi builds with");
    require_uv()?;
    require_audio_libs()?;

    progress::report("Checking goofi's Python interpreters");
    let ft = python::ensure_venv(&runtime.python_ft(), python::PYTHON_FT)?;
    let gil = python::ensure_venv(&runtime.python_gil(), python::PYTHON_GIL)?;

    // The bundles' packages at every run, never gated on presence: uv answers a satisfied list
    // in milliseconds.
    let dirs = layout::bundle_dirs();
    let (shared, gil_only) = python::requirement_sets(&dirs);
    for (label, venv, py, reqs) in [("ft", runtime.python_ft(), &ft, &shared), ("gil", runtime.python_gil(), &gil, &gil_only)] {
        python::install_wheel(&venv, py, &ensure_wheel(label, py)?)?;
        if !reqs.is_empty() {
            progress::report(format!("Installing the node bundles' packages into {label}"));
            python::install_packages(py, reqs)?;
        }
    }
    Ok(())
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

fn require_uv() -> Result<(), String> {
    answers(&mut uv(["--version"])).then_some(()).ok_or_else(|| {
        "goofi needs a working `uv` on PATH — it owns the Python interpreters the node tiers run \
         on. Install it from https://docs.astral.sh/uv/ and re-run."
            .to_string()
    })
}

/// What the wheel is built from: the pymod crate, the workspace crates it links and the lock.
/// Their content is the wheel's key: a wheel built from these bytes is this wheel, whenever it
/// was built.
fn wheel_sources() -> Vec<PathBuf> {
    let root = layout::checkout();
    let mut sources: Vec<PathBuf> = [
        "backend/goofi-pymod",
        "backend/goofi-agent",
        "backend/goofi-supervisor",
        "backend/goofi-core",
        "backend/goofi-codec",
        "backend/goofi-transport",
    ]
    .iter()
    .map(|d| root.join(d))
    .collect();
    sources.push(root.join("Cargo.lock"));
    sources
}

/// The wheel for THIS interpreter: the one under `target/wheels/<label>` when it was built from
/// these very sources, else built now. Answers its directory.
pub fn ensure_wheel(label: &str, py: &Path) -> Result<PathBuf, String> {
    let root = layout::checkout();
    let out = root.join("target").join("wheels").join(label);
    let key = tree_key(&wheel_sources());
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
    let mut maturin = uv(["tool", "run", "maturin", "build", "--release", "-i"]);
    maturin.arg(py).arg("-o").arg(&out).arg("-m").arg(root.join("backend").join("goofi-pymod").join("Cargo.toml"));
    // A build of its own: this runs inside the build of the program, whose cargo holds the
    // target directory, and whose pyo3 description is not this interpreter's. Run from OUTSIDE
    // the repo, where no `.cargo/config.toml` gives that description again.
    crate::clean(&mut maturin);
    maturin.arg("--target-dir").arg(layout::runtime().build().join("target")).current_dir(std::env::temp_dir());
    run(&mut maturin, "build the goofi wheel")?;
    std::fs::write(&stamp, key).map_err(|e| format!("{}: {e}", stamp.display()))?;
    Ok(out)
}

/// One key over every file under `roots`, each by its path within its root and its bytes, in
/// path order: an artifact built from them is found again by content, not by date.
fn tree_key(roots: &[PathBuf]) -> String {
    fn files(path: &Path, out: &mut Vec<PathBuf>) {
        match std::fs::read_dir(path) {
            Ok(entries) => entries.flatten().for_each(|entry| files(&entry.path(), out)),
            Err(_) => out.push(path.to_path_buf()),
        }
    }
    let mut parts = vec![crate::VERSION.as_bytes().to_vec()];
    for root in roots {
        let mut found = Vec::new();
        files(root, &mut found);
        found.sort();
        for path in found {
            parts.push(path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/").into_bytes());
            parts.push(std::fs::read(&path).unwrap_or_default());
        }
    }
    crate::digest(parts.iter().map(Vec::as_slice))
}
