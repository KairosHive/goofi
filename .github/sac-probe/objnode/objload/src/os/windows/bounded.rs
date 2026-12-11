//! Windows: the checked `GetModuleHandleA` and `GetProcAddress`.

use std::ffi::{c_void, CStr, CString};

const ERROR_ACCESS_DENIED: u32 = 5;

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleA(name: *const u8) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    fn SetLastError(code: u32);
}

fn refused(what: String) -> *mut c_void {
    let modules: Vec<String> = crate::bounded::MODULES.iter().map(|(m, names)| format!("{m} ({})", names.join(", "))).collect();
    super::tally::refuse(format!(
        "the checked module lookup of a node without the system grant answers {} alone; it refused {what} (grant `system` to this node to allow it)",
        modules.join("; ")
    ));
    // SAFETY: sets this thread's last error.
    unsafe { SetLastError(ERROR_ACCESS_DENIED) };
    std::ptr::null_mut()
}

/// The `GetModuleHandleA` a node without the system grant calls: a module of
/// [`crate::bounded::MODULES`], by its name in any case. A refusal answers null with error 5.
///
/// # Safety
/// `name` is null or a NUL-terminated string, as for the system's function.
pub unsafe extern "system" fn get_module_handle_a(name: *const u8) -> *mut c_void {
    if name.is_null() {
        return refused("the module of the program (a null name)".into());
    }
    let text = CStr::from_ptr(name.cast()).to_string_lossy();
    match crate::bounded::MODULES.iter().any(|(m, _)| m.eq_ignore_ascii_case(&text)) {
        true => GetModuleHandleA(name),
        false => refused(format!("the module `{text}`")),
    }
}

/// The `GetProcAddress` a node without the system grant calls: an export of
/// [`crate::bounded::MODULES`] by name, from the handle the checked `GetModuleHandleA` answers for its
/// module. A refusal answers null with error 5.
///
/// # Safety
/// `name` is a NUL-terminated string or an ordinal in its low word, as for the system's
/// function.
pub unsafe extern "system" fn get_proc_address(module: *mut c_void, name: *const u8) -> *mut c_void {
    if (name as usize) >> 16 == 0 {
        return refused(format!("the export with the ordinal {} (by name only)", name as usize));
    }
    let text = CStr::from_ptr(name.cast()).to_string_lossy();
    for (m, names) in crate::bounded::MODULES {
        let Ok(c) = CString::new(*m) else { continue };
        let handle = GetModuleHandleA(c.as_ptr().cast());
        if !handle.is_null() && handle == module && names.contains(&&*text) {
            return GetProcAddress(module, name);
        }
    }
    // The module by its file name: an address differs from one process to the next.
    let file = super::libraries::file_of(module);
    let file = file.rsplit(['\\', '/']).next().filter(|f| !f.is_empty()).map_or("a module that is not loaded".to_string(), |f| format!("`{}`", f.to_ascii_lowercase()));
    refused(format!("the export `{text}` of the module {file}"))
}

/// The address of goofi's checked version of the bounded name `name`.
pub(crate) fn checked(name: &str) -> Option<u64> {
    match name {
        "GetModuleHandleA" => Some(get_module_handle_a as *const () as u64),
        "GetProcAddress" => Some(get_proc_address as *const () as u64),
        _ => None,
    }
}
