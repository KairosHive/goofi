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

/// The checked library loaders of Linux and macOS: `dlopen` opens only a library of the system,
/// by the rule of [`check_name`]; a refusal answers null, and `dlerror` then says why.
#[cfg(unix)]
pub mod checked {
    use std::cell::RefCell;
    use std::ffi::{c_char, c_int, c_void, CStr, CString};

    thread_local! {
        static REFUSAL: RefCell<(Option<CString>, Option<CString>)> = const { RefCell::new((None, None)) };
    }

    /// Where the system grant takes a library named at run time: the full path of a library of
    /// the system, or why not.
    pub fn resolve(name: &str) -> Result<String, String> {
        #[cfg(target_os = "macos")]
        {
            super::check_name(name, crate::System::Macos)?;
            Ok(name.to_string())
        }
        #[cfg(not(target_os = "macos"))]
        {
            if name.starts_with('/') {
                let path = std::path::Path::new(name);
                let file = path.file_name().and_then(|f| f.to_str()).ok_or_else(|| format!("`{name}`: not a library path"))?;
                let found = super::linux::find(file)?;
                let same = std::fs::canonicalize(path).map_err(|e| format!("`{name}`: {e}"))? == std::fs::canonicalize(&found).map_err(|e| format!("`{found}`: {e}"))?;
                return if same { Ok(found) } else { Err(format!("`{name}` is not in the system's library directories")) };
            }
            super::check_name(name, crate::System::Linux)?;
            super::linux::find(name)
        }
    }

    /// r7/G: the key of the library at the full path `full` in the list of granted libraries:
    /// Linux the real path (a link and its target are one library), macOS the path itself (the
    /// system's libraries live in the dyld shared cache, not as files).
    pub fn key(full: &str) -> String {
        #[cfg(target_os = "macos")]
        return full.to_string();
        #[cfg(not(target_os = "macos"))]
        std::fs::canonicalize(full).map_or_else(|_| full.to_string(), |p| p.to_string_lossy().into_owned())
    }

    /// The `dlopen` a node with the system grant calls.
    ///
    /// # Safety
    /// `path` is null or a NUL-terminated string, as for the system's `dlopen`.
    pub unsafe extern "C" fn dlopen(path: *const c_char, flags: c_int) -> *mut c_void {
        if path.is_null() {
            return libc::dlopen(path, flags);
        }
        let name = CStr::from_ptr(path).to_string_lossy().into_owned();
        // r7/G: a library of the system that a live grant names.
        let named = |full: String| if super::is_granted(&key(&full)) { Ok(full) } else { Err(format!("`{name}` is not one of the libraries the grant names ({})", super::granted_names())) };
        match resolve(&name).and_then(named).and_then(|full| CString::new(full).map_err(|e| e.to_string())) {
            Ok(full) => libc::dlopen(full.as_ptr(), flags),
            Err(why) => {
                let why = CString::new(format!("goofi: the system grant opens only a library of the system that the grant names: {why}")).unwrap_or_default();
                REFUSAL.with(|r| r.borrow_mut().0 = Some(why));
                std::ptr::null_mut()
            }
        }
    }

    /// The `dlerror` a node with the system grant calls: the checked `dlopen`'s refusal first.
    ///
    /// # Safety
    /// As for the system's `dlerror`.
    pub unsafe extern "C" fn dlerror() -> *mut c_char {
        let own = REFUSAL.with(|r| {
            let mut r = r.borrow_mut();
            r.1 = r.0.take();
            r.1.as_ref().map(|c| c.as_ptr() as *mut c_char)
        });
        own.unwrap_or_else(|| libc::dlerror())
    }

    /// The checked function to bind for the loader name `name`, if it is one.
    pub fn address(name: &str) -> Option<u64> {
        match name {
            "dlopen" => Some(dlopen as *const () as u64),
            "dlerror" => Some(dlerror as *const () as u64),
            _ => None,
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod linux {
    use std::os::unix::fs::MetadataExt;

    /// A file and a directory of the system: owned by root, writable by no one else.
    fn root_only(path: &std::path::Path) -> bool {
        std::fs::metadata(path).is_ok_and(|m| m.uid() == 0 && m.mode() & 0o022 == 0)
    }

    /// The full path of the library file `name` in the system's library directories.
    pub fn find(name: &str) -> Result<String, String> {
        for dir in super::linux_dirs() {
            let path = std::path::Path::new(dir).join(name);
            let Ok(real) = std::fs::canonicalize(&path) else { continue };
            let parent = real.parent().unwrap_or(std::path::Path::new("/"));
            let in_system = super::linux_dirs().iter().any(|d| std::fs::canonicalize(d).is_ok_and(|d| d == parent));
            if in_system && root_only(&real) && root_only(parent) {
                return Ok(path.to_string_lossy().into_owned());
            }
            return Err(format!("`{}` is not a file of the system (owned by root, in a library directory, writable by no one else)", path.display()));
        }
        Err(format!("`{name}` is in none of the system's library directories ({})", super::linux_dirs().join(", ")))
    }

    /// Is the file a symbol was found in one of the system's own.
    pub fn of_system(file: &str) -> bool {
        let path = std::path::Path::new(file);
        let Ok(real) = std::fs::canonicalize(path) else { return false };
        let parent = real.parent().unwrap_or(std::path::Path::new("/"));
        super::linux_dirs().iter().any(|d| std::fs::canonicalize(d).is_ok_and(|d| d == parent)) && root_only(&real)
    }
}

/// The libraries one bundle's grant names, opened, and the binding of its `system` names.
#[cfg(unix)]
pub mod os {
    use std::ffi::{c_void, CStr, CString};

    /// The handles of one grant's libraries. While the value lives, the checked `dlopen` opens
    /// these libraries (r7/G): keep it as long as the image it bound.
    pub struct Libraries {
        libs: Vec<(String, *mut c_void)>,
        keys: Vec<String>,
        /// r8/J, macOS: the images a name may bind from (the granted dylibs and those they
        /// re-export), each by the address of its Mach-O header.
        #[cfg(target_os = "macos")]
        allowed: Vec<(usize, super::dylib::Allowed)>,
        /// r8/M: the real path of each library, read once at `open` (a lookup read them again for
        /// every name it bound).
        #[cfg(not(target_os = "macos"))]
        real: Vec<std::path::PathBuf>,
    }

    impl Drop for Libraries {
        fn drop(&mut self) {
            super::revoke(&self.keys);
        }
    }

    // The handles are process-wide and never closed.
    unsafe impl Send for Libraries {}
    unsafe impl Sync for Libraries {}

    /// Where a lookup in a handle found a name: its address, the file `dladdr` names, and the
    /// base of that file's image.
    struct Found {
        addr: *mut c_void,
        file: String,
        base: *mut c_void,
    }

    impl Libraries {
        /// Open each library `names` lists, by the rule of [`super::check_name`]. An error names
        /// the first library that is not one of the system's.
        pub fn open(names: &[&str]) -> Result<Libraries, String> {
            let mut libs = Vec::new();
            for name in names {
                let full = super::checked::resolve(name)?;
                let c = CString::new(full.clone()).map_err(|e| e.to_string())?;
                // SAFETY: a plain dlopen of a library of the system; its symbols stay private.
                let handle = unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
                if handle.is_null() {
                    // SAFETY: dlerror answers the reason of the failed dlopen above.
                    let why = unsafe { CStr::from_ptr(libc::dlerror()) }.to_string_lossy().into_owned();
                    return Err(format!("`{name}`: {why}"));
                }
                libs.push((full, handle));
            }
            #[cfg(target_os = "macos")]
            let allowed = macos::allowed(&libs)?;
            let keys: Vec<String> = libs.iter().map(|(full, _)| super::checked::key(full)).collect();
            #[cfg(not(target_os = "macos"))]
            let real = libs.iter().filter_map(|(full, _)| std::fs::canonicalize(full).ok()).collect();
            super::grant(&keys);
            Ok(Libraries {
                libs,
                keys,
                #[cfg(target_os = "macos")]
                allowed,
                #[cfg(not(target_os = "macos"))]
                real,
            })
        }

        /// The libraries, by their full paths.
        pub fn names(&self) -> Vec<&str> {
            self.libs.iter().map(|l| l.0.as_str()).collect()
        }

        /// Each lookup of the C name `name` in a handle of the grant that answers, in the
        /// grant's order. A lookup in a handle also searches the libraries it depends on, so a
        /// place is not yet a place the name may bind from ([`Libraries::binds_from`]).
        fn places(&self, name: &str) -> Vec<Found> {
            let (bare, version) = name.split_once('@').map_or((name, None), |(b, v)| (b, Some(v.trim_start_matches('@'))));
            let (Ok(c), Ok(v)) = (CString::new(bare), version.map(CString::new).transpose()) else { return Vec::new() };
            let mut out = Vec::new();
            for (_, handle) in &self.libs {
                // SAFETY: a lookup in a handle this value opened; both names are NUL-terminated.
                let addr = unsafe {
                    match &v {
                        #[cfg(target_os = "linux")]
                        Some(v) => libc::dlvsym(*handle, c.as_ptr(), v.as_ptr()),
                        #[cfg(not(target_os = "linux"))]
                        Some(_) => std::ptr::null_mut(),
                        None => libc::dlsym(*handle, c.as_ptr()),
                    }
                };
                if addr.is_null() {
                    continue;
                }
                let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
                // SAFETY: dladdr fills `info` for an address of a loaded library.
                if unsafe { libc::dladdr(addr, &mut info) } == 0 || info.dli_fname.is_null() {
                    continue;
                }
                let file = unsafe { CStr::from_ptr(info.dli_fname) }.to_string_lossy().into_owned();
                out.push(Found { addr, file, base: info.dli_fbase });
            }
            out
        }

        /// The address of the C name `name` (decoration removed but an ELF version, `name@V`):
        /// goofi's checked loader for a loader name, else the first answer of a library of the
        /// grant that lies in a library the name may bind from (r8/J: a granted library, or one
        /// that a granted library re-exports).
        pub fn find(&self, name: &str) -> Option<u64> {
            if let Some(addr) = super::checked::address(name) {
                return Some(addr);
            }
            self.places(name).into_iter().find(|p| self.binds_from(p)).map(|p| p.addr as u64)
        }

        /// r8/J: why `name` does not bind: the text of a refusal, with the library where the
        /// system's loader found the name, when it found it.
        pub fn refusal(&self, name: &str) -> String {
            let head = format!("`{name}` is in none of the libraries the grant names ({})", self.names().join(", "));
            match self.places(name).into_iter().next() {
                #[cfg(target_os = "macos")]
                Some(p) => format!("{head}; dyld finds it in `{}`, which the grant does not name and no library of the grant re-exports", p.file),
                #[cfg(not(target_os = "macos"))]
                Some(p) => format!("{head}; it is in `{}`, which the grant does not name", p.file),
                None => head,
            }
        }

        /// r8/J: where `name` binds from and why, or why not: one line for `objhost binds`.
        pub fn explain(&self, name: &str) -> String {
            if super::checked::address(name).is_some() {
                return format!("`{name}` binds to goofi's checked loader");
            }
            match self.places(name).into_iter().find(|p| self.binds_from(p)) {
                Some(p) => format!("`{name}` binds from `{}`, {}", p.file, self.why(&p)),
                None => format!("REFUSED: {}", self.refusal(name)),
            }
        }

        /// How the library of `p` comes into the grant.
        #[cfg(target_os = "macos")]
        fn why(&self, p: &Found) -> String {
            match self.allowed.iter().find(|(base, _)| *base == p.base as usize) {
                Some((_, a)) if super::dylib::same_library(&a.by, &a.name) || a.by == a.name => format!("a library the grant names ({})", a.by),
                Some((_, a)) => format!("which `{}` re-exports", a.by),
                None => "an image of the grant".into(),
            }
        }

        #[cfg(not(target_os = "macos"))]
        fn why(&self, p: &Found) -> String {
            if vdso(p.base) {
                "the kernel's vDSO (glibc's `time` and `gettimeofday` resolve into it)".into()
            } else {
                "a library the grant names".into()
            }
        }

        /// May a name bind from the place `p`: on macOS when its image is a granted dylib or one
        /// they re-export; on Linux when its file is a library the grant names, of the system's
        /// directories (a lookup in `libm.so.6` answers for libc's `socket`), or the vDSO.
        #[cfg(target_os = "macos")]
        fn binds_from(&self, p: &Found) -> bool {
            self.allowed.iter().any(|(base, _)| *base == p.base as usize)
        }

        #[cfg(not(target_os = "macos"))]
        fn binds_from(&self, p: &Found) -> bool {
            if vdso(p.base) {
                return true;
            }
            let Ok(real) = std::fs::canonicalize(&p.file) else { return false };
            super::linux::of_system(&p.file) && self.real.contains(&real)
        }
    }

    /// Is `base` the image the kernel maps into every process (Linux: the vDSO; glibc's `time`
    /// and `gettimeofday` resolve into it). It is no file of the machine.
    #[cfg(target_os = "linux")]
    fn vdso(base: *mut c_void) -> bool {
        // SAFETY: getauxval reads the auxiliary vector of this process.
        let vdso = unsafe { libc::getauxval(libc::AT_SYSINFO_EHDR) } as usize;
        vdso != 0 && base as usize == vdso
    }

    #[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
    fn vdso(_base: *mut c_void) -> bool {
        false
    }

    /// r8/J: the images of this process that a granted name may bind from, read from dyld's
    /// image list and the load commands in each image's header.
    #[cfg(target_os = "macos")]
    mod macos {
        use super::super::dylib;
        use std::ffi::{c_char, c_void, CStr, CString};

        extern "C" {
            fn _dyld_image_count() -> u32;
            fn _dyld_get_image_header(index: u32) -> *const c_void;
            fn _dyld_get_image_name(index: u32) -> *const c_char;
        }

        /// Every loaded image: its header's address, its name in dyld's list, and what its load
        /// commands say. An image whose header cannot be read is left out (no name binds from it).
        fn images() -> Vec<(usize, String, dylib::Dylib)> {
            let mut out = Vec::new();
            // SAFETY: dyld's image list; an index past a concurrent removal answers null.
            let count = unsafe { _dyld_image_count() };
            for i in 0..count {
                let (header, name) = unsafe { (_dyld_get_image_header(i), _dyld_get_image_name(i)) };
                if header.is_null() || name.is_null() {
                    continue;
                }
                // SAFETY: a loaded image's Mach-O header is mapped and readable: first the
                // 32-byte header, then the load commands its size field names.
                let first = unsafe { std::slice::from_raw_parts(header.cast::<u8>(), 32) };
                let Ok(len) = dylib::commands_len(first) else { continue };
                let all = unsafe { std::slice::from_raw_parts(header.cast::<u8>(), len) };
                let Ok(d) = dylib::read(all) else { continue };
                out.push((header as usize, unsafe { CStr::from_ptr(name) }.to_string_lossy().into_owned(), d));
            }
            out
        }

        /// The image dyld opened for `handle`: the one whose name is the granted path, else the
        /// one whose own `dlopen` answers the same handle.
        fn root(grant: &str, handle: *mut c_void, list: &[(String, dylib::Dylib)]) -> Option<usize> {
            dylib::root(grant, list).or_else(|| {
                list.iter().position(|(name, _)| {
                    let Ok(c) = CString::new(name.as_str()) else { return false };
                    // SAFETY: RTLD_NOLOAD opens nothing new; an image of the list is loaded.
                    let h = unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_NOLOAD | libc::RTLD_NOW | libc::RTLD_LOCAL) };
                    !h.is_null() && h == handle
                })
            })
        }

        /// The images of the granted dylibs `libs` (path, handle) and of every dylib they
        /// re-export, by header address. A granted dylib that is not in dyld's list is an error.
        pub fn allowed(libs: &[(String, *mut c_void)]) -> Result<Vec<(usize, dylib::Allowed)>, String> {
            let all = images();
            let list: Vec<(String, dylib::Dylib)> = all.iter().map(|(_, n, d)| (n.clone(), d.clone())).collect();
            let mut roots = Vec::new();
            for (path, handle) in libs {
                let i = root(path, *handle, &list).ok_or_else(|| format!("`{path}`: opened, but no image of dyld's list is this library"))?;
                roots.push((i, path.clone()));
            }
            Ok(dylib::closure(&roots, &list).into_iter().map(|a| (all[a.image].0, a)).collect())
        }
    }
}

/// Windows: the DLLs of the grant, from `System32` alone, and the checked `LoadLibrary` family.
#[cfg(windows)]
pub mod os {
    use crate::archive::{Export, Import};
    use std::collections::HashMap;
    use std::ffi::{c_void, CStr, CString};

    const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x800;
    const ERROR_ACCESS_DENIED: u32 = 5;

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
        fn GetModuleFileNameW(module: *mut c_void, name: *mut u16, len: u32) -> u32;
        fn GetSystemDirectoryW(name: *mut u16, len: u32) -> u32;
        fn GetModuleHandleExW(flags: u32, name: *const u16, module: *mut *mut c_void) -> i32;
        fn SetLastError(code: u32);
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    fn system_dir() -> String {
        let mut buf = [0u16; 512];
        // SAFETY: the buffer and its length.
        let n = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
        String::from_utf16_lossy(&buf[..n.min(buf.len())])
    }

    /// The full path of the file of a loaded module.
    fn file_of(module: *mut c_void) -> String {
        let mut buf = [0u16; 1024];
        // SAFETY: the buffer and its length.
        let n = unsafe { GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) } as usize;
        String::from_utf16_lossy(&buf[..n.min(buf.len())])
    }

    /// Is `file` directly in `System32`.
    fn of_system(file: &str) -> bool {
        let dir = system_dir().to_ascii_lowercase();
        let file = file.to_ascii_lowercase();
        file.strip_prefix(&dir).and_then(|r| r.strip_prefix('\\')).is_some_and(|rest| !rest.is_empty() && !rest.contains('\\'))
    }

    /// The bare DLL file name of `name` (a name, or a path in System32), by the rule of
    /// [`super::check_name`].
    fn dll_name(name: &str) -> Result<String, String> {
        let name = if name.contains(['\\', '/']) {
            if !of_system(name) {
                return Err(format!("`{name}` is not a file of System32"));
            }
            name.rsplit(['\\', '/']).next().unwrap_or(name).to_string()
        } else {
            name.to_string()
        };
        let name = if name.to_ascii_lowercase().ends_with(".dll") { name } else { format!("{name}.dll") };
        super::check_name(&name, crate::System::Windows)?;
        Ok(name)
    }

    /// Load the DLL `name` from System32, by the rule of [`super::check_name`].
    fn load(name: &str) -> Result<*mut c_void, String> {
        let name = dll_name(name)?;
        let w = wide(&name);
        // SAFETY: a NUL-terminated name, searched in System32 alone.
        let module = unsafe { LoadLibraryExW(w.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        if module.is_null() {
            return Err(format!("`{name}` is not in System32 ({})", std::io::Error::last_os_error()));
        }
        let file = file_of(module);
        if !of_system(&file) {
            return Err(format!("`{name}` was loaded from `{file}`, which is not System32"));
        }
        Ok(module)
    }

    /// r7/G: load the DLL `name` from System32 when a live grant names it.
    fn load_named(name: &str) -> Result<*mut c_void, String> {
        let bare = dll_name(name)?;
        if !super::is_granted(&bare.to_ascii_lowercase()) {
            return Err(format!("`{name}` is not one of the libraries the grant names ({})", super::granted_names()));
        }
        load(&bare)
    }

    /// The `LoadLibraryExW` a node with the system grant calls: a DLL of System32 alone; a
    /// refusal answers null with error 5.
    ///
    /// # Safety
    /// `name` is a NUL-terminated wide string, as for the system's function.
    pub unsafe extern "system" fn load_library_ex_w(name: *const u16, _file: *mut c_void, _flags: u32) -> *mut c_void {
        let mut len = 0;
        while *name.add(len) != 0 {
            len += 1;
        }
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(name, len));
        load_named(&text).unwrap_or_else(|_| {
            SetLastError(ERROR_ACCESS_DENIED);
            std::ptr::null_mut()
        })
    }

    /// # Safety
    /// As [`load_library_ex_w`].
    pub unsafe extern "system" fn load_library_w(name: *const u16) -> *mut c_void {
        load_library_ex_w(name, std::ptr::null_mut(), 0)
    }

    /// # Safety
    /// `name` is a NUL-terminated string of the system's code page (ASCII names only here).
    pub unsafe extern "system" fn load_library_ex_a(name: *const u8, _file: *mut c_void, _flags: u32) -> *mut c_void {
        let text = CStr::from_ptr(name.cast()).to_string_lossy().into_owned();
        load_named(&text).unwrap_or_else(|_| {
            SetLastError(ERROR_ACCESS_DENIED);
            std::ptr::null_mut()
        })
    }

    /// # Safety
    /// As [`load_library_ex_a`].
    pub unsafe extern "system" fn load_library_a(name: *const u8) -> *mut c_void {
        load_library_ex_a(name, std::ptr::null_mut(), 0)
    }

    /// The DLLs of one bundle's grant, and the import records its archives hold.
    /// While the value lives, the checked `LoadLibrary*` load these DLLs (r7/G): keep it as long
    /// as the image it bound.
    pub struct Libraries {
        dlls: Vec<(String, usize)>,
        /// A symbol of the import records: the DLL (lower case) and the export of each record
        /// that holds it, in archive order. Two crates can name two DLLs for one symbol
        /// (`CoIncrementMTAUsage`: `combase.dll` in windows-core, `ole32.dll` in the import
        /// library of windows-targets 0.52).
        imports: HashMap<String, Vec<(String, Export)>>,
    }

    impl Libraries {
        /// Load each DLL `names` lists from System32, and keep the import records of the
        /// bundle's archives (`imports`). A record whose DLL the grant does not name binds
        /// nothing: an object that imports a symbol with no other record is refused by name at
        /// the link. (An
        /// archive of `windows-sys` holds a record for every function of its features, used or
        /// not, so the records alone are no list of what the node calls.)
        pub fn open(names: &[&str], imports: &[Import]) -> Result<Libraries, String> {
            let mut dlls = Vec::new();
            for name in names {
                dlls.push((dll_name(name)?.to_ascii_lowercase(), load(name)? as usize));
            }
            super::grant(&dlls.iter().map(|d| d.0.clone()).collect::<Vec<_>>());
            let mut map: HashMap<String, Vec<(String, Export)>> = HashMap::new();
            for i in imports {
                map.entry(i.symbol.clone()).or_default().push((i.dll.to_ascii_lowercase(), i.export.clone()));
            }
            Ok(Libraries { dlls, imports: map })
        }

        pub fn names(&self) -> Vec<&str> {
            self.dlls.iter().map(|d| d.0.as_str()).collect()
        }

        /// The address of the C name `name` (`__imp_` removed): goofi's checked loader for a
        /// loader name; the DLL and export of its first import record whose DLL the grant
        /// names, when an archive holds a record; else the first DLL of the grant that exports it.
        pub fn find(&self, name: &str) -> Option<u64> {
            let checked = match name {
                "LoadLibraryExW" => Some(load_library_ex_w as *const () as u64),
                "LoadLibraryW" => Some(load_library_w as *const () as u64),
                "LoadLibraryExA" => Some(load_library_ex_a as *const () as u64),
                "LoadLibraryA" => Some(load_library_a as *const () as u64),
                _ => None,
            };
            if checked.is_some() {
                return checked;
            }
            let lookup = |module: usize, export: &Export| -> Option<u64> {
                // SAFETY: a loaded module; a NUL-terminated name, or an ordinal in the low word
                // of the name pointer as GetProcAddress takes it.
                let addr = unsafe {
                    match export {
                        Export::Name(n) => {
                            let c = CString::new(n.as_str()).ok()?;
                            GetProcAddress(module as *mut c_void, c.as_ptr().cast())
                        }
                        Export::Ordinal(o) => GetProcAddress(module as *mut c_void, *o as usize as *const u8),
                    }
                };
                (!addr.is_null()).then_some(addr as u64)
            };
            let addr = match self.imports.get(name) {
                Some(records) => records.iter().find_map(|(dll, export)| lookup(self.dlls.iter().find(|(d, _)| d == dll)?.1, export))?,
                None => self.dlls.iter().find_map(|(_, m)| lookup(*m, &Export::Name(name.to_string())))?,
            };
            // A forwarded export may live in another DLL: it must be one of System32 too.
            let mut module = std::ptr::null_mut();
            // SAFETY: GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS (4) | UNCHANGED_REFCOUNT (2).
            let found = unsafe { GetModuleHandleExW(6, addr as *const u16, &mut module) } != 0;
            (found && of_system(&file_of(module))).then_some(addr)
        }

        /// r8/J: why `name` does not bind: the text of a refusal.
        pub fn refusal(&self, name: &str) -> String {
            format!("`{name}` is in none of the libraries the grant names ({})", self.names().join(", "))
        }

        /// r8/J: where `name` binds from and why, or why not: one line for `objhost binds`. A
        /// DLL the grant does not name answers only through a forwarder of a granted DLL's
        /// export table: `GetProcAddress` reads that table alone, never the DLLs it imports.
        pub fn explain(&self, name: &str) -> String {
            if name.starts_with("LoadLibrary") && self.find(name).is_some_and(|a| a == load_library_ex_w as *const () as u64 || a == load_library_w as *const () as u64 || a == load_library_ex_a as *const () as u64 || a == load_library_a as *const () as u64) {
                return format!("`{name}` binds to goofi's checked loader");
            }
            let Some(addr) = self.find(name) else { return format!("REFUSED: {}", self.refusal(name)) };
            let mut module = std::ptr::null_mut();
            // SAFETY: as in `find`: the module that holds a bound address.
            if unsafe { GetModuleHandleExW(6, addr as *const u16, &mut module) } == 0 {
                return format!("REFUSED: `{name}` is in no module of this process");
            }
            let file = file_of(module);
            let dll = file.rsplit('\\').next().unwrap_or(&file).to_ascii_lowercase();
            if self.dlls.iter().any(|(d, _)| *d == dll) {
                format!("`{name}` binds from `{file}`, a library the grant names")
            } else {
                format!("`{name}` binds from `{file}`, by a forwarder in the export table of a library the grant names")
            }
        }
    }

    impl Drop for Libraries {
        fn drop(&mut self) {
            super::revoke(&self.dlls.iter().map(|d| d.0.clone()).collect::<Vec<_>>());
        }
    }
}

// ---- r7/G begin ----
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::ffi::CStr;

    fn open(name: &CStr) -> Result<(), String> {
        // SAFETY: the checked loader with a NUL-terminated name; the handle is never closed.
        unsafe {
            if super::checked::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL).is_null() {
                Err(CStr::from_ptr(super::checked::dlerror()).to_string_lossy().into_owned())
            } else {
                Ok(())
            }
        }
    }

    /// The checked `dlopen` opens a library of the system only while a live grant names it.
    #[test]
    fn dlopen_takes_the_grant_list() {
        let libc_only = super::os::Libraries::open(&["libc.so.6"]).expect("libc");
        let refused = open(c"libm.so.6").expect_err("libm is not on the list");
        assert!(refused.contains("not one of the libraries the grant names"), "{refused}");
        let with_libm = super::os::Libraries::open(&["libm.so.6"]).expect("libm");
        assert_eq!(open(c"libm.so.6"), Ok(()));
        drop(with_libm);
        assert!(open(c"libm.so.6").is_err(), "a dropped grant still opens libm");
        assert_eq!(open(c"libc.so.6"), Ok(()));
        drop(libc_only);
    }
}
// ---- r7/G end ----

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
