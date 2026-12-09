//! goofi's C front: this program by the file name `goofi-cc` or `goofi-c++` (a hard link of the
//! signed host), which cargo's `cc` crate starts as CC and CXX. A name and not an argument: the
//! `cc` crate starts CC's program alone to learn the compiler family. It only compiles (`-c`,
//! `-E`, `-S` and the version probes); a step that links is refused, because the loader links
//! objects in memory.
//!
//! Which compiler (`OBJHOST_CC_MODE`):
//!   auto    (default) the machine's own `cc` (`c++`) when PATH has one, on Linux and macOS: today's
//!           library on that machine is built by that compiler, so the objects get the same code;
//!           else the bundled zig. On Windows always zig: `cl.exe` takes other flags. On macOS
//!           only when `xcode-select -p` names a developer directory: without the developer
//!           tools `/usr/bin/cc` is a stub that asks the user to install them.
//!   zig     the bundled zig (`zig cc`: clang with its own headers), always
//!   system  the machine's `cc`; an error when PATH has none
//! `OBJHOST_CC_ZIG`: the zig program. `OBJHOST_CC_LOG`: a file that gets one line per call.
//!
//! zig reads `--target` as its own target query and refuses the LLVM triple that the `cc` crate
//! gives, so the front maps each Rust target to zig's triple. On Windows zig ships the MinGW-w64
//! headers and no Microsoft headers: the default is the MinGW triple (gnu ABI). The two ABIs differ
//! only in `long double` on x86-64. `OBJHOST_CC_WINABI=msvc` takes the msvc triple with the
//! MinGW-w64 headers on their GCC path (`_MSC_VER` off, `__GNUC__` on).

use std::path::{Path, PathBuf};
use std::process::Command;

/// The driver (`cc` or `c++`) when this program was started as the C front.
pub fn called_as() -> Option<&'static str> {
    let first = PathBuf::from(std::env::args_os().next()?);
    match first.file_stem()?.to_str()? {
        "goofi-cc" => Some("cc"),
        "goofi-c++" => Some("c++"),
        _ => None,
    }
}

/// Run one compile step. The answer is the compiler's exit code.
pub fn run(driver: &str, rest: &[String]) -> Result<i32, String> {
    let compiles = rest.iter().any(|a| matches!(a.as_str(), "-c" | "-E" | "-S" | "--version" | "-v" | "-dumpversion" | "-dumpmachine" | "-###"));
    if !compiles {
        return Err(format!("goofi cc: refused: a step that links ({}); the loader links objects in memory", rest.join(" ")));
    }
    let mode = env("OBJHOST_CC_MODE").unwrap_or_else(|| "auto".into());
    let system = match mode.as_str() {
        "zig" => None,
        "auto" if cfg!(windows) || (cfg!(target_os = "macos") && !developer_tools()) => None,
        "auto" | "system" => on_path(driver),
        other => return Err(format!("goofi cc: OBJHOST_CC_MODE={other}: not auto, zig or system")),
    };
    if mode == "system" && system.is_none() {
        return Err(format!("goofi cc: OBJHOST_CC_MODE=system and PATH has no {driver}"));
    }
    let (program, argv) = match system {
        Some(program) => {
            log(&format!("system {}", program.display()));
            (program, rest.to_vec())
        }
        None => {
            let zig = env("OBJHOST_CC_ZIG").ok_or("goofi cc: OBJHOST_CC_ZIG names no zig program")?;
            log(&format!("zig {zig}"));
            let mut argv = vec![driver.to_string()];
            argv.extend(zig_args(&zig, rest)?);
            (PathBuf::from(zig), argv)
        }
    };
    let status = Command::new(&program).args(&argv).status().map_err(|e| format!("goofi cc: {}: {e}", program.display()))?;
    Ok(status.code().unwrap_or(1))
}

/// The arguments for zig: the `cc` crate's `--target` as zig's triple, always one target. With
/// none, zig looks for a system `cc` to find the native C library.
fn zig_args(zig: &str, rest: &[String]) -> Result<Vec<String>, String> {
    let msvc = env("OBJHOST_CC_WINABI").as_deref() == Some("msvc");
    let mingw = Path::new(zig).parent().unwrap_or(Path::new(".")).join("lib/libc/include/any-windows-any");
    let windows = |arch: &str| -> Vec<String> {
        if msvc {
            let mut v = vec!["-target".into(), format!("{arch}-windows-msvc"), "-isystem".into(), mingw.display().to_string()];
            v.extend(["-U_MSC_VER", "-D__GNUC__=4", "-fgnu89-inline"].map(String::from));
            v
        } else {
            vec!["-target".into(), format!("{arch}-windows-gnu")]
        }
    };
    // zig makes `__DATE__` and `__TIME__` an error (reproducible builds); gcc and clang warn at
    // most, and a C library that prints its build date compiles with them (libmimalloc-sys).
    // zig compiles a file with `-O0` or no `-O` in its Debug mode: with the undefined-behaviour
    // sanitizer and the stack protector, which gcc, clang and cl do not add. No library of the
    // node path has the sanitizer's handlers (`__ubsan_handle_*`), and none of Windows has the
    // canary (`__stack_chk_*`). Both flags are first: a flag of the build script wins.
    let mut out = vec!["-Wno-error=date-time".to_string(), "-fno-sanitize=undefined".to_string()];
    let mut target = false;
    let mut for_windows = false;
    for a in rest {
        let Some(triple) = a.strip_prefix("--target=") else {
            // A cl.exe flag that build scripts add for MSVC targets, in clang's spelling.
            out.push(if a == "/source-charset:utf-8" { "-finput-charset=UTF-8".into() } else { a.clone() });
            continue;
        };
        target = true;
        for_windows = triple.contains("windows");
        match triple {
            "x86_64-unknown-linux-gnu" => out.extend(["-target", "x86_64-linux-gnu"].map(String::from)),
            "aarch64-unknown-linux-gnu" => out.extend(["-target", "aarch64-linux-gnu"].map(String::from)),
            "x86_64-pc-windows-msvc" => out.extend(windows("x86_64")),
            "aarch64-pc-windows-msvc" => out.extend(windows("aarch64")),
            t if t.starts_with("arm64-apple-macosx") || t == "aarch64-apple-darwin" => out.extend(["-target", "aarch64-macos"].map(String::from)),
            t if t.starts_with("x86_64-apple-macosx") || t == "x86_64-apple-darwin" => out.extend(["-target", "x86_64-macos"].map(String::from)),
            t => return Err(format!("goofi cc: no header set for --target={t}")),
        }
    }
    if !target {
        let host = if cfg!(target_arch = "aarch64") { "aarch64" } else { "x86_64" };
        let os = if cfg!(windows) { "windows-gnu" } else if cfg!(target_os = "macos") { "macos" } else { "linux-gnu" };
        out.splice(2..2, ["-target".to_string(), format!("{host}-{os}")]);
        for_windows = cfg!(windows);
    }
    if for_windows {
        out.insert(2, "-fno-stack-protector".to_string());
    }
    Ok(out)
}

/// Whether macOS has its developer tools: `xcode-select -p` names a directory that exists.
fn developer_tools() -> bool {
    Command::new("/usr/bin/xcode-select").arg("-p").output().is_ok_and(|o| o.status.success() && Path::new(String::from_utf8_lossy(&o.stdout).trim()).is_dir())
}

/// The first `name` program on PATH that is not this program.
fn on_path(name: &str) -> Option<PathBuf> {
    let me = std::env::current_exe().ok().and_then(|p| p.canonicalize().ok());
    let file = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(&file)).find(|p| p.is_file() && p.canonicalize().ok() != me)
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn log(line: &str) {
    if let Some(path) = env("OBJHOST_CC_LOG") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            // One write for the line: calls of parallel builds append to one file.
            let _ = f.write_all(format!("{line}\n").as_bytes());
        }
    }
}
