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
    let beside = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.to_path_buf())).ok_or("this program has no directory")?;
    let goofi = beside.join(format!("goofi{}", std::env::consts::EXE_SUFFIX));
    if !goofi.is_file() {
        return Err(format!("no goofi at {}: build it in this profile first (`cargo build`)", goofi.display()));
    }
    if out.exists() {
        return Err(format!("{} exists: name a directory that does not", out.display()));
    }
    let (runtime, dist) = (layout::runtime(), layout::Dist::at(out));
    let uv = layout::on_path(Tool::Uv).ok_or("no `uv` on PATH to distribute")?;
    let sysroot = layout::command(Tool::Rustc).args(["--print", "sysroot"]).output().ok().filter(|o| o.status.success());
    let sysroot = PathBuf::from(String::from_utf8_lossy(&sysroot.ok_or("`rustc --print sysroot` gave no answer")?.stdout).trim());

    progress::report("Copying the program and the node toolchain");
    // On Windows the build staged the interpreter's and the C runtime's DLLs beside the program.
    copy_files(&beside, out, |p| crate::interpreter_dll(p) || *p == goofi).map_err(io)?;
    // The compiler and the libraries it loads: beside it on Windows, in `lib` elsewhere.
    let bin = dist.toolchain().join("bin");
    copy_files(&sysroot.join("bin"), &bin, |p| p.file_stem().is_some_and(|s| s == "rustc") || p.extension().is_some_and(|x| x == "dll")).map_err(io)?;
    let compiler = |p: &PathBuf| ["librustc_driver", "libLLVM", "libstd-"].iter().any(|lib| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(lib)));
    copy_files(&sysroot.join("lib"), &dist.toolchain().join("lib"), compiler).map_err(io)?;
    let std = Path::new("lib").join("rustlib").join(crate::host_triple()?).join("lib");
    copy_tree(&sysroot.join(&std), &dist.toolchain().join(&std)).map_err(io)?;
    std::fs::copy(&uv, bin.join(uv.file_name().unwrap_or_default())).map_err(io)?;

    progress::report("Copying the SDK crates and the Python installs");
    let built = goofi_build::runtime(&runtime.build())?;
    std::fs::create_dir_all(dist.sdk()).and_then(|()| std::fs::write(dist.sdk().join("tag"), &built.tag)).map_err(io)?;
    for lib in &built.closure {
        std::fs::copy(lib, dist.sdk().join(lib.file_name().unwrap_or_default())).map_err(io)?;
    }
    for (label, venv) in [("ft", runtime.python_ft()), ("gil", runtime.python_gil())] {
        let py = layout::venv_python(&venv).ok_or(crate::RUN_ME)?;
        let named = layout::venv_prefix(&venv).ok_or(crate::RUN_ME)?;
        let install = named.canonicalize().map_err(|e| format!("{}: {e}", named.display()))?;
        let copied = dist.python().join(install.file_name().unwrap_or_default());
        copy_tree(&install, &copied).map_err(io)?;
        // macOS links the embedded interpreter's library under the absolute name uv gave it at
        // install, which no search path answers: the copied program is told the copied library.
        if cfg!(target_os = "macos") && label == "ft" {
            let lib = Path::new("lib").join(query(&py, "import sysconfig;print(sysconfig.get_config_var('LDLIBRARY'))").unwrap_or_default());
            let held = Path::new("@loader_path").join(copied.strip_prefix(out).unwrap_or(&copied)).join(&lib);
            let mut rename = Command::new("install_name_tool");
            // Either spelling of the install, once each: the tool refuses a name given twice.
            for was in std::collections::BTreeSet::from([&named, &install]) {
                rename.arg("-change").arg(was.join(&lib)).arg(&held);
            }
            run(rename.arg(out.join("goofi")), "name the distribution's interpreter library")?;
        }
        // The wheel and what it needs, as wheels, fetched by the pip of the install itself.
        let wheel = crate::python::wheel_in(&crate::ensure_wheel(root, &runtime, label, &py)?)?;
        let base = query(&py, "import sys;print(sys._base_executable)").ok_or("the interpreter names no base")?;
        progress::report(format!("Fetching the wheels of {label}"));
        let mut pip = Command::new(base);
        run(pip.args(["-m", "pip", "download", "--only-binary=:all:", "--dest"]).arg(dist.wheels(label)).arg(wheel), "fetch the wheels")?;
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
