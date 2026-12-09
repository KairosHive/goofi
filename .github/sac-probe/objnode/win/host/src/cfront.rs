//! goofi's C front: this program by the file name `goofi-cc` or `goofi-c++` (a hard link of the
//! signed host), which cargo's `cc` crate starts as CC and CXX. A name and not an argument: the
//! `cc` crate starts CC's program alone to learn the compiler family. It only compiles (`-c`,
//! `-E`, `-S` and the version probes); a step that links is refused, because the loader links
//! objects in memory.
//!
//! One rule on every OS: the bundled zig (`zig cc`: clang with the headers of every target it
//! carries). The front reads no compiler of the machine, so the code and the bits of a node do
//! not depend on what the user has installed. `OBJHOST_CC_ZIG`: the zig program.
//! `OBJHOST_CC_LOG`: a file that gets one line per call.
//!
//! zig reads `-target` as its own target query and refuses the LLVM triple that the `cc` crate
//! gives, so the front maps the triple (`SYSTEMS`, `ARCHS`: data, the one thing that differs by
//! target). The flags are one list for every target (`FLAGS`).

use std::path::PathBuf;
use std::process::Command;

/// One system of the node path. zig's name selects the header set that zig carries for it.
struct System {
    /// `std::env::consts::OS` of a host on this system.
    os: &'static str,
    /// The system part of a compiler triple, as rustc spells it.
    triple: &'static str,
    /// How a caller names the oldest OS the code runs on: a system part that the version
    /// follows (the `cc` crate's `arm64-apple-macosx11.0`), and a flag. zig reads that version
    /// from its target alone and ignores the flag without a word.
    oldest: Option<(&'static str, &'static str)>,
    /// zig's name. Linux: glibc. macOS: Apple's SDK headers. Windows: zig carries the MinGW-w64
    /// headers and no Microsoft headers, so the objects have the gnu ABI, which differs from
    /// the MSVC ABI only in `long double` on x86-64.
    zig: &'static str,
}

const SYSTEMS: &[System] = &[
    System { os: "linux", triple: "unknown-linux-gnu", oldest: None, zig: "linux-gnu" },
    System { os: "macos", triple: "apple-darwin", oldest: Some(("apple-macosx", "-mmacosx-version-min=")), zig: "macos" },
    System { os: "windows", triple: "pc-windows-msvc", oldest: None, zig: "windows-gnu" },
];

/// A processor in a compiler triple, and zig's name for it.
const ARCHS: &[(&str, &str)] = &[("x86_64", "x86_64"), ("aarch64", "aarch64"), ("arm64", "aarch64")];

/// What zig gets before the caller's arguments, for every target: a flag of the caller wins.
/// - zig makes `__DATE__` and `__TIME__` an error (reproducible builds); gcc, clang and cl warn
///   at most, and a C library that prints its build date compiles with them (libmimalloc-sys).
/// - zig compiles a file with `-O0` or no `-O` in its Debug mode: with the undefined-behaviour
///   sanitizer and the stack protector. No library of the node path has the sanitizer's handlers
///   (`__ubsan_handle_*`), and none of Windows has the canary (`__stack_chk_*`).
/// - zig adds debug information to every object unless its strip option is set (`-s`); gcc,
///   clang and cl add it when the caller asks (`-g`). It is 6 to 15 times the code in a file of
///   zstd, and it names paths of the machine. Not `-g0`: after it a `-g` of the caller does not
///   win, and a COFF object still names a temporary file whose path differs in each build.
const FLAGS: &[&str] = &["-Wno-error=date-time", "-fno-sanitize=undefined", "-fno-stack-protector", "-s"];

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
    let zig = env("OBJHOST_CC_ZIG").ok_or("goofi cc: OBJHOST_CC_ZIG names no zig program")?;
    log(&format!("zig {zig}"));
    let mut argv = vec![driver.to_string()];
    argv.extend(zig_args(rest)?);
    let status = Command::new(&zig).args(&argv).status().map_err(|e| format!("goofi cc: {zig}: {e}"))?;
    Ok(status.code().unwrap_or(1))
}

/// The arguments for zig: `FLAGS`, one target, then the caller's arguments. zig always gets a
/// target: with none it looks for a system `cc` to find the native C library.
fn zig_args(rest: &[String]) -> Result<Vec<String>, String> {
    let mut target = Target::host()?;
    let mut oldest = None;
    let mut args = Vec::new();
    for a in rest {
        if let Some(triple) = a.strip_prefix("--target=") {
            target = Target::parse(triple).ok_or_else(|| format!("goofi cc: no header set for --target={triple}"))?;
        } else if let Some(version) = SYSTEMS.iter().filter_map(|system| system.oldest).find_map(|(_, flag)| a.strip_prefix(flag)) {
            oldest = Some(version);
        } else if a == "/source-charset:utf-8" {
            // A cl.exe flag that build scripts add for MSVC targets, in clang's spelling.
            args.push("-finput-charset=UTF-8".to_string());
        } else {
            args.push(a.clone());
        }
    }
    // A version in the triple wins over the flag, as in clang.
    if let (None, Some(_), Some(version)) = (target.version, target.system.oldest, oldest) {
        target.version = Some(numbered(version).ok_or_else(|| format!("goofi cc: `{version}` is not an OS version"))?);
    }
    let mut out: Vec<String> = FLAGS.iter().map(|f| f.to_string()).collect();
    out.extend(["-target".to_string(), target.zig()]);
    out.extend(args);
    Ok(out)
}

/// What one call compiles for.
struct Target<'a> {
    arch: &'static str,
    system: &'static System,
    /// The oldest OS the code runs on; with none, zig's own choice.
    version: Option<&'a str>,
}

impl<'a> Target<'a> {
    /// A compiler triple: `arm64-apple-macosx11.0`, `x86_64-pc-windows-msvc`.
    fn parse(triple: &'a str) -> Option<Target<'a>> {
        let (arch, rest) = triple.split_once('-')?;
        let arch = ARCHS.iter().find(|(name, _)| *name == arch)?.1;
        SYSTEMS.iter().find_map(|system| {
            let version = match system.oldest.and_then(|(part, _)| rest.strip_prefix(part)) {
                Some("") => None,
                Some(version) => Some(numbered(version)?),
                None if rest == system.triple => None,
                None => return None,
            };
            Some(Target { arch, system, version })
        })
    }

    /// The machine this program runs on: what a call with no `--target` compiles for.
    fn host() -> Result<Target<'a>, String> {
        let (arch, os) = (std::env::consts::ARCH, std::env::consts::OS);
        match (ARCHS.iter().find(|(name, _)| *name == arch), SYSTEMS.iter().find(|system| system.os == os)) {
            (Some((_, arch)), Some(system)) => Ok(Target { arch, system, version: None }),
            _ => Err(format!("goofi cc: no header set for this machine ({arch}-{os})")),
        }
    }

    /// zig's target query: `aarch64-macos.11.0`, `x86_64-windows-gnu`.
    fn zig(&self) -> String {
        match self.version {
            Some(version) => format!("{}-{}.{version}", self.arch, self.system.zig),
            None => format!("{}-{}", self.arch, self.system.zig),
        }
    }
}

/// `version` when it is digits in parts with dots between: `11.0`.
fn numbered(version: &str) -> Option<&str> {
    version.split('.').all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())).then_some(version)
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
