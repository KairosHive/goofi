//! Windows: the checked `GetModuleHandleA` and `GetProcAddress`.

use std::ffi::{c_void, CStr, CString};

const ERROR_ACCESS_DENIED: u32 = 5;

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleA(name: *const u8) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    fn GetModuleFileNameW(module: *mut c_void, name: *mut u16, size: u32) -> u32;
    fn SetLastError(code: u32);
}

/// The modules the checked `GetModuleHandleA` answers, and the exports the checked
/// `GetProcAddress` answers in each. `WaitOnAddress` and the two wakes are on the base list
/// (`caps`): what `std::sync` calls on Windows. parking_lot_core looks them up by name in the
/// API set of synchronization so that it also runs on Windows 7, where its keyed-event fallback
/// (`ntdll.dll`, which is not on this list) is taken.
const MODULES: &[(&str, &[&str])] = &[("api-ms-win-core-synch-l1-2-0.dll", &["WaitOnAddress", "WakeByAddressSingle", "WakeByAddressAll"])];

fn refused(what: String) -> *mut c_void {
    let modules: Vec<String> = MODULES.iter().map(|(m, names)| format!("{m} ({})", names.join(", "))).collect();
    super::tally::refuse(format!("the checked module lookup answers {} alone; it refused {what}", modules.join("; ")));
    // SAFETY: sets this thread's last error.
    unsafe { SetLastError(ERROR_ACCESS_DENIED) };
    std::ptr::null_mut()
}

/// The `GetModuleHandleA` a node calls: a module of
/// [`MODULES`], by its name in any case. A refusal answers null with error 5.
///
/// # Safety
/// `name` is null or a NUL-terminated string, as for the system's function.
pub unsafe extern "system" fn get_module_handle_a(name: *const u8) -> *mut c_void {
    if name.is_null() {
        return refused("the module of the program (a null name)".into());
    }
    let text = CStr::from_ptr(name.cast()).to_string_lossy();
    match MODULES.iter().any(|(m, _)| m.eq_ignore_ascii_case(&text)) {
        true => GetModuleHandleA(name),
        false => refused(format!("the module `{text}`")),
    }
}

/// The `GetProcAddress` a node calls: an export of
/// [`MODULES`] by name, from the handle the checked `GetModuleHandleA` answers for its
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
    for (m, names) in MODULES {
        let Ok(c) = CString::new(*m) else { continue };
        let handle = GetModuleHandleA(c.as_ptr().cast());
        if !handle.is_null() && handle == module && names.contains(&&*text) {
            return GetProcAddress(module, name);
        }
    }
    // The module by its file name: an address differs from one process to the next.
    let mut buf = [0u16; 1024];
    let n = GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) as usize;
    let file = String::from_utf16_lossy(&buf[..n.min(buf.len())]);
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
