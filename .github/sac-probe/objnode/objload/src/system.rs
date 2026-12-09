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
    }

    impl Drop for Libraries {
        fn drop(&mut self) {
            super::revoke(&self.keys);
        }
    }

    // The handles are process-wide and never closed.
    unsafe impl Send for Libraries {}
    unsafe impl Sync for Libraries {}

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
            let keys: Vec<String> = libs.iter().map(|(full, _)| super::checked::key(full)).collect();
            super::grant(&keys);
            Ok(Libraries { libs, keys })
        }

        /// The libraries, by their full paths.
        pub fn names(&self) -> Vec<&str> {
            self.libs.iter().map(|l| l.0.as_str()).collect()
        }

        /// The address of the C name `name` (decoration removed but an ELF version, `name@V`):
        /// goofi's checked loader for a loader name, else the first library of the grant that has
        /// it, when the file it lives in is one of the system's.
        pub fn find(&self, name: &str) -> Option<u64> {
            if let Some(addr) = super::checked::address(name) {
                return Some(addr);
            }
            let (bare, version) = name.split_once('@').map_or((name, None), |(b, v)| (b, Some(v.trim_start_matches('@'))));
            let c = CString::new(bare).ok()?;
            let v = version.map(CString::new).transpose().ok()?;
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
                    return None;
                }
                let file = unsafe { CStr::from_ptr(info.dli_fname) }.to_string_lossy();
                return (self.granted_file(&file) || vdso(info.dli_fbase)).then_some(addr as u64);
            }
            None
        }
    }

    impl Libraries {
        /// Is `file` (where `dladdr` found a symbol) one of the grant's libraries. A lookup in a
        /// handle also searches the libraries it depends on (`libm.so.6` answers for libc's
        /// `socket`), so on Linux the file must be a library the grant names itself. On macOS a
        /// framework re-exports its sublibraries (`libSystem` those of `/usr/lib/system`): the
        /// file must be a library of the system volume.
        fn granted_file(&self, file: &str) -> bool {
            if cfg!(target_os = "macos") {
                return of_system(file);
            }
            let Ok(real) = std::fs::canonicalize(file) else { return false };
            of_system(file) && self.libs.iter().any(|(path, _)| std::fs::canonicalize(path).is_ok_and(|p| p == real))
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

    #[cfg(not(target_os = "linux"))]
    fn vdso(_base: *mut c_void) -> bool {
        false
    }

    #[cfg(target_os = "macos")]
    fn of_system(file: &str) -> bool {
        super::MACOS_PREFIXES.iter().any(|p| file.starts_with(p)) && !file.contains("/../")
    }

    #[cfg(not(target_os = "macos"))]
    fn of_system(file: &str) -> bool {
        super::linux::of_system(file)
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
