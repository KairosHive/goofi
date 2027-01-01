//! `goofi-dist <dir> [<sign>...]`: the release files of the `goofi` built beside this program, a
//! checkout's build. They are the distribution (`layout::Dist`) as one archive named by the
//! system's triple, and `version`: what `install.sh` fetches. `<sign>` is the command that signs
//! the files given after it, as the publisher: `signtool sign ...` on Windows, `codesign ...` on
//! macOS. It signs every file that the system loads as code.

use std::path::{Path, PathBuf};
use std::process::Command;

use goofi_build::provision::{ensure_wheel, interpreter_library};
use goofi_build::python::{self, query, run};
use goofi_cli::screen::Screen;
use goofi_supervisor::layout::{self, PythonEnv, Tool};
use goofi_supervisor::progress;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let screen = Screen::begin();
    let done = match args.as_slice() {
        [out, sign @ ..] => release(out.as_ref(), sign),
        _ => Err("usage: goofi-dist <dir> [<sign>...]".to_string()),
    };
    match &done {
        Ok(()) => screen.ready("The release files are written"),
        Err(e) => screen.failed("goofi-dist wrote no release files", e),
    }
    std::process::exit(done.is_err() as i32)
}

/// Write the release files to `out`, which must not exist.
fn release(out: &Path, sign: &[String]) -> Result<(), String> {
    let io = |e: std::io::Error| format!("{}: {e}", out.display());
    if out.exists() {
        return Err(format!("{} exists: name a directory that does not", out.display()));
    }
    let (name, version) = (format!("goofi-{}", host_triple()?), format!("{}\n", layout::VERSION));
    dist(&out.join(&name))?;
    if !sign.is_empty() {
        progress::report("Signing the code");
        signed(&out.join(&name), sign)?;
    }
    progress::report("Packing the archive");
    std::fs::write(out.join(&name).join("version"), &version).map_err(io)?;
    // Every name is relative to `out`: a tar that reads `C:` as a host sees no drive.
    let mut tar = Command::new("tar");
    run(tar.current_dir(out).args(["-czf", &format!("{name}.tar.gz"), "-C", &name, "."]), "pack the archive")?;
    std::fs::remove_dir_all(out.join(&name)).and_then(|()| std::fs::write(out.join("version"), version)).map_err(io)
}

/// Write the distribution to `out`.
fn dist(out: &Path) -> Result<(), String> {
    let io = |e: std::io::Error| format!("{}: {e}", out.display());
    let beside = std::env::current_exe().map_err(io)?.parent().ok_or("this program has no directory")?.to_path_buf();
    let goofi = beside.join(format!("goofi{}", std::env::consts::EXE_SUFFIX));
    if !goofi.is_file() {
        return Err(format!("no built goofi at {}: a checkout's `cargo build` makes both programs", goofi.display()));
    }
    let (runtime, dist) = (layout::runtime(), layout::Dist::at(out));
    let uv = layout::on_path(Tool::Uv).ok_or("no `uv` on PATH to distribute")?;
    let sysroot = layout::command(Tool::Rustc).args(["--print", "sysroot"]).output().ok().filter(|o| o.status.success());
    let sysroot = PathBuf::from(String::from_utf8_lossy(&sysroot.ok_or("`rustc --print sysroot` gave no answer")?.stdout).trim());

    progress::report("Copying the program and the node toolchain");
    // The build placed the interpreter's library beside the program.
    copy_files(&beside, out, |p| interpreter_library(p) || *p == goofi).map_err(io)?;
    // The compiler and the libraries it loads: beside it on Windows, in `lib` elsewhere.
    let bin = dist.toolchain().join("bin");
    copy_files(&sysroot.join("bin"), &bin, |p| p.file_stem().is_some_and(|s| s == "rustc") || p.extension().is_some_and(|x| x == "dll")).map_err(io)?;
    let compiler = |p: &PathBuf| ["librustc_driver", "libLLVM", "libstd-"].iter().any(|lib| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(lib)));
    copy_files(&sysroot.join("lib"), &dist.toolchain().join("lib"), compiler).map_err(io)?;
    // The standard library, without the sanitizer runtimes: no node is built with one.
    let host = Path::new("lib").join("rustlib").join(host_triple()?);
    let (std, tools) = (host.join("lib"), host.join("bin"));
    copy_files(&sysroot.join(&std), &dist.toolchain().join(&std), |p| !p.to_string_lossy().contains("_rt.")).map_err(io)?;
    // The linker of a node.
    copy_files(&sysroot.join(&tools), &dist.toolchain().join(&tools), |p| p.file_stem().is_some_and(|s| s == "rust-lld")).map_err(io)?;
    std::fs::copy(&uv, bin.join(uv.file_name().unwrap_or_default())).map_err(io)?;

    progress::report("Copying the SDK crates, the node bundles and the goofi wheel");
    let built = goofi_build::runtime()?;
    std::fs::create_dir_all(dist.sdk()).and_then(|()| std::fs::write(dist.sdk().join("tag"), &built.tag)).map_err(io)?;
    for lib in &built.closure {
        std::fs::copy(lib, dist.sdk().join(lib.file_name().unwrap_or_default())).map_err(io)?;
    }
    // The node bundles, with the runtime library and the node libraries that the build of goofi made.
    copy_tree(&layout::bundles(), &dist.bundles()).map_err(io)?;
    let library = goofi_build::library_path(&dist.build(), &built.tag);
    std::fs::create_dir_all(library.parent().unwrap_or(out)).and_then(|()| std::fs::copy(&built.library, &library)).map_err(io)?;
    let base = runtime.build();
    let nodes = std::fs::read_dir(dist.bundles()).map_err(io)?.flatten().flat_map(|bundle| std::fs::read_dir(bundle.path()).into_iter().flatten().flatten());
    for node in nodes.map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "rs")) {
        let Some(sdk) = std::fs::read_to_string(&node).ok().as_deref().and_then(goofi_build::sdk_of) else { continue };
        let build = goofi_build::built(sdk, &node).map_err(|why| format!("{}: {why}: build goofi again", node.display()))?;
        copy_tree(&build, &dist.build().join(build.strip_prefix(&base).unwrap_or(&build))).map_err(io)?;
    }
    // macOS links the embedded interpreter's library under the absolute name uv gave it at
    // install, which no search path answers: the library goes beside the copied program, as the
    // build places it on the other systems, and the program is told that name.
    if cfg!(target_os = "macos") {
        let venv = runtime.python(PythonEnv::Expressions);
        let named = layout::venv_prefix(&venv).ok_or("the expressions' environment names no install")?;
        let install = named.canonicalize().map_err(|e| format!("{}: {e}", named.display()))?;
        let file = query(&python::interpreter(PythonEnv::Expressions)?, "import sysconfig;print(sysconfig.get_config_var('LDLIBRARY'))").unwrap_or_default();
        let lib = Path::new("lib").join(&file);
        std::fs::copy(install.join(&lib), out.join(&file)).map_err(io)?;
        let mut rename = Command::new("install_name_tool");
        // Either spelling of the install, once each: the tool refuses a name given twice.
        for was in std::collections::BTreeSet::from([&named, &install]) {
            rename.arg("-change").arg(was.join(&lib)).arg(Path::new("@loader_path").join(&file));
        }
        run(rename.arg(out.join("goofi")), "name the distribution's interpreter library")?;
    }
    // The goofi wheel: a start fetches the interpreters and what the wheel needs.
    let wheel = python::wheel_in(&ensure_wheel(&python::interpreter(PythonEnv::Nodes)?)?)?;
    let held = dist.wheels();
    std::fs::create_dir_all(&held).and_then(|()| std::fs::copy(&wheel, held.join(wheel.file_name().unwrap_or_default()))).map_err(io)?;
    // Windows: numpy too, for each environment. Its files of PyPI carry no signature, and Smart
    // App Control opens none of them: the release signs these.
    for env in PythonEnv::ALL.into_iter().filter(|_| cfg!(windows)) {
        let base = layout::venv_prefix(&runtime.python(env)).ok_or("an environment names no install")?.join("python.exe");
        let version = query(&python::interpreter(env)?, "import numpy;print(numpy.__version__)").ok_or("an environment holds no numpy")?;
        let mut fetch = Command::new(base);
        fetch.args(["-m", "pip", "--isolated", "--disable-pip-version-check", "download", "--no-deps", "--only-binary", ":all:", "-d"]).arg(&held).arg(format!("numpy=={version}"));
        run(&mut fetch, "fetch numpy's wheel")?;
    }
    Ok(())
}

/// Sign every file of the distribution at `out` that the system loads as code, with the command
/// `sign` and the files after it: a Windows or a macOS program or library, by its first bytes,
/// in the tree and in each wheel. The interpreter's libraries on Windows carry their makers'
/// signatures.
fn signed(out: &Path, sign: &[String]) -> Result<(), String> {
    fn code(dir: &Path, found: &mut Vec<PathBuf>) {
        for path in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
            let mut magic = [0u8; 4];
            if path.is_dir() {
                code(&path, found);
            } else if std::fs::File::open(&path).and_then(|mut file| std::io::Read::read_exact(&mut file, &mut magic)).is_ok()
                && (magic.starts_with(b"MZ") || [[0xcf, 0xfa, 0xed, 0xfe], [0xca, 0xfe, 0xba, 0xbe]].contains(&magic))
                && !(cfg!(windows) && interpreter_library(&path))
            {
                found.push(path);
            }
        }
    }
    let io = |e: std::io::Error| format!("{}: {e}", out.display());
    let wheels = layout::Dist::at(out).wheels();
    let unpacked = out.with_extension("wheels");
    // A wheel names the hash of each file, so `wheel` unpacks it and packs it again. Each in a
    // directory of its own: `wheel` names the tree by the package and its version, which the
    // numpy of two interpreters share.
    let held: Vec<PathBuf> = std::fs::read_dir(&wheels).map_err(io)?.flatten().map(|e| e.path()).collect();
    for (index, wheel) in held.iter().enumerate() {
        run(python::uv(["tool", "run", "wheel", "unpack", "-d"]).arg(unpacked.join(index.to_string())).arg(wheel), "unpack a wheel")?;
    }
    let mut files = Vec::new();
    code(out, &mut files);
    code(&unpacked, &mut files);
    for files in files.chunks(40) {
        run(Command::new(&sign[0]).args(&sign[1..]).args(files), "sign the code")?;
    }
    let trees = std::fs::read_dir(&unpacked).map_err(io)?.flatten().flat_map(|own| std::fs::read_dir(own.path()).into_iter().flatten().flatten());
    for tree in trees.map(|e| e.path()) {
        run(python::uv(["tool", "run", "wheel", "pack", "-d"]).arg(&wheels).arg(&tree), "pack a wheel")?;
    }
    std::fs::remove_dir_all(&unpacked).map_err(io)
}

/// The triple of this system's toolchain, asked of `rustc`.
fn host_triple() -> Result<String, String> {
    let out = layout::command(Tool::Rustc).arg("-vV").output().map_err(|e| format!("run rustc: {e}"))?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find_map(|l| l.strip_prefix("host: ").map(str::to_string))
        .ok_or_else(|| "`rustc -vV` reported no host triple".to_string())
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
