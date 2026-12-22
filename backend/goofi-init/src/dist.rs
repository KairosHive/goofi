//! `cargo run -p goofi-init -- dist <dir>`: the distribution of the goofi built beside this
//! program, in the same profile. One directory that runs on a machine with no Rust toolchain, no
//! `uv` and no Node.js, and uses none that the machine has: the program, the node toolchain
//! (`rustc` and the standard library: no cargo, no linker), the SDK crates a node compiles
//! against, `uv`, the two Python installs, and the goofi wheels with what they need.

use std::path::{Path, PathBuf};
use std::process::Command;

use goofi_supervisor::layout::{self, Tool};
use goofi_supervisor::progress;

use crate::python::{query, run};

/// Write the distribution to `out`, which must not exist.
pub fn dist(root: &Path, out: &Path) -> Result<(), String> {
    let io = |e: std::io::Error| format!("{}: {e}", out.display());
    let exe = |name: &str| format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let beside = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.to_path_buf())).ok_or("this program has no directory")?;
    let goofi = beside.join(exe("goofi"));
    if !goofi.is_file() {
        return Err(format!("no goofi at {}: build it in this profile first (`cargo build`)", goofi.display()));
    }
    if out.exists() {
        return Err(format!("{} exists: name a directory that does not", out.display()));
    }
    let runtime = layout::runtime();
    let uv = layout::on_path(Tool::Uv).ok_or("no `uv` on PATH to distribute")?;

    progress::report("Copying the program and the node toolchain");
    // On Windows the build staged the interpreter's and the C runtime's DLLs beside the program.
    let staged = |p: &PathBuf| crate::interpreter_dll(p) || *p == goofi;
    copy_files(&beside, out, staged).map_err(io)?;
    let sysroot = layout::command(Tool::Rustc).args(["--print", "sysroot"]).output().map_err(|e| format!("run rustc: {e}"))?;
    let sysroot = PathBuf::from(String::from_utf8_lossy(&sysroot.stdout).trim());
    let toolchain = out.join("toolchain");
    let compiler = |p: &PathBuf| p.file_stem().is_some_and(|s| s == "rustc") || p.extension().is_some_and(|x| x == "dll");
    copy_files(&sysroot.join("bin"), &toolchain.join("bin"), compiler).map_err(io)?;
    copy_files(&sysroot.join("lib"), &toolchain.join("lib"), |_| true).map_err(io)?;
    let std = Path::new("lib").join("rustlib").join(crate::host_triple()?).join("lib");
    copy_tree(&sysroot.join(&std), &toolchain.join(&std)).map_err(io)?;

    progress::report("Copying the SDK crates, uv and the Python installs");
    let sdk = out.join("sdk");
    std::fs::create_dir_all(&sdk).map_err(io)?;
    for lib in goofi_build::runtime(&runtime.build())?.closure() {
        std::fs::copy(&lib, sdk.join(lib.file_name().unwrap_or_default())).map_err(io)?;
    }
    std::fs::copy(&uv, out.join(exe("uv"))).map_err(io)?;
    for (label, venv) in [("ft", runtime.python_ft()), ("gil", runtime.python_gil())] {
        let py = layout::venv_python(&venv).ok_or(crate::RUN_ME)?;
        let install = layout::venv_prefix(&venv).and_then(|p| p.canonicalize().ok()).ok_or(crate::RUN_ME)?;
        copy_tree(&install, &out.join("python").join(install.file_name().unwrap_or_default())).map_err(io)?;
        // The wheel and what it needs, as wheels, fetched by the pip of the install itself.
        let wheel = crate::python::wheel_in(&crate::ensure_wheel(root, &runtime, label, &py)?)?;
        let base = query(&py, "import sys;print(sys._base_executable)").ok_or("the interpreter names no base")?;
        progress::report(format!("Fetching the wheels of {label}"));
        let mut pip = Command::new(base);
        run(pip.args(["-m", "pip", "download", "--only-binary=:all:", "--dest"]).arg(out.join("wheels").join(label)).arg(wheel), "fetch the wheels")?;
    }
    Ok(())
}

/// Copy the files of `from` that `keep` names into `to`: no directory below it.
fn copy_files(from: &Path, to: &Path, keep: impl Fn(&PathBuf) -> bool) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for path in std::fs::read_dir(from)?.flatten().map(|e| e.path()).filter(|p| p.is_file() && keep(p)) {
        std::fs::copy(&path, to.join(path.file_name().unwrap_or_default()))?;
    }
    Ok(())
}

/// Copy the tree at `from` to `to`, a link as a link, without the caches an interpreter wrote.
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let (path, dest, kind) = (entry.path(), to.join(entry.file_name()), entry.file_type()?);
        #[cfg(unix)]
        if kind.is_symlink() {
            std::os::unix::fs::symlink(std::fs::read_link(&path)?, &dest)?;
            continue;
        }
        if kind.is_dir() && entry.file_name() != "__pycache__" {
            copy_tree(&path, &dest)?;
        } else if !kind.is_dir() {
            std::fs::copy(&path, &dest)?;
        }
    }
    Ok(())
}
