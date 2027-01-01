//! The library of a node: the objects that `rustc` made of it, linked by `rust-lld`, the linker
//! that the Rust toolchain holds for every system. It is linked against the runtime library, and
//! what that does not define the system's own libraries do when the node is opened: no C compiler
//! and no development kit is needed.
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
    cmd.args(["-flavor", "gnu", "-shared", "-Bsymbolic", "--gc-sections", "--eh-frame-hdr", "-z", "now", "-o"]).arg(library).args(c_libraries()).arg(runtime);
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
    cmd.args(["-flavor", "link", "/nologo", "/dll", "/noentry", "/noimplib"]).arg(format!("/out:{}", library.display()));
    cmd.args(objects).args(builtins);
    // Last: it answers for the names that no object and no builtin defines.
    #[cfg(windows)]
    mapped::names(&lld, objects, runtime, library, &mut cmd)?;
    crate::run("rust-lld", &mut cmd)
}

/// The C library and its math library, where this machine has them: a name linked against them is
/// the newest of its versions, and one that is left open is the oldest, which is slower.
#[cfg(target_os = "linux")]
fn c_libraries() -> Vec<PathBuf> {
    // SAFETY: the math library of the system, which runs nothing when it opens.
    let _math = unsafe { libloading::Library::new("libm.so.6") };
    let mut mapped: Vec<PathBuf> = std::fs::read_to_string("/proc/self/maps").unwrap_or_default().lines().filter_map(|line| Some(line[line.find('/')?..].into())).collect();
    mapped.retain(|path| path.ends_with("libm.so.6") || path.ends_with("libc.so.6"));
    mapped.dedup();
    mapped
}
