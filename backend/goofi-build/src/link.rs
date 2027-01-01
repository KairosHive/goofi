//! The library of a node: the objects that `rustc` made of it, linked by `rust-lld`, the linker
//! that the Rust toolchain holds for every system. It is linked against the runtime library alone
//! and takes nothing of the machine: no C compiler and no development kit. What the runtime
//! library does not define, the system's own libraries do when the library is opened.
//!
//! Linux and macOS open the library as they open any other. Windows with Smart App Control opens
//! none that was made on this machine: there the finished library is put in memory ([`mapped`]).

use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(windows)]
pub(crate) mod mapped;

/// Link `objects` into `library`, against the runtime library `runtime`, with the toolchain whose
/// libraries for this system are in `libs`.
pub(crate) fn link(objects: &[PathBuf], runtime: &Path, libs: &Path, library: &Path) -> Result<(), String> {
    let lld = libs.with_file_name("bin").join(format!("rust-lld{}", std::env::consts::EXE_SUFFIX));
    if !lld.is_file() {
        return Err(format!("the Rust toolchain has no linker at {}: a toolchain that rustup installs has it", lld.display()));
    }
    // What the compiler calls and no library of the system exports: 128-bit division, `powi`.
    let builtins = std::fs::read_dir(libs).into_iter().flatten().flatten().map(|e| e.path());
    let builtins = builtins.filter(|p| p.extension().is_some_and(|x| x == "rlib") && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("libcompiler_builtins-")));
    let mut cmd = Command::new(&lld);
    #[cfg(target_os = "linux")]
    cmd.args(["-flavor", "gnu", "-shared", "-Bsymbolic", "--gc-sections", "--eh-frame-hdr", "-z", "now", "-o"]).arg(library).arg(runtime);
    #[cfg(target_os = "macos")]
    {
        let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x86_64" };
        cmd.args(["-flavor", "darwin", "-dylib", "-arch", arch, "-platform_version", "macos", "11.0", "11.0", "-dead_strip", "-undefined", "dynamic_lookup"]);
        // Where the system looks for the runtime library: where it is now, and where it lies from
        // a shipped node (`out/<key>/<stem>/`) after the distribution is unpacked somewhere else.
        let (held, tag) = (runtime.parent().unwrap_or(runtime), runtime.parent().and_then(Path::file_name).unwrap_or_default());
        cmd.arg("-rpath").arg(held).arg("-rpath").arg(Path::new("@loader_path/../../../rt").join(tag));
        cmd.arg("-o").arg(library).arg(runtime);
    }
    #[cfg(windows)]
    {
        let _ = runtime;
        cmd.args(["-flavor", "link", "/nologo", "/dll", "/noentry", "/noimplib"]).arg(format!("/out:{}", library.display()));
        mapped::names(&lld, objects, library, &mut cmd)?;
    }
    crate::run("rust-lld", cmd.args(objects).args(builtins))
}
