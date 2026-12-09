//! What a node object asks of the system, read before any of its code is mapped.
//!
//! An object reaches the world only through the names it leaves undefined: every call into std,
//! the SDK and the C library is a name the loader binds. This module sorts those names into
//! capability classes, the same way for ELF, COFF and Mach-O: the format's own decoration is
//! removed first (`__imp_` on COFF, the leading underscore of Mach-O), then a Rust name is sorted
//! by its module paths and a C name by the table of its system.
//!
//! The rule is an allowlist. A name is pure only when the table knows that it reaches nothing; a
//! module or a C name the table does not know is class `unknown`, which no grant holds.
//!
//! This is a declaration the user can read and a grant the loader holds a node to. It is not a
//! sandbox: code that breaks memory safety (a compiler soundness defect, an object that did not
//! come from a safe node file) can reach anything in the process without naming it.

use std::collections::BTreeMap;
use std::fmt;

use crate::System;

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Class {
    /// Open, read, write, list or test files and directories.
    Files,
    /// Sockets and name resolution.
    Network,
    /// Start or wait for another program.
    Processes,
    /// Start a thread.
    Threads,
    /// Read environment variables, the arguments, the working directory.
    Environment,
    /// Read the wall clock, or sleep.
    Time,
    /// The process's standard input, output and error.
    Stdio,
    /// The exports of the operating system's own libraries, bound by name: what a device crate
    /// calls (libc, libudev, setupapi, IOKit), and the raw handles of the system. A grant holds
    /// it only with the list of libraries the bundle names (`Libraries`), by an act of the user
    /// for that bundle; `all` never holds it.
    System,
    /// Replace a process-wide hook of the one std all nodes share (the panic hook, the
    /// allocation error hook). Never granted: the runtime owns the one hook.
    Hooks,
    /// Change process-wide state that every node and the host read: set or remove an
    /// environment variable, change the working directory. Never granted.
    Global,
    /// End the whole process by name (`std::process::exit`). Never granted.
    Exit,
    /// What no node may name, with or without the system grant: executable memory, and the
    /// memory or threads of another process. Never granted.
    Forbidden,
    /// A name the table does not know. Never granted.
    Unknown,
}

pub const ALL: [Class; 13] = [
    Class::Files,
    Class::Network,
    Class::Processes,
    Class::Threads,
    Class::Environment,
    Class::Time,
    Class::Stdio,
    Class::System,
    Class::Hooks,
    Class::Global,
    Class::Exit,
    Class::Forbidden,
    Class::Unknown,
];

impl Class {
    pub fn name(self) -> &'static str {
        match self {
            Class::Files => "files",
            Class::Network => "network",
            Class::Processes => "processes",
            Class::Threads => "threads",
            Class::Environment => "environment",
            Class::Time => "time",
            Class::Stdio => "stdio",
            Class::System => "system",
            Class::Hooks => "hooks",
            Class::Global => "global",
            Class::Exit => "exit",
            Class::Forbidden => "forbidden",
            Class::Unknown => "unknown",
        }
    }

    pub fn parse(text: &str) -> Option<Class> {
        ALL.into_iter().find(|c| c.name() == text)
    }

    /// A patch grant may hold this class.
    pub fn grantable(self) -> bool {
        self < Class::Hooks
    }

    fn bit(self) -> u16 {
        1 << self as u16
    }
}

/// A set of classes: what a grant holds, or the classes any one of which permits a name.
#[derive(Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Caps(u16);

impl Caps {
    pub const NONE: Caps = Caps(0);

    pub fn of(class: Class) -> Caps {
        Caps(class.bit())
    }
    /// Every class `all` holds: each class a grant may hold but `system`, which comes only with
    /// the list of libraries a bundle names.
    pub fn grantable() -> Caps {
        ALL.into_iter().filter(|c| c.grantable() && *c != Class::System).fold(Caps::NONE, Caps::with)
    }
    pub fn with(self, class: Class) -> Caps {
        Caps(self.0 | class.bit())
    }
    pub fn has(self, class: Class) -> bool {
        self.0 & class.bit() != 0
    }
    pub fn meets(self, other: Caps) -> bool {
        self.0 & other.0 != 0
    }
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
    pub fn union(self, other: Caps) -> Caps {
        Caps(self.0 | other.0)
    }
    pub fn iter(self) -> impl Iterator<Item = Class> {
        ALL.into_iter().filter(move |c| self.has(*c))
    }
    fn first(self) -> Option<Class> {
        self.iter().next()
    }

    /// A grant as the user writes it: `none`, `all` (every grantable class but `system`) or a list
    /// such as `files,network,system`. A class no grant may hold is an error, not a silent no.
    pub fn parse_grant(text: &str) -> Result<Caps, String> {
        match text.trim() {
            "none" | "" => Ok(Caps::NONE),
            "all" => Ok(Caps::grantable()),
            list => list.split(',').try_fold(Caps::NONE, |caps, part| match Class::parse(part.trim()) {
                Some(c) if c.grantable() => Ok(caps.with(c)),
                Some(c) => Err(format!("`{}` is never granted to a node", c.name())),
                None => Err(format!("`{part}` is not a capability class")),
            }),
        }
    }
}

impl fmt::Display for Caps {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_empty() {
            return f.write_str("none");
        }
        let names: Vec<&str> = self.iter().map(Class::name).collect();
        f.write_str(&names.join(","))
    }
}

impl fmt::Debug for Caps {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// What the objects of one node ask for: each set of permitting classes with the names that need
/// it. A set of one class is a plain need; a larger set is permitted by any one of them (the C
/// `close` of a file, a socket or a pipe).
#[derive(Clone, Default, Debug)]
pub struct Report {
    pub needs: BTreeMap<u16, (Caps, Vec<String>)>,
    /// Names that reach nothing.
    pub pure: usize,
    /// The runtime build tag the objects name, when they name exactly one.
    pub tag: Option<String>,
}

impl Report {
    /// Classify the names that one node's objects take from outside them.
    pub fn of<'a>(imports: impl IntoIterator<Item = &'a str>, system: System) -> Report {
        let mut report = Report::default();
        let mut tags = Vec::new();
        for import in imports {
            let name = undecorate(import, system);
            if let Some(tag) = tag_of(name) {
                tags.push(tag.to_string());
                continue;
            }
            let needs = classify(name, system);
            if needs.is_empty() {
                report.pure += 1;
            } else {
                report.needs.entry(needs.0).or_insert((needs, Vec::new())).1.push(readable(name));
            }
        }
        match tags.len() {
            0 => {}
            1 => report.tag = tags.pop(),
            _ => report.needs.entry(Caps::of(Class::Unknown).0).or_insert((Caps::of(Class::Unknown), Vec::new())).1.push(format!("two build tags: {}", tags.join(", "))),
        }
        report
    }

    /// The classes the node asks for: each plain need, and for a set the first class when no
    /// plain need already permits it.
    pub fn caps(&self) -> Caps {
        let plain = self.needs.values().filter(|(c, _)| c.iter().count() == 1).fold(Caps::NONE, |a, (c, _)| a.union(*c));
        self.needs.values().fold(plain, |a, (c, _)| if a.meets(*c) { a } else { a.with(c.first().expect("a need")) })
    }

    /// Why `grant` does not let this node load, with up to three names for each missing need.
    pub fn refusal(&self, grant: Caps) -> Option<String> {
        let missing: Vec<String> = self
            .needs
            .values()
            .filter(|(c, _)| !grant.meets(*c))
            .map(|(c, names)| {
                let shown: Vec<&str> = names.iter().take(3).map(String::as_str).collect();
                let more = if names.len() > 3 { format!(", and {} more", names.len() - 3) } else { String::new() };
                let what = if c.iter().count() == 1 { c.to_string() } else { format!("one of {c}") };
                let never = if c.iter().all(|k| !k.grantable()) { ", which no grant holds" } else { "" };
                format!("{what}{never} ({}{more})", shown.join(", "))
            })
            .collect();
        (!missing.is_empty()).then(|| format!("the node asks for {} and the grant holds `{grant}`", missing.join("; ")))
    }
}

/// The name as its object spells it, without the format's decoration: COFF names an import of a
/// library's symbol `__imp_<name>`; Mach-O puts an underscore before every C-level name; an ELF
/// object can name one version of a C library's symbol, `<name>@<version>` (the libc crate does).
pub fn undecorate(name: &str, system: System) -> &str {
    match system {
        System::Windows => name.strip_prefix("__imp_").unwrap_or(name),
        System::Macos => name.strip_prefix('_').unwrap_or(name),
        System::Linux => name.split_once('@').map_or(name, |(bare, _)| bare),
    }
}

/// The build tag a name carries: `goofi_rt_tag_<hex>` or `probe_rt_tag_<label>`.
pub fn tag_of(name: &str) -> Option<&str> {
    ["goofi_rt_tag_", "probe_rt_tag_"].iter().any(|p| name.starts_with(p)).then_some(name)
}

/// A symbol name as a person reads it.
pub fn readable(name: &str) -> String {
    match rustc_demangle::try_demangle(name) {
        Ok(d) => format!("{d:#}"),
        Err(_) => name.to_string(),
    }
}

/// The classes any one of which permits `name` (decoration removed); empty when it reaches
/// nothing.
pub fn classify(name: &str, system: System) -> Caps {
    // An emulated-TLS object names the control record of a thread-local of the runtime.
    if let Some(var) = name.strip_prefix(crate::elf::EMUTLS) {
        return classify(var, system);
    }
    match rustc_demangle::try_demangle(name) {
        Ok(d) if name.starts_with("_R") || name.starts_with("_ZN") => rust_name(&format!("{d:#}")),
        _ => c_name(name, system).unwrap_or(Caps::of(Class::System)),
    }
}

/// Is `name` (decoration removed) a C name that the system grant binds from the libraries the
/// bundle names, not from the runtime library: a `system` name, or the C form of `exit` or
/// `global`. No node grant holds those two; a program's grant holds them with `system` (a build
/// script's `_exit` after a failed `exec`), and the C library is where they are.
pub fn system_import(name: &str, system: System) -> bool {
    !crate::rust_symbol(name) && [Class::System, Class::Exit, Class::Global].map(Caps::of).contains(&classify(name, system))
}

/// Is a weak reference to `name` (an ELF object's optional hook, such as zstd's `ZSTD_trace_*`)
/// one the loader binds to null: a C name that is on no list. Such a reference reaches nothing,
/// with or without the system grant, so the gate does not ask for it.
pub fn null_weak(name: &str, system: System) -> bool {
    !crate::rust_symbol(name) && tag_of(name).is_none() && classify(undecorate(name, system), system) == Caps::of(Class::System)
}

/// The functions that load a library, which the system grant binds to goofi's checked versions
/// (`system::checked`): they open only a library of the system's own directories, never a file
/// made on the machine.
pub fn loader(name: &str, system: System) -> bool {
    let names: &[&str] = match system {
        System::Linux | System::Macos => &["dlopen", "dlerror"],
        System::Windows => &["LoadLibraryA", "LoadLibraryW", "LoadLibraryExA", "LoadLibraryExW"],
    };
    names.contains(&name)
}

/// A demangled Rust name: the worst class of every path in it (the function's own, and those of
/// the types in its generic arguments).
fn rust_name(text: &str) -> Caps {
    // `Path` has methods that ask the file system, under a module that is otherwise text work.
    const PATH_FS: &[&str] = &["exists", "try_exists", "metadata", "symlink_metadata", "canonicalize", "read_link", "read_dir", "is_file", "is_dir", "is_symlink"];
    if let Some(method) = text.strip_prefix("<std::path::Path>::") {
        if PATH_FS.contains(&method) {
            return Caps::of(Class::Files);
        }
    }
    let paths = text.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == ':')).filter(|t| !t.starts_with(':') && t.contains("::"));
    let mut worst: Option<Class> = None;
    for path in paths {
        if let Some(class) = path_class(path) {
            worst = Some(worst.map_or(class, |w| w.max(class)));
        }
    }
    worst.map_or(Caps::NONE, Caps::of)
}

/// The class of one path, by the longest module prefix the table knows.
fn path_class(path: &str) -> Option<Class> {
    let (krate, rest) = path.split_once("::").unwrap_or((path, ""));
    let under = |prefixes: &[&str]| prefixes.iter().any(|p| rest == *p || rest.starts_with(&format!("{p}::")));
    match krate {
        // Language and data crates with no system call: the allocator shims, text, numbers, FFT,
        // run-time CPU feature detection (an instruction on x86-64; a cached read of the
        // processor's feature registers or auxiliary vector elsewhere: no capability).
        "core" | "alloc" | "__rustc" | "std_detect" | "hashbrown" | "rustfft" | "realfft" | "libm" | "num_complex" | "num_traits" | "num_integer" | "strength_reduce" | "transpose"
        | "primal_check" | "serde" | "serde_core" | "serde_json" | "indexmap" | "equivalent" | "itoa" | "zmij" | "ryu" | "memchr" | "half" | "zerocopy" | "rmp" | "rmpv" | "rmp_serde"
        | "toml" | "toml_edit" | "toml_datetime" | "toml_write" | "toml_parser" | "serde_spanned" | "winnow" | "xxhash_rust" | "thiserror" | "goofi_codec" | "goofi_sdk" | "probe_sdk" => None,
        "goofi_core" => {
            if under(&["replay", "path", "record"]) || rest.starts_with("node::describe") {
                Some(Class::Files)
            } else if under(&["variables"]) {
                Some(Class::Environment)
            } else {
                None
            }
        }
        "goofi_supervisor" => {
            if under(&["timing"]) {
                Some(Class::Time)
            } else if under(&["sync", "ready"]) {
                None
            } else if under(&["child", "process"]) {
                Some(Class::Processes)
            } else if under(&["worker"]) {
                Some(Class::Threads)
            } else if under(&["layout", "session", "scope", "log"]) {
                Some(Class::Files)
            } else {
                Some(Class::Unknown)
            }
        }
        "std" => std_class(rest),
        _ => Some(Class::Unknown),
    }
}

/// std, by module. std's own layout (1.97) puts each system's code under `sys::<area>::<os>`,
/// so one prefix covers every target.
fn std_class(rest: &str) -> Option<Class> {
    let under = |prefixes: &[&str]| prefixes.iter().any(|p| rest == *p || rest.starts_with(&format!("{p}::")));
    if under(&["panicking::set_hook", "panicking::take_hook", "panicking::update_hook", "alloc::set_alloc_error_hook", "alloc::take_alloc_error_hook"]) {
        Some(Class::Hooks)
    } else if under(&["env::set_var", "env::remove_var", "env::_set_var", "env::_remove_var", "env::set_current_dir"]) || os_fn(rest, "sys::env", &["setenv", "unsetenv"]) || os_fn(rest, "sys::paths", &["chdir"]) {
        Some(Class::Global)
    } else if under(&["process::exit", "sys::exit", "sys::pal::unix::os::exit", "sys::pal::windows::os::exit"]) {
        Some(Class::Exit)
    } else if under(&["fs", "os::unix::fs", "os::linux::fs", "os::macos::fs", "os::windows::fs", "sys::fs"]) {
        Some(Class::Files)
    } else if under(&["net", "os::unix::net", "os::linux::net", "os::windows::net", "sys::net", "sys::pal::windows::winsock"]) {
        Some(Class::Network)
    } else if under(&["process::abort"]) {
        // `abort` ends the process as a stack overflow or a failed unwind does: what any node
        // can cause already. std's own thread code calls it when a thread cannot start.
        None
    } else if under(&["process", "os::unix::process", "os::linux::process", "os::windows::process", "sys::process"]) {
        Some(Class::Processes)
    } else if under(&["env", "sys::env", "sys::args", "sys::paths"]) {
        Some(Class::Environment)
    } else if under(&["time::SystemTime", "sys::time", "sys::pal::windows::time", "thread::functions::sleep", "thread::functions::sleep_until", "thread::sleep", "thread::sleep_until", "thread::sleep_ms"]) {
        Some(Class::Time)
    } else if under(&["time"]) {
        // `Instant` and `Duration`: the monotonic clock every node may read through `now`.
        None
    } else if under(&[
        "thread::current",
        "thread::id",
        "thread::local",
        "thread::functions::yield_now",
        "thread::functions::park",
        "thread::functions::park_timeout",
        "thread::functions::panicking",
        // r7/H: the number of processors this process may use (a count; it starts nothing).
        "thread::functions::available_parallelism",
        "thread::available_parallelism",
        "thread::thread",
        "thread::main_thread",
        "thread::Thread",
        "thread::ThreadId",
        "thread::LocalKey",
        "thread::AccessError",
    ]) {
        // The calling thread's own handle, id, park and thread-locals start nothing.
        None
    } else if under(&["thread", "sys::thread", "sys::pal::unix::stack_overflow", "sys::pal::windows::stack_overflow"]) {
        // The stack guard of a thread is a part of its start.
        Some(Class::Threads)
    } else if under(&["io::stdio", "sys::stdio"]) {
        Some(Class::Stdio)
    } else if under(&["os::windows::ffi", "os::unix::ffi", "os::wasi::ffi"]) {
        // r7/H: `OsStrExt`/`OsStringExt` (`encode_wide`, `from_wide`, `as_bytes`, `from_vec`): a
        // conversion of a string's bytes. It reaches nothing.
        None
    } else if under(&["os", "sys::fd", "sys::pal::unix::fd", "sys::pal::windows::handle", "sys::pipe", "sys::anonymous_pipe", "io::pipe", "sys::pal::unix::weak", "sys::pal::windows::c"]) {
        // The raw handles of the system: what a device crate passes to the C functions it calls.
        Some(Class::System)
    } else if under(&[
        "alloc", "any", "array", "ascii", "backtrace", "borrow", "boxed", "cell", "char", "clone", "cmp", "collections", "convert", "default", "error", "f32", "f64", "ffi", "fmt", "hash",
        "hint", "io", "iter", "marker", "mem", "num", "ops", "option", "panic", "panicking", "path", "pin", "prelude", "ptr", "rc", "result", "rt", "slice", "str", "string", "sync", "task",
        "vec", "random", "sys::sync", "sys::thread_local", "sys::random", "sys::alloc", "sys::pal::unix::futex", "sys::pal::unix::sync", "sys::futex", "sys::os_str", "sys::path", "sys::io",
        "sys::cmath", "sys::exit_guard", "sys::helpers", "sys::personality", "sys::backtrace", "sys::pal::windows::compat", "sys_common", "backtrace_rs",
    ]) {
        // `sys::pal::unix::sync` is the pthread mutex and condition variable under `std::sync` on
        // the systems with no futex (macOS).
        None
    } else if under(&["sys::IntoInner", "sys::AsInner", "sys::AsInnerMut", "sys::FromInner"]) {
        // std's own conversion traits: the class is that of the type they convert.
        None
    } else {
        Some(Class::Unknown)
    }
}

/// `rest` is `<area>::<os>::<function>` for one of `functions` (std's per-system modules).
fn os_fn(rest: &str, area: &str, functions: &[&str]) -> bool {
    rest.strip_prefix(area).and_then(|r| r.strip_prefix("::")).and_then(|r| r.split_once("::")).is_some_and(|(_, f)| functions.contains(&f))
}

/// A C name: one the loader binds from its fixed list ([`c_symbol`]), or a known name it never
/// binds. `None`: any other C name, which only the system grant binds.
fn c_name(name: &str, system: System) -> Option<Caps> {
    if let Some(needs) = c_symbol(name, system) {
        return Some(needs);
    }
    // Names that no node may name, with the system grant too: they change the protection of
    // memory (the loader's pages are writable or executable, never both), load a library by a
    // path the checked loader does not see, or reach the memory or threads of another process.
    const NEVER: &[&str] = &[
        "mprotect", "pkey_mprotect", "dlmopen", "VirtualAlloc", "VirtualAllocEx", "VirtualProtect", "VirtualProtectEx", "NtAllocateVirtualMemory", "NtProtectVirtualMemory", "ptrace",
        "process_vm_writev", "CreateRemoteThread", "CreateRemoteThreadEx", "WriteProcessMemory", "LoadPackagedLibrary", "LdrLoadDll",
    ];
    // The C forms of what std's `global` and `exit` classes hold: process-wide state that every
    // node and the host read, and the end of the whole process.
    const GLOBAL: &[&str] = &["setenv", "unsetenv", "putenv", "clearenv", "chdir", "fchdir", "SetEnvironmentVariableA", "SetEnvironmentVariableW", "SetCurrentDirectoryA", "SetCurrentDirectoryW"];
    const EXIT: &[&str] = &["exit", "_exit", "_Exit", "quick_exit", "ExitProcess"];
    if NEVER.contains(&name) {
        Some(Caps::of(Class::Forbidden))
    } else if GLOBAL.contains(&name) {
        Some(Caps::of(Class::Global))
    } else if EXIT.contains(&name) {
        Some(Caps::of(Class::Exit))
    } else {
        None
    }
}

/// The C names a node object may take from outside the runtime library, with the classes that
/// permit each. Empty classes: the names rustc and LLVM emit calls to for any code (memory, math,
/// unwinding, thread-local access, atomics), which reach no capability. `None`: not on the list.
/// A name with classes is bound only for an image whose grant holds one of them.
pub fn c_symbol(name: &str, system: System) -> Option<Caps> {
    // r8/K: a bounded name reaches only what its checked version answers (`bounded`).
    if pure_c(name, system) || crate::bounded::is_bounded(name, system) {
        return Some(Caps::NONE);
    }
    let table: &[(&str, &[Class])] = match system {
        System::Linux => LINUX,
        System::Windows => WINDOWS,
        System::Macos => MACOS,
    };
    table.iter().chain(C_CLASSED).find(|(n, _)| *n == name).map(|(_, classes)| classes.iter().fold(Caps::NONE, |a, c| a.with(*c)))
}

use Class::{Environment as E, Files as F, Network as N, Processes as P, Stdio as S, Time as T};

/// Linux (glibc): the C functions std's inline and generic code calls by name when a node uses
/// a capability. Each was seen in a control node's object (`nodes/caps/uses_*.rs`).
const LINUX: &[(&str, &[Class])] = &[
    // `OwnedFd::drop`, inlined into the node: the end of a file, a socket or a pipe.
    ("close", &[F, N, P]),
    // r8/K: the C names of file and descriptor access that a crate calls by name (getrandom's
    // fallback reads `/dev/urandom` through them; nix and libc users call them for any file).
    // Each reaches what std's own file, socket and pipe code reaches under the same class.
    ("open", &[F]),
    ("read", &[F, N, P]),
    ("poll", &[F, N]),
    // r8/K: is a descriptor a terminal: what a logger asks of the standard error (env_logger).
    ("isatty", &[S]),
    // The standard streams of glibc, as data: the `FILE` of each.
    ("stdin", &[S]),
    ("stdout", &[S]),
    ("stderr", &[S]),
];

/// Windows: the system functions std's inline code calls by name for a capability.
const WINDOWS: &[(&str, &[Class])] = &[
    // `Socket::drop`, inlined into the node: the end of a socket of Winsock.
    ("closesocket", &[N]),
    // r7/H: the wait of `std::thread::sleep`, which a crate calls by name (parking_lot_core's
    // spin back-off).
    ("Sleep", &[Class::Time]),
    // The C runtime of Windows (ucrtbase): the standard streams (`stderr` is a call), the one
    // export behind every `fprintf` of its headers, and its wall clock.
    ("__acrt_iob_func", &[S]),
    ("__stdio_common_vfprintf", &[S, F]),
    ("_time64", &[T]),
    ("_time32", &[T]),
];

/// macOS: the C functions std's inline code calls by name for a capability.
const MACOS: &[(&str, &[Class])] = &[
    // `OwnedFd::drop`, as on Linux; on x86-64 the libc of macOS names the same call
    // `close$NOCANCEL`.
    ("close", &[F, N, P]),
    ("close$NOCANCEL", &[F, N, P]),
    // r8/K: as on Linux.
    ("isatty", &[S]),
    // The standard streams of the libc of macOS, as data: the `FILE` of each.
    ("__stdinp", &[S]),
    ("__stdoutp", &[S]),
    ("__stderrp", &[S]),
];

/// The C library functions of every system that read a capability: the wall clock and the
/// processor clock, the environment, the standard streams. A `FILE` write reaches what its
/// stream is: a standard stream (the stream's own name above is `stdio`) or a file (`fopen` is a
/// `system` name), so it is permitted by either class.
const C_CLASSED: &[(&str, &[Class])] = &[
    ("time", &[T]),
    ("clock", &[T]),
    ("gettimeofday", &[T]),
    ("getenv", &[E]),
    ("secure_getenv", &[E]),
    ("fprintf", &[S, F]),
    ("vfprintf", &[S, F]),
    ("fputc", &[S, F]),
    ("putc", &[S, F]),
    ("fputs", &[S, F]),
    ("fwrite", &[S, F]),
    ("fflush", &[S, F]),
    ("printf", &[S]),
    ("vprintf", &[S]),
    ("puts", &[S]),
    ("putchar", &[S]),
    // The fortified forms (glibc, `_FORTIFY_SOURCE`, gcc's default on many distributions).
    ("__fprintf_chk", &[S, F]),
    ("__vfprintf_chk", &[S, F]),
    ("__printf_chk", &[S]),
    // A failed `assert`: the message on the standard error, then `abort` (as a panic or a stack
    // overflow ends the process, which any node can cause already).
    ("__assert_fail", &[S]),
    ("__assert_rtn", &[S]),
    ("_assert", &[S]),
    ("_wassert", &[S]),
];

// The names rustc and LLVM emit calls to for any code: memory, unwinding, thread-local access.
const EXACT: &[&str] = &[
    "memcpy", "memmove", "memset", "memcmp", "bcmp", "strlen", "_Unwind_Resume", "__tls_get_addr", "__emutls_get_address", "rust_eh_personality", "__rust_probestack",
    // compiler-rt builtins that LLVM calls by name
    "__powisf2", "__powidf2", "__divti3", "__modti3", "__udivti3", "__umodti3", "__muloti4", "__floattisf", "__floattidf", "__floatuntisf", "__floatuntidf", "__fixsfti", "__fixdfti",
    "__fixunssfti", "__fixunsdfti",
    // r7/H: the address of the calling thread's `errno` (glibc, macOS, the C runtime of
    // Windows): what a crate reads after any C call. It reaches nothing.
    "__errno_location", "__error", "_errno",
    // r7/H: random bytes of the system (macOS `getentropy`, `CCRandomGenerateBytes`; Windows
    // `ProcessPrng`): what `getrandom` calls for `rand` and `ahash`. They read and reach
    // nothing of the user's.
    "getentropy", "CCRandomGenerateBytes", "ProcessPrng",
];
// The C math library: every function LLVM lowers a float intrinsic to, with its `f` form.
const MATH: &[&str] = &[
    "acos", "acosh", "asin", "asinh", "atan", "atan2", "atanh", "cbrt", "ceil", "copysign", "cos", "cosh", "erf", "erfc", "exp", "exp10", "exp2", "expm1", "fabs", "fdim", "floor", "fma",
    "fmax", "fmin", "fmod", "frexp", "hypot", "ldexp", "lgamma", "log", "log10", "log1p", "log2", "modf", "nearbyint", "pow", "remainder", "rint", "round", "roundeven",
    "scalbn", "sin", "sincos", "sinh", "sqrt", "tan", "tanh", "tgamma", "trunc",
];
// r8/J: the reentrant gamma, which every target's std calls for `ln_gamma` (rustc 1.97 and
// 1.100.1, six targets). Its `f` form puts the `f` before the suffix, so it is not in `MATH`.
const GAMMA_R: &[&str] = &["lgamma_r", "lgammaf_r"];
// Windows: stack probe, C++ frame handler, the type_info vtable of a catch, and the system
// functions that std's inline and generic code calls for any code (the heap behind `Box` and
// `Vec`, the wait behind `Mutex`, a handle's close, the key of the GNU target's
// `thread_local!`). Safe Rust cannot name them; they arrive only through std.
const WINDOWS_PURE: &[&str] = &[
    "__chkstk", "___chkstk_ms", "__CxxFrameHandler3", "__CxxFrameHandler4", "??_7type_info@@6B@", "_fltused", "__C_specific_handler", "__gxx_personality_seh0", "_GCC_specific_handler",
    "HeapAlloc", "HeapFree", "HeapReAlloc", "GetProcessHeap", "GetLastError", "SetLastError", "CloseHandle", "WaitOnAddress", "WakeByAddressSingle", "WakeByAddressAll", "TlsGetValue",
    "TlsSetValue",
    // The names the C runtime of Windows gives to `hypot`.
    "_hypot", "_hypotf",
    // r8/K: the processor count and page size, as `sysconf` on Linux (num_cpus asks it).
    "GetSystemInfo",
];
// macOS: the stack probe, the math library's paired sine and cosine, `bzero`, and the
// pattern fill LLVM emits for a repeated 16-byte store.
// The pthread mutex and condition variable are `std::sync` on macOS (no futex): std's
// inline code calls them by name from the object of a crate that waits on a `Condvar`.
const MACOS_PURE: &[&str] = &[
    "__chkstk_darwin", "__sincos_stret", "__sincosf_stret", "bzero", "__bzero", "memset_pattern16", "__exp10", "__exp10f",
    "pthread_mutex_init", "pthread_mutex_lock", "pthread_mutex_trylock", "pthread_mutex_unlock", "pthread_mutex_destroy", "pthread_mutexattr_init", "pthread_mutexattr_settype",
    "pthread_mutexattr_destroy", "pthread_cond_init", "pthread_cond_wait", "pthread_cond_timedwait", "pthread_cond_signal", "pthread_cond_broadcast", "pthread_cond_destroy",
    // r8/K: the wait with a relative timeout that parking_lot_core 0.10 (parking_lot 0.13) calls.
    "pthread_cond_timedwait_relative_np",
];
// The C library functions that compute on memory the caller gives and reach nothing else:
// what the C code of a computation library (zstd, libsoxr) calls. The heap is the one the
// runtime's own allocator uses; `qsort` calls back into the image; the conversions read the
// process's locale, which no node may set (`setlocale` is a `system` name).
const C_PURE: &[&str] = &[
    "malloc", "calloc", "realloc", "free", "aligned_alloc", "posix_memalign", "qsort", "qsort_r", "bsearch", "div", "ldiv", "lldiv", "abs", "labs", "llabs", "strtol", "strtoul",
    "strtoll", "strtoull", "strtod", "strtof", "atoi", "atol", "atof", "strcmp", "strncmp", "strchr", "strrchr", "strstr", "strnlen", "memchr", "snprintf", "vsnprintf",
    "__stack_chk_fail", "__stack_chk_guard",
];
// Their spellings in each C library: errno, glibc's C23 conversions and fortified copies,
// the character tables; the C runtime of Windows (ucrtbase) prints into memory through one
// export.
// r8/K: `sysconf` answers a constant of the system (the page size, the number of processors:
// num_cpus and faer ask it, as std's `available_parallelism` does); glibc's `getrandom` gives
// random bytes, as `getentropy` on macOS.
const LINUX_C_PURE: &[&str] =
    &["sysconf", "getrandom", "__errno_location", "__snprintf_chk", "__vsnprintf_chk", "__isoc23_strtol", "__isoc23_strtoul", "__isoc23_strtoll", "__isoc23_strtoull", "__memcpy_chk", "__memset_chk", "__memmove_chk", "__ctype_b_loc", "__ctype_tolower_loc", "__ctype_toupper_loc"];
const MACOS_C_PURE: &[&str] = &["sysconf", "__error", "__memcpy_chk", "__memset_chk", "__memmove_chk"];
const WINDOWS_C_PURE: &[&str] = &["_errno", "__stdio_common_vsprintf"];

/// The C names any code may need: the loader's base list.
fn pure_c(name: &str, system: System) -> bool {
    let listed = match system {
        System::Windows => WINDOWS_PURE.contains(&name) || WINDOWS_C_PURE.contains(&name),
        System::Macos => MACOS_PURE.contains(&name) || MACOS_C_PURE.contains(&name),
        System::Linux => LINUX_C_PURE.contains(&name),
    };
    listed || C_PURE.contains(&name) || EXACT.contains(&name) || GAMMA_R.contains(&name) || MATH.contains(&name) || name.strip_suffix('f').is_some_and(|base| MATH.contains(&base)) || crate::outline_atomic(name)
}

// ---- r8/J begin: every name the loader allows has an address there, or a stated reason ----
/// Every C name the loader binds without the system grant for objects of `system` (the base
/// list, the math library with its `f` forms, the per-system lists, the C lists, the out-of-line
/// atomics and the class tables), with the classes that permit it. A dry link accepts each of
/// them; only a real bind shows whether the machine has an address for it (run 35: `__udivti3`
/// on Windows). `objhost names` asks the machine for each.
pub fn allowed_c_names(system: System) -> Vec<(String, Caps)> {
    let mut names: Vec<String> = EXACT.iter().chain(C_PURE).chain(GAMMA_R).map(|n| n.to_string()).collect();
    names.extend(MATH.iter().flat_map(|n| [n.to_string(), format!("{n}f")]));
    let own: &[&[&str]] = match system {
        System::Windows => &[WINDOWS_PURE, WINDOWS_C_PURE],
        System::Macos => &[MACOS_PURE, MACOS_C_PURE],
        System::Linux => &[LINUX_C_PURE],
    };
    names.extend(own.iter().flat_map(|l| l.iter()).map(|n| n.to_string()));
    for op in ["cas", "swp", "ldadd", "ldclr", "ldeor", "ldset"] {
        for size in ["1", "2", "4", "8", "16"] {
            for order in ["relax", "acq", "rel", "acq_rel"] {
                names.push(format!("__aarch64_{op}{size}_{order}"));
            }
        }
    }
    let table = match system {
        System::Linux => LINUX,
        System::Windows => WINDOWS,
        System::Macos => MACOS,
    };
    names.extend(table.iter().chain(C_CLASSED).map(|(n, _)| n.to_string()));
    // r8/K: the bounded names, which bind to goofi's checked versions.
    let bounded: &[&str] = match system {
        System::Linux => crate::bounded::LINUX,
        System::Windows => crate::bounded::WINDOWS,
        System::Macos => &[],
    };
    names.extend(bounded.iter().map(|n| n.to_string()));
    names.sort();
    names.dedup();
    names.into_iter().filter_map(|n| c_symbol(&n, system).map(|caps| (n, caps))).collect()
}

/// Why a name of [`allowed_c_names`] may have no address on this target: no compiler emits a
/// call to it for objects of this system and processor (the reason says why), so a node never
/// asks for it. A name with no address and no reason here is a hole: the gate lets a node ask
/// for it and the bind refuses (fix: the runtime lends it, or the list leaves it out).
pub fn absent(name: &str, system: System, arch: crate::Arch) -> Option<&'static str> {
    use crate::Arch::{Aarch64, X86_64};
    use System::{Linux, Macos, Windows};
    // The out-of-line atomics: LLVM emits them only for AArch64 Linux (`+outline-atomics`), and
    // `cas` alone in 16 bytes.
    if crate::outline_atomic(name) {
        return Some(match (system, arch) {
            (Linux, Aarch64) if name.contains("16_") && !name.starts_with("__aarch64_cas") => "LLVM's out-of-line atomics take 16 bytes for `cas` alone",
            (Linux, Aarch64) => return None,
            (_, X86_64) => "out-of-line atomics are an AArch64 form",
            (Macos, Aarch64) => "Apple's AArch64 targets have the atomic instructions (LSE) in their base: no out-of-line atomics",
            (Windows, Aarch64) => "rustc's aarch64-pc-windows-msvc target does not enable `outline-atomics`",
        });
    }
    const ALL: &[crate::Arch] = &[X86_64, Aarch64];
    // The systems, the processors, the names, and the reason.
    type Row = (&'static [System], &'static [crate::Arch], &'static [&'static str], &'static str);
    let table: &[Row] = &[
        // The spellings of one C library, which the objects of another system never name.
        (
            &[Windows, Macos],
            ALL,
            &["__errno_location", "__tls_get_addr", "__isoc23_strtol", "__assert_fail", "__printf_chk", "__fprintf_chk", "__vfprintf_chk", "secure_getenv"],
            "a name of glibc: the objects of this system do not name it",
        ),
        (&[Linux, Windows], ALL, &["__error", "CCRandomGenerateBytes", "__assert_rtn"], "a name of the C library of macOS: the objects of this system do not name it"),
        (&[Windows], ALL, &["getentropy"], "a name of the C libraries of macOS and Linux: the objects of this system do not name it"),
        (&[Linux, Macos], ALL, &["_errno", "ProcessPrng", "_assert", "_wassert"], "a name of the C runtime of Windows: the objects of this system do not name it"),
        (&[Linux, Windows, Macos], ALL, &["__rust_probestack"], "rustc probes the stack inline (rustc 1.97 and 1.100.1 name it for none of six targets)"),
        (&[Linux, Macos], ALL, &["__muloti4"], "LLVM multiplies 128-bit integers with overflow inline (rustc 1.97 and 1.100.1, zig 0.17.1), and no library of this system exports it"),
        (&[Linux], &[X86_64], &["__stack_chk_guard"], "the canary of x86-64 Linux is in the thread block (`%fs:0x28`): zig 0.17.1 names `__stack_chk_fail` alone"),
        // Windows: names of the GNU ABI, the C library of glibc and C23.
        (
            &[Windows],
            ALL,
            &["_GCC_specific_handler", "_Unwind_Resume", "__gxx_personality_seh0"],
            "rustc's MSVC targets unwind through `__CxxFrameHandler3`, and the C front compiles C, which names no unwinder",
        ),
        (&[Windows], &[Aarch64], &["___chkstk_ms"], "on AArch64 the stack probe of both ABIs is `__chkstk` (zig 0.17.1)"),
        (&[Windows], &[Aarch64], &["__CxxFrameHandler4"], "rustc's MSVC targets name `__CxxFrameHandler3`"),
        (&[Windows], &[X86_64], &["_fltused"], "MSVC objects name it, but no relocation does, and the loader binds only the names a loaded section uses"),
        (&[Windows], &[Aarch64], &["_fltused"], "rustc names it on x86 alone"),
        (
            &[Windows],
            ALL,
            &["__stack_chk_fail", "__stack_chk_guard"],
            "zig 0.17.1 names them only with `-fstack-protector`, which the C front does not pass; MSVC objects use `__security_cookie`",
        ),
        (&[Windows], ALL, &["bcmp"], "LLVM calls `bcmp` only where the C library is glibc or Darwin's"),
        (
            &[Windows],
            ALL,
            &["aligned_alloc", "posix_memalign", "qsort_r", "roundeven", "roundevenf"],
            "the C headers of Windows (MinGW-w64, zig 0.17.1) do not declare it, and rustc does not call it",
        ),
        (&[Windows, Macos], ALL, &["exp10", "exp10f"], "LLVM calls `exp10` only where the C library is glibc; Darwin spells it `__exp10`"),
        (
            &[Macos],
            ALL,
            &["sincos", "sincosf", "roundeven", "roundevenf"],
            "the C headers of macOS (zig 0.17.1) do not declare it; LLVM calls `__sincos_stret`, and rustc does not call `roundeven`",
        ),
    ];
    table.iter().find(|(s, a, n, _)| s.contains(&system) && a.contains(&arch) && n.contains(&name)).map(|t| t.3)
}
// ---- r8/J end ----

/// The undefined names of one node's objects, as the loader of their format will bind them, and
/// the system whose C names they use. No memory is mapped.
pub fn imports(objects: &[&[u8]]) -> Result<(System, Vec<String>), String> {
    let head = objects.first().map(|f| f.get(..4).unwrap_or(&[])).ok_or("no object")?;
    let owned = |names: &mut dyn Iterator<Item = &str>| names.map(str::to_string).collect::<Vec<_>>();
    if head == b"\x7fELF" {
        Ok((System::Linux, owned(&mut crate::elf::Plan::new(objects)?.asked())))
    } else if head == [0xcf, 0xfa, 0xed, 0xfe] {
        Ok((System::Macos, owned(&mut crate::macho::Plan::new(objects)?.undefined())))
    } else {
        Ok((System::Windows, owned(&mut crate::coff::Plan::new(objects)?.undefined())))
    }
}

/// r8/L: the reach graph of one node's objects with the path to every kept section and the
/// outside names each one asks (see `reach::Why`). It parses the objects again: a refusal and
/// `capscan --why` read it; a load that is not refused never builds it.
pub fn why(objects: &[&[u8]]) -> Result<crate::reach::Why, String> {
    let head = objects.first().map(|f| f.get(..4).unwrap_or(&[])).ok_or("no object")?;
    if head == b"\x7fELF" {
        crate::elf::why(objects)
    } else if head == [0xcf, 0xfa, 0xed, 0xfe] {
        crate::macho::why(objects)
    } else {
        crate::coff::why(objects)
    }
}

/// r8/L: why the objects ask for each class `grant` does not hold: for the first name the
/// refusal shows of each missing need of `report` (the objects' own), the shortest chain from an
/// entry of the node to it. One line, or empty when the objects cannot be read again.
pub fn because(objects: &[&[u8]], report: &Report, grant: Caps) -> String {
    let Ok(why) = why(objects) else { return String::new() };
    let mut readable_of: std::collections::HashMap<String, &str> = std::collections::HashMap::new();
    for bare in why.names() {
        readable_of.entry(readable(bare)).or_insert(bare);
    }
    let lines: Vec<String> = report
        .needs
        .values()
        .filter(|(c, _)| !grant.meets(*c))
        .filter_map(|(c, names)| {
            let first = names.first()?;
            let what = if c.iter().count() == 1 { c.to_string() } else { format!("one of {c}") };
            Some(match readable_of.get(first).and_then(|bare| why.chain(bare)) {
                Some(chain) => format!("why {what}: {}", chain.line()),
                None => format!("why {what}: no kept section names `{}`", crate::reach::short(first)),
            })
        })
        .collect();
    if lines.is_empty() {
        String::new()
    } else {
        format!(". {}", lines.join("; "))
    }
}

/// The linker-directive rule of every format (see `directives`): refuse an object that asks a
/// linker for a library or an option.
pub fn directives(objects: &[&[u8]]) -> Result<(), String> {
    crate::directives::check(objects)
}

/// What the objects of one node ask for, read before any memory is mapped: what a patch browser
/// shows before the user opens a patch, and what [`crate::load`] holds the node to.
pub fn inspect(objects: &[&[u8]]) -> Result<Report, String> {
    let (system, names) = imports(objects)?;
    Ok(Report::of(names.iter().map(String::as_str), system))
}

/// The build tag the runtime library declares (`goofi_rt_build_tag`), when it declares one.
#[cfg(any(target_os = "linux", windows, target_os = "macos"))]
pub fn runtime_tag(rt: &crate::Runtime) -> Option<String> {
    let f = rt.symbol("goofi_rt_build_tag")?;
    // SAFETY: the runtime's `goofi_rt_build_tag` is `extern "C" fn() -> *const c_char` and answers
    // a static NUL-terminated name.
    let name = unsafe { std::ffi::CStr::from_ptr(std::mem::transmute::<*const u8, extern "C" fn() -> *const std::ffi::c_char>(f)()) };
    Some(name.to_string_lossy().into_owned())
}

/// The object format of this system's loader, and the system whose C names it binds.
#[cfg(target_os = "linux")]
use crate::elf::Plan as Native;
#[cfg(windows)]
use crate::coff::Plan as Native;
#[cfg(target_os = "macos")]
use crate::macho::Plan as Native;
#[cfg(target_os = "linux")]
const HERE: System = System::Linux;
#[cfg(windows)]
const HERE: System = System::Windows;
#[cfg(target_os = "macos")]
const HERE: System = System::Macos;

/// Everything decided before memory is mapped: the linker directives, the build tag, and what
/// the objects ask for against `grant`. The answer is what the node asks for.
#[cfg(any(target_os = "linux", windows, target_os = "macos"))]
pub fn check(objects: &[&[u8]], rt: &crate::Runtime, grant: Caps) -> Result<Report, String> {
    planned(objects, rt, grant).map(|(_, report)| report)
}

/// r8/M: [`check`] on the plan that the link then uses, so a load parses its objects once. The
/// names classified are those the plan binds: what the image can reach is what the gate read.
/// A refusal's chains (`because`) parse `objects` again: the plan has dropped the sections and
/// relocations no entry reaches and rewritten the unwind tables, which the explanation reads.
#[cfg(any(target_os = "linux", windows, target_os = "macos"))]
fn check_plan(objects: &[&[u8]], plan: &Native, rt: &crate::Runtime, grant: Caps) -> Result<Report, String> {
    let report = Report::of(plan.asked(), HERE);
    crate::profile::lap("classify");
    match (runtime_tag(rt), &report.tag) {
        (Some(want), Some(have)) if want == *have => {}
        (Some(want), Some(have)) => return Err(format!("the object was compiled for the runtime build `{have}`; this runtime is `{want}`")),
        (Some(want), None) => return Err(format!("the object names no runtime build; this runtime is `{want}`")),
        (None, Some(have)) if rt.symbol(have).is_none() => return Err(format!("the object was compiled for the runtime build `{have}`, which this runtime does not export")),
        _ => {}
    }
    match report.refusal(grant) {
        // r8/L: the chains are read on a refusal only.
        Some(refusal) => Err(format!("{refusal}{}", because(objects, &report, grant))),
        None => Ok(report),
    }
}

/// The plan of `objects` and what they ask for, checked against `grant`: the directives first,
/// then one parse.
#[cfg(any(target_os = "linux", windows, target_os = "macos"))]
fn planned<'a>(objects: &[&'a [u8]], rt: &crate::Runtime, grant: Caps) -> Result<(Native<'a>, Report), String> {
    crate::directives::check(objects)?;
    crate::profile::lap("directives");
    let plan = Native::new(objects)?;
    let report = check_plan(objects, &plan, rt, grant)?;
    Ok((plan, report))
}

/// Link a node's objects into this process when `grant` holds every class they ask for. A
/// refusal comes before any memory is mapped. This is the call the host makes; the backends'
/// `Image::load` does no capability check.
#[cfg(any(target_os = "linux", windows, target_os = "macos"))]
pub fn load(objects: &[&[u8]], rt: &crate::Runtime, grant: Caps) -> Result<(crate::Image, Report), String> {
    load_with(objects, rt, grant, true)
}

/// [`load`], with the unwind tables left out when `unwind` is false (the broken variant of the
/// panic fixture).
#[cfg(any(target_os = "linux", windows, target_os = "macos"))]
pub fn load_with(objects: &[&[u8]], rt: &crate::Runtime, grant: Caps, unwind: bool) -> Result<(crate::Image, Report), String> {
    if grant.has(Class::System) {
        return Err("the system grant comes with the libraries a bundle names: `load_granted`".into());
    }
    let (plan, report) = planned(objects, rt, grant)?;
    Ok((crate::Image::load_plan(plan, rt, unwind, false, None)?, report))
}

/// [`load`] for a bundle whose grant holds `system`: its `system` names are bound from `libraries`
/// (the operating system's own, which the bundle names and the user granted) and from no other
/// place. Every other rule of `load` holds unchanged.
#[cfg(any(target_os = "linux", windows, target_os = "macos"))]
pub fn load_granted(objects: &[&[u8]], rt: &crate::Runtime, grant: Caps, libraries: &crate::Libraries) -> Result<(crate::Image, Report), String> {
    let (plan, report) = planned(objects, rt, grant)?;
    Ok((crate::Image::load_plan(plan, rt, true, false, Some(libraries))?, report))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grants() {
        assert_eq!(Caps::parse_grant("files,network").unwrap(), Caps::of(Class::Files).with(Class::Network));
        assert!(Caps::parse_grant("hooks").is_err());
        assert!(Caps::parse_grant("unknown").is_err());
        assert!(!Caps::grantable().has(Class::Exit));
        // `system` is granted only by name, never by `all`.
        assert!(!Caps::parse_grant("all").unwrap().has(Class::System));
        assert!(Caps::parse_grant("network,system").unwrap().has(Class::System));
    }

    /// r7/H: the C names harmless crates ask once only reached code counts (the table of the
    /// round 7 report): `errno`, the random bytes of the system, the wall clock of a timed wait,
    /// a sleep. `syscall`, a dynamic lookup and the raw files `getrandom` falls back to stay in
    /// their classes.
    #[test]
    fn names_harmless_crates_ask() {
        for (name, system) in [("__errno_location", System::Linux), ("__error", System::Macos), ("_errno", System::Windows), ("getentropy", System::Macos), ("CCRandomGenerateBytes", System::Macos), ("ProcessPrng", System::Windows)] {
            assert_eq!(classify(name, system), Caps::NONE, "{name}");
            assert!(!system_import(name, system), "{name}");
        }
        assert_eq!(classify("gettimeofday", System::Macos), Caps::of(Class::Time));
        assert_eq!(classify("Sleep", System::Windows), Caps::of(Class::Time));
        assert_eq!(rust_name("std::os::windows::ffi::<impl std::ffi::os_str::OsString as std::os::windows::ffi::OsStringExt>::from_wide"), Caps::NONE);
        assert_eq!(rust_name("std::thread::functions::available_parallelism"), Caps::NONE);
        // r8/K: `syscall` and the Windows lookups are bound to checked versions (`bounded`).
        assert_eq!(classify("syscall", System::Linux), Caps::NONE);
        assert_eq!(classify("GetProcAddress", System::Windows), Caps::NONE);
        assert_eq!(classify("GetModuleHandleA", System::Windows), Caps::NONE);
        assert_eq!(classify("syscall", System::Macos), Caps::of(Class::System));
        assert_eq!(classify("GetModuleHandleW", System::Windows), Caps::of(Class::System));
        assert_eq!(classify("dlsym", System::Linux), Caps::NONE);
        assert_eq!(classify("dlsym", System::Macos), Caps::of(Class::System));
        assert_eq!(classify("sysconf", System::Linux), Caps::NONE);
        assert_eq!(classify("isatty", System::Linux), Caps::of(Class::Stdio));
        assert_eq!(classify("open", System::Linux), Caps::of(Class::Files));
        assert_eq!(classify("poll", System::Linux), Caps::of(Class::Files).with(Class::Network));
        assert_eq!(classify("GetSystemInfo", System::Windows), Caps::NONE);
    }

    #[test]
    fn system_names() {
        // A device crate's C names: the system class, without and with an ELF version.
        assert_eq!(classify("udev_new", System::Linux), Caps::of(Class::System));
        assert_eq!(classify(undecorate("cfsetspeed@GLIBC_2.2.5", System::Linux), System::Linux), Caps::of(Class::System));
        assert_eq!(classify(undecorate("__imp_SetupDiGetClassDevsW", System::Windows), System::Windows), Caps::of(Class::System));
        assert!(system_import("snd_seq_open", System::Linux));
        assert!(system_import("_exit", System::Linux));
        // The base list stays what it was: no grant needed, not bound from the grant's libraries.
        assert!(!system_import("memcpy", System::Linux));
        assert_eq!(classify("closesocket", System::Windows), Caps::of(Class::Network));
        // Never with the system grant either: memory protection, another process, the process's
        // environment and its end.
        assert_eq!(classify("VirtualProtect", System::Windows), Caps::of(Class::Forbidden));
        assert_eq!(classify("setenv", System::Linux), Caps::of(Class::Global));
        assert_eq!(classify("ExitProcess", System::Windows), Caps::of(Class::Exit));
        // The loaders: system class, bound to goofi's checked versions.
        assert_eq!(classify("dlopen", System::Linux), Caps::of(Class::System));
        assert!(loader("LoadLibraryExW", System::Windows) && !loader("GetProcAddress", System::Windows));
        // A raw handle of std: what the system grant holds.
        assert_eq!(rust_name("<std::os::fd::owned::OwnedFd>::try_clone"), Caps::of(Class::System));
        let r = Report::of(["udev_new", "memcpy"], System::Linux);
        assert!(r.refusal(Caps::grantable()).unwrap().contains("system (udev_new)"));
        assert!(r.refusal(Caps::of(Class::System)).is_none());
    }

    #[test]
    fn decoration() {
        assert_eq!(undecorate("__imp_CloseHandle", System::Windows), "CloseHandle");
        assert_eq!(undecorate("_close", System::Macos), "close");
        assert_eq!(undecorate("_close", System::Linux), "_close");
    }

    #[test]
    fn c_names() {
        assert_eq!(classify("memcpy", System::Linux), Caps::NONE);
        assert_eq!(classify("close", System::Linux), Caps::of(Class::Files).with(Class::Network).with(Class::Processes));
        assert_eq!(classify("mprotect", System::Linux), Caps::of(Class::Forbidden));
        assert_eq!(classify("frobnicate", System::Macos), Caps::of(Class::System));
        assert_eq!(classify("_RNvCs1234_7unknown5thing", System::Linux), Caps::of(Class::Unknown));
    }

    #[test]
    fn c_library() {
        // The C code of a computation library: the heap, sorting and conversions reach nothing.
        for name in ["malloc", "free", "calloc", "realloc", "qsort_r", "div", "strtol"] {
            assert_eq!(classify(name, System::Linux), Caps::NONE, "{name}");
        }
        assert_eq!(classify("qsort", System::Windows), Caps::NONE);
        // The clocks, the environment and the standard streams have their classes on every system.
        assert_eq!(classify("time", System::Linux), Caps::of(Class::Time));
        assert_eq!(classify("_time64", System::Windows), Caps::of(Class::Time));
        assert_eq!(classify("getenv", System::Macos), Caps::of(Class::Environment));
        assert_eq!(classify("stderr", System::Linux), Caps::of(Class::Stdio));
        assert_eq!(classify("__stderrp", System::Macos), Caps::of(Class::Stdio));
        assert_eq!(classify("__acrt_iob_func", System::Windows), Caps::of(Class::Stdio));
        assert_eq!(classify("fwrite", System::Linux), Caps::of(Class::Stdio).with(Class::Files));
        // What reaches a capability the tables do not class stays `system`: files, sockets,
        // threads, devices, the locale.
        for name in ["fopen", "socket", "pthread_create", "ioctl", "mmap", "setlocale"] {
            assert_eq!(classify(name, System::Linux), Caps::of(Class::System), "{name}");
        }
        let r = Report::of(["malloc", "time", "getenv", "stderr", "fprintf"], System::Linux);
        assert!(r.refusal(Caps::of(Class::Time).with(Class::Environment).with(Class::Stdio)).is_none());
        assert!(r.refusal(Caps::of(Class::Time).with(Class::Stdio)).unwrap().contains("environment (getenv)"));
    }

    #[test]
    fn weak_hooks() {
        // An optional hook no list names binds to null; a known name keeps its class.
        assert!(null_weak("ZSTD_trace_compress_begin", System::Linux));
        assert!(!null_weak("malloc", System::Linux));
        assert!(!null_weak("mprotect", System::Linux));
        assert!(!null_weak("_RNvCs1234_7unknown5thing", System::Linux));
        assert!(!null_weak("probe_rt_tag_x", System::Linux));
    }

    #[test]
    fn locks() {
        // `std::sync::Mutex` where std has no futex: the pthread lock of macOS.
        assert_eq!(classify("_RNvMNtNtNtNtNtCsfiKLhsWjRsE_3std3sys3pal4unix4sync5mutexNtB2_5Mutex4lock", System::Macos), Caps::NONE);
        assert_eq!(rust_name("<std::sys::pal::unix::sync::mutex::Mutex as core::ops::drop::Drop>::drop"), Caps::NONE);
        // std's inline `Condvar::wait` and its drop, in the object of a crate that uses them.
        assert_eq!(classify("pthread_cond_wait", System::Macos), Caps::NONE);
        assert_eq!(classify("pthread_cond_timedwait_relative_np", System::Macos), Caps::NONE);
        assert_eq!(classify("pthread_cond_destroy", System::Macos), Caps::NONE);
        assert_eq!(classify("pthread_create", System::Macos), Caps::of(Class::System));
        assert_eq!(rust_name("<std::sys::pal::unix::stack_overflow::Handler as core::ops::drop::Drop>::drop"), Caps::of(Class::Threads));
        assert_eq!(rust_name("<std::process::Child as std::sys::IntoInner<std::sys::process::unix::unix::Process>>::into_inner"), Caps::of(Class::Processes));
        assert_eq!(rust_name("<std::sys::pal::windows::time::WaitableTimer as core::ops::drop::Drop>::drop"), Caps::of(Class::Time));
    }

    #[test]
    fn any_of() {
        let r = Report::of(["close"], System::Linux);
        assert_eq!(r.caps(), Caps::of(Class::Files));
        assert!(r.refusal(Caps::of(Class::Network)).is_none());
        assert!(r.refusal(Caps::of(Class::Time)).is_some());
    }

    /// r8/L: the refusal says why, on the three formats and the two processors: the chain from
    /// the entry to the name, and nothing for a name of a dropped section.
    #[test]
    fn refusal_says_why() {
        for t in ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu", "x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc", "x86_64-apple-darwin", "aarch64-apple-darwin"] {
            let bytes = crate::directives::fixture(&format!("reach-{t}.o"));
            let why = super::why(&[&bytes]).unwrap();
            let chain = why.chain("kept_import").unwrap_or_else(|| panic!("{t}: no chain"));
            assert_eq!(chain.root, crate::reach::Root::Entry, "{t}");
            assert_eq!(chain.line(), "probe_entry -> `kept_import`", "{t}");
            assert!(why.chain("dropped_import").is_none(), "{t}: a dropped section asks nothing");
            let report = inspect(&[&bytes]).unwrap();
            assert_eq!(because(&[&bytes], &report, Caps::NONE), ". why system: probe_entry -> `kept_import`", "{t}");
            assert_eq!(because(&[&bytes], &report, Caps::of(Class::System)), "", "{t}");
        }
    }
}
