//! Windows: the DLLs of the grant, from `System32` alone, and the checked `LoadLibrary` family.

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
pub(super) fn file_of(module: *mut c_void) -> String {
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
/// [`crate::system::check_name`].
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
    crate::system::check_name(&name, crate::System::Windows)?;
    Ok(name)
}

/// Load the DLL `name` from System32, by the rule of [`crate::system::check_name`].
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
    if !crate::system::is_granted(&bare.to_ascii_lowercase()) {
        return Err(format!("`{name}` is not one of the libraries the grant names ({})", crate::system::granted_names()));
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
            dlls.push(crate::system::open_once(name, || Ok((dll_name(name)?.to_ascii_lowercase(), load(name)? as usize)))?);
        }
        crate::system::grant(&dlls.iter().map(|d| d.0.clone()).collect::<Vec<_>>());
        // A symbol with a record keeps its entry, so that it binds by its records alone; the
        // records of a DLL the grant does not name bind nothing and are not kept.
        let mut map: HashMap<String, Vec<(String, Export)>> = HashMap::new();
        for i in imports {
            let records = match map.get_mut(&i.symbol) {
                Some(records) => records,
                None => map.entry(i.symbol.clone()).or_default(),
            };
            if let Some((dll, _)) = dlls.iter().find(|(d, _)| d.eq_ignore_ascii_case(&i.dll)) {
                records.push((dll.clone(), i.export.clone()));
            }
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
        crate::system::revoke(&self.dlls.iter().map(|d| d.0.clone()).collect::<Vec<_>>());
    }
}
