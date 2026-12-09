//! The system grant: the libraries of the operating system that one bundle names, opened from
//! the system's own directories only, and goofi's checked versions of the functions that load a
//! library, bound in place of the system's own.
//!
//! A bundle that brings its own device code (a serial protocol, a Bluetooth LE peripheral, a MIDI
//! port) calls the system's libraries by name: libc, libudev and libasound on Linux; setupapi,
//! ws2_32 and the WinRT libraries on Windows; libSystem and the frameworks on macOS. Its objects
//! name those functions as undefined symbols, which the gate sorts into class `system`
//! (`caps::system_import`). The user grants the class for one bundle together with the list of
//! libraries it names; the loader then binds each such name from those libraries and from no
//! other place. Smart App Control judges what the system loader opens: here only files of the
//! system itself (Windows: `System32`, signed by Microsoft), never a file made on the machine.
//!
//! This is a consent check, not a sandbox: a node with the grant can do what any program of the
//! user can do, inside goofi's process.

use crate::System;

/// The directories a Linux library of the system may come from: the multiarch and the plain
/// library directories, never `LD_LIBRARY_PATH`, a run path or the working directory.
pub fn linux_dirs() -> &'static [&'static str] {
    if cfg!(target_arch = "aarch64") {
        &["/lib/aarch64-linux-gnu", "/usr/lib/aarch64-linux-gnu", "/lib64", "/usr/lib64", "/lib", "/usr/lib"]
    } else {
        &["/lib/x86_64-linux-gnu", "/usr/lib/x86_64-linux-gnu", "/lib64", "/usr/lib64", "/lib", "/usr/lib"]
    }
}

/// The places a macOS library of the system may come from: the system volume, which is
/// read-only and sealed (its files live in the dyld shared cache).
pub const MACOS_PREFIXES: &[&str] = &["/usr/lib/", "/System/Library/Frameworks/"];

// ---- r8/J begin: what binds is what the grant names ----
/// The one rule of the system grant on every system: a name binds from a library the grant
/// names, or from a library that one of them re-exports, and from nothing else. A library that a
/// granted library only depends on is not a re-export: the user did not see it in the list.
///
/// What a re-export is on each system:
/// - macOS: a dylib that a granted dylib names with `LC_REEXPORT_DYLIB` (libSystem re-exports
///   the dylibs of `/usr/lib/system`), and the dylibs those re-export in turn. `LC_LOAD_DYLIB`
///   (QuartzCore loads Metal) is a dependency, not a re-export. A name that a dylib re-exports
///   one by one from a dependency (an export-trie re-export) binds only when that dependency is
///   named or re-exported as a whole: stricter than the sentence, never wider.
/// - Windows: a forwarder in the export table of a granted DLL (kernel32's `HeapAlloc` is
///   ntdll's `RtlAllocateHeap`). `GetProcAddress` reads one DLL's export table and follows its
///   forwarders; it never searches the DLLs that DLL imports.
/// - Linux: ELF has no re-export a library of the system uses (a filter, `DT_FILTER` or
///   `DT_AUXILIARY`, is the nearest form; the loader does not follow it). So a name binds from a
///   granted file alone: `dlsym` on a handle searches the libraries it depends on, and the file
///   that `dladdr` names must be one the grant names.
///
/// This module reads the load commands of a Mach-O dylib: the bytes of its header, which every
/// loaded image has in memory (a library of the shared cache has no file to read). It builds on
/// every system, so a Linux test reads real headers.
pub mod dylib {
    const MH_MAGIC_64: u32 = 0xfeed_facf;
    /// The command that gives a dylib its install name.
    pub const LC_ID_DYLIB: u32 = 0xd;
    /// The command that names a dylib whose exports this dylib exports as its own.
    pub const LC_REEXPORT_DYLIB: u32 = 0x8000_001f;
    /// More than any dylib of the system has (libSystem: about 3 KiB): a header that says more
    /// is not read.
    const MAX_COMMANDS: usize = 1 << 20;

    /// What the rule reads of one dylib.
    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    pub struct Dylib {
        /// The install name (`LC_ID_DYLIB`), when the image has one.
        pub id: Option<String>,
        /// The install names of the dylibs it re-exports (`LC_REEXPORT_DYLIB`), in order.
        pub reexports: Vec<String>,
    }

    fn u32_at(b: &[u8], at: usize) -> Result<u32, String> {
        b.get(at..at + 4).map(|w| u32::from_le_bytes(w.try_into().unwrap())).ok_or_else(|| format!("the load commands are cut short at {at:#x}"))
    }

    /// How many bytes the header and the load commands take, from the first 32 bytes.
    pub fn commands_len(header: &[u8]) -> Result<usize, String> {
        if u32_at(header, 0)? != MH_MAGIC_64 {
            return Err("not a 64-bit Mach-O header".into());
        }
        let size = u32_at(header, 20)? as usize;
        if size > MAX_COMMANDS {
            return Err(format!("{size} bytes of load commands: more than any dylib of the system has"));
        }
        Ok(32 + size)
    }

    /// Read the install name and the re-exported dylibs from `bytes`: the header and its load
    /// commands ([`commands_len`] bytes, or more).
    pub fn read(bytes: &[u8]) -> Result<Dylib, String> {
        let end = commands_len(bytes)?;
        if bytes.len() < end {
            return Err(format!("the load commands are cut short: {} of {end} bytes", bytes.len()));
        }
        let count = u32_at(bytes, 16)? as usize;
        let mut out = Dylib::default();
        let mut at = 32;
        for _ in 0..count {
            let cmd = u32_at(bytes, at)?;
            let size = u32_at(bytes, at + 4)? as usize;
            if size < 8 || at + size > end {
                return Err(format!("a load command at {at:#x} of {size} bytes is outside the commands"));
            }
            if cmd == LC_ID_DYLIB || cmd == LC_REEXPORT_DYLIB {
                let name_at = u32_at(bytes, at + 8)? as usize;
                let text = bytes.get(at + name_at.max(24)..at + size).filter(|_| name_at >= 24).ok_or_else(|| format!("the dylib command at {at:#x} names a place outside it"))?;
                let len = text.iter().position(|b| *b == 0).ok_or_else(|| format!("the dylib name at {at:#x} has no end"))?;
                let name = std::str::from_utf8(&text[..len]).map_err(|e| format!("the dylib name at {at:#x}: {e}"))?.to_string();
                if cmd == LC_ID_DYLIB {
                    out.id = Some(name);
                } else {
                    out.reexports.push(name);
                }
            }
            at += size;
        }
        Ok(out)
    }

    /// Is `image` (an install name, or a name of dyld's image list) the library the grant names as
    /// `grant`: the same path, or for a framework `<dir>/F.framework/F` the same framework's
    /// `<dir>/F.framework/Versions/<version>/F`.
    pub fn same_library(grant: &str, image: &str) -> bool {
        if grant == image {
            return true;
        }
        let Some((dir, file)) = grant.rsplit_once('/') else { return false };
        if !dir.ends_with(&format!("/{file}.framework")) {
            return false;
        }
        image.strip_prefix(&format!("{dir}/Versions/")).and_then(|rest| rest.split_once('/')).is_some_and(|(version, f)| !version.is_empty() && !version.contains('/') && f == file)
    }

    /// The places of the system volume a re-exported dylib may come from: never a path of the
    /// user. (A public framework may re-export a private one: `/System/Library/PrivateFrameworks`.)
    fn of_system_volume(name: &str) -> bool {
        (name.starts_with("/usr/lib/") || name.starts_with("/System/Library/")) && !name.contains("/../")
    }

    /// One image a granted name may bind from: its index in the image list, its name, and the
    /// library of the grant it comes by (itself, or a granted library that re-exports it).
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Allowed {
        pub image: usize,
        pub name: String,
        pub by: String,
    }

    /// The index of the image of `images` (each: its name in dyld's list, its load commands) that
    /// is the library the grant names as `grant`.
    pub fn root(grant: &str, images: &[(String, Dylib)]) -> Option<usize> {
        images.iter().position(|(name, d)| same_library(grant, name) || d.id.as_deref().is_some_and(|id| same_library(grant, id)))
    }

    /// The images a granted name may bind from: each root (an index of `images` and the library
    /// of the grant it is), and every image that one of them re-exports, in turn. A re-export that
    /// is not loaded, or not on the system volume, adds nothing.
    pub fn closure(roots: &[(usize, String)], images: &[(String, Dylib)]) -> Vec<Allowed> {
        let mut out: Vec<Allowed> = Vec::new();
        let mut todo: Vec<(usize, String)> = roots.to_vec();
        while let Some((image, by)) = todo.pop() {
            if out.iter().any(|a| a.image == image) {
                continue;
            }
            let Some((name, d)) = images.get(image) else { continue };
            for re in &d.reexports {
                if !of_system_volume(re) {
                    continue;
                }
                if let Some(next) = images.iter().position(|(n, x)| n == re || x.id.as_deref() == Some(re.as_str())) {
                    todo.push((next, by.clone()));
                }
            }
            out.push(Allowed { image, name: d.id.clone().unwrap_or_else(|| name.clone()), by });
        }
        out
    }
}
// ---- r8/J end ----

// ---- r7/G begin: the checked loaders open only a library a grant names ----
/// The libraries the live grants name, each by its [`Libraries`](crate::Libraries) key (Linux: the
/// real path of the file; macOS: the full path as the grant writes it; Windows: the DLL's file
/// name in lower case), with the number of live `Libraries` values that name it. The user saw
/// this list when they granted `system`, so a library the node's own code opens by name at run
/// time (wgpu's `libvulkan.so.1`, `d3d12.dll`) must be on it, as the names the loader binds are.
/// A library that a library of the system opens for itself (the Vulkan loader's driver, the
/// D3D12 runtime's `d3d12core.dll`) goes through the system's own loader and is not counted.
static GRANTED: std::sync::Mutex<Vec<(String, usize)>> = std::sync::Mutex::new(Vec::new());

fn granted() -> std::sync::MutexGuard<'static, Vec<(String, usize)>> {
    GRANTED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Count `keys` as named by one more live grant.
pub(crate) fn grant(keys: &[String]) {
    let mut list = granted();
    for key in keys {
        match list.iter_mut().find(|(k, _)| k == key) {
            Some(entry) => entry.1 += 1,
            None => list.push((key.clone(), 1)),
        }
    }
}

/// Count `keys` as named by one live grant fewer.
pub(crate) fn revoke(keys: &[String]) {
    let mut list = granted();
    for key in keys {
        if let Some(entry) = list.iter_mut().find(|(k, _)| k == key) {
            entry.1 -= 1;
        }
    }
    list.retain(|(_, n)| *n > 0);
}

/// Does a live grant name the library of `key`.
pub(crate) fn is_granted(key: &str) -> bool {
    granted().iter().any(|(k, _)| k == key)
}

/// The libraries the live grants name, for a refusal's text.
pub(crate) fn granted_names() -> String {
    granted().iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(", ")
}
// ---- r7/G end ----

/// The libraries this process opened for a grant, by the name a grant gives each: the name the
/// system knows it by (a full path, a DLL's file name) and its handle. A library is opened and
/// checked once; a later grant that names it takes the handle from here. A grant still binds
/// from the libraries it names alone: the table answers for one name, never for a list.
static OPENED: std::sync::Mutex<Vec<(String, (String, usize))>> = std::sync::Mutex::new(Vec::new());

/// The library a grant names `name`: from the table, or opened and checked by `open` and kept
/// when that succeeds.
pub(crate) fn open_once(name: &str, open: impl FnOnce() -> Result<(String, usize), String>) -> Result<(String, usize), String> {
    let mut opened = OPENED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, library)) = opened.iter().find(|(n, _)| n == name) {
        return Ok(library.clone());
    }
    let library = open()?;
    opened.push((name.to_string(), library.clone()));
    Ok(library)
}

/// Is `name` written as the system grant takes a library on `system`: Linux a bare file name
/// (`libudev.so.1`), searched in [`linux_dirs`]; Windows a bare DLL name (`setupapi.dll`), loaded
/// from `System32`; macOS a full path under [`MACOS_PREFIXES`]. No form names a directory of the
/// user.
pub fn check_name(name: &str, system: System) -> Result<(), String> {
    let bad = |why: &str| Err(format!("`{name}`: {why}"));
    if name.is_empty() || name.contains('\0') {
        return bad("not a library name");
    }
    match system {
        System::Linux => {
            if name.contains('/') || name == "." || name == ".." {
                return bad("name a library by its file name alone; the loader searches the system's library directories");
            }
            if !(name.starts_with("lib") && name.contains(".so")) {
                return bad("not the file name of a shared library (`lib<name>.so.<version>`)");
            }
        }
        System::Windows => {
            if name.contains(['\\', '/', ':']) {
                return bad("name a DLL by its file name alone; the loader takes it from System32");
            }
            if !name.to_ascii_lowercase().ends_with(".dll") {
                return bad("not the file name of a DLL");
            }
        }
        System::Macos => {
            if !MACOS_PREFIXES.iter().any(|p| name.starts_with(p)) || name.contains("/../") || name.contains("//") || name.ends_with("/..") {
                return bad("not a library of the system volume (`/usr/lib/...` or `/System/Library/Frameworks/...`)");
            }
        }
    }
    Ok(())
}

// ---- r8/J begin ----
#[cfg(test)]
mod dylib_tests {
    use super::dylib::{closure, commands_len, read, root, same_library, Dylib, LC_ID_DYLIB, LC_REEXPORT_DYLIB};

    /// The header and load commands of a real dylib (`tests/dylib`, written by agent J's
    /// `mkfix.sh`: ld64.lld of the stable toolchain, and the libstd dylib of aarch64-apple-darwin).
    fn real(name: &str) -> Vec<u8> {
        let hex = std::fs::read_to_string(format!("{}/tests/dylib/{name}.hdr.hex", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let hex: String = hex.split_whitespace().collect();
        (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect()
    }

    /// A made-up 64-bit Mach-O header with dylib commands (`cmd`, name).
    fn made(cmds: &[(u32, &str)]) -> Vec<u8> {
        let mut body = Vec::new();
        for (cmd, name) in cmds {
            let size = (24 + name.len() + 1).div_ceil(8) * 8;
            for w in [*cmd, size as u32, 24, 0, 0, 0] {
                body.extend_from_slice(&w.to_le_bytes());
            }
            body.extend_from_slice(name.as_bytes());
            body.resize(body.len() + size - 24 - name.len(), 0);
        }
        let mut out = Vec::new();
        for w in [0xfeed_facf_u32, 0x0100_000c, 0, 6, cmds.len() as u32, body.len() as u32, 0, 0] {
            out.extend_from_slice(&w.to_le_bytes());
        }
        out.extend_from_slice(&body);
        out
    }

    const OUTER: &str = "/System/Library/Frameworks/JOuter.framework/Versions/A/JOuter";

    #[test]
    fn reads_real_headers() {
        let outer = read(&real("jouter")).unwrap();
        assert_eq!(outer, Dylib { id: Some(OUTER.into()), reexports: vec!["/usr/lib/system/libjinner.dylib".into()] });
        // libjdep is a plain dependency of JOuter (LC_LOAD_DYLIB): not a re-export.
        assert_eq!(read(&real("libjdep")).unwrap().id.as_deref(), Some("/usr/lib/libjdep.dylib"));
        let std = read(&real("libstd")).unwrap();
        assert!(std.id.as_deref().is_some_and(|id| id.starts_with("@rpath/libstd-")), "{std:?}");
        assert!(std.reexports.is_empty());
        assert_eq!(commands_len(&real("libstd")).unwrap(), real("libstd").len());
    }

    #[test]
    fn refuses_broken_headers() {
        let good = real("jouter");
        assert!(read(&good[..good.len() - 8]).is_err(), "a cut-short command list");
        assert!(read(&good[..16]).is_err());
        let mut elf = good.clone();
        elf[..4].copy_from_slice(b"\x7fELF");
        assert!(read(&elf).is_err());
        let mut big = made(&[(LC_REEXPORT_DYLIB, "/usr/lib/libx.dylib")]);
        big[36..40].copy_from_slice(&4096u32.to_le_bytes());
        assert!(read(&big).is_err(), "a command larger than the list");
        let mut off = made(&[(LC_REEXPORT_DYLIB, "/usr/lib/libx.dylib")]);
        off[40..44].copy_from_slice(&4000u32.to_le_bytes());
        assert!(read(&off).is_err(), "a name outside its command");
    }

    #[test]
    fn framework_paths() {
        assert!(same_library("/System/Library/Frameworks/Metal.framework/Metal", "/System/Library/Frameworks/Metal.framework/Versions/A/Metal"));
        assert!(same_library("/usr/lib/libSystem.B.dylib", "/usr/lib/libSystem.B.dylib"));
        assert!(!same_library("/System/Library/Frameworks/QuartzCore.framework/QuartzCore", "/System/Library/Frameworks/Metal.framework/Versions/A/Metal"));
        assert!(!same_library("/System/Library/Frameworks/Metal.framework/Metal", "/System/Library/Frameworks/Metal.framework/Versions/A/B/Metal"));
        assert!(!same_library("/System/Library/Frameworks/Metal.framework/Metal", "/System/Library/Frameworks/Metal.framework/Versions//Metal"));
        assert!(!same_library("/usr/lib/libSystem.B.dylib", "/usr/lib/libSystem.dylib"));
    }

    /// The rule: a granted dylib and what it re-exports, never what it only loads.
    #[test]
    fn binds_from_granted_and_reexported() {
        let images = vec![
            ("/usr/lib/libjdep.dylib".to_string(), read(&real("libjdep")).unwrap()),
            (OUTER.to_string(), read(&real("jouter")).unwrap()),
            ("/usr/lib/system/libjinner.dylib".to_string(), read(&real("libjinner")).unwrap()),
        ];
        let grant = "/System/Library/Frameworks/JOuter.framework/JOuter";
        let r = root(grant, &images).unwrap();
        assert_eq!(r, 1);
        let mut allowed: Vec<usize> = closure(&[(r, grant.into())], &images).iter().map(|a| a.image).collect();
        allowed.sort();
        assert_eq!(allowed, vec![1, 2], "JOuter and what it re-exports; not libjdep, which it only loads");
        assert!(closure(&[(r, grant.into())], &images).iter().all(|a| a.by == grant));
        // Naming the dependency lets its names bind.
        let both = closure(&[(r, grant.into()), (0, "/usr/lib/libjdep.dylib".into())], &images);
        assert_eq!(both.len(), 3);
        assert!(root("/System/Library/Frameworks/Metal.framework/Metal", &images).is_none());
    }

    /// A re-export of a path off the system volume adds nothing; re-exports are followed in turn.
    #[test]
    fn reexports_in_turn_and_on_the_system_volume() {
        let images = vec![
            ("/usr/lib/libSystem.B.dylib".to_string(), read(&made(&[(LC_ID_DYLIB, "/usr/lib/libSystem.B.dylib"), (LC_REEXPORT_DYLIB, "/usr/lib/system/libsystem_c.dylib"), (LC_REEXPORT_DYLIB, "/Users/me/libmine.dylib")])).unwrap()),
            ("/usr/lib/system/libsystem_c.dylib".to_string(), read(&made(&[(LC_ID_DYLIB, "/usr/lib/system/libsystem_c.dylib"), (LC_REEXPORT_DYLIB, "/usr/lib/system/libsystem_platform.dylib")])).unwrap()),
            ("/usr/lib/system/libsystem_platform.dylib".to_string(), read(&made(&[(LC_ID_DYLIB, "/usr/lib/system/libsystem_platform.dylib")])).unwrap()),
            ("/Users/me/libmine.dylib".to_string(), read(&made(&[(LC_ID_DYLIB, "/Users/me/libmine.dylib")])).unwrap()),
        ];
        let mut allowed: Vec<usize> = closure(&[(0, "/usr/lib/libSystem.B.dylib".into())], &images).iter().map(|a| a.image).collect();
        allowed.sort();
        assert_eq!(allowed, vec![0, 1, 2]);
    }
}
// ---- r8/J end ----
