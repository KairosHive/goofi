//! Ask Windows' own execution policy about a file of code, as an "enlightened" script host does:
//! `WldpCanExecuteFile` (or `WldpCanExecuteBuffer` for bytes with no file), host `WLDP_HOST_OTHER`
//! (or `WLDP_HOST_PYTHON`), once for each documented evaluation option. `wldp.dll` is loaded at
//! run time from System32, so the probe runs (and says so) on a Windows that lacks the function.
//!
//! Arguments: `<path> [file|buffer] [other|python]`. One line out: for each option, the HRESULT
//! and the result's name.
//!
//! Declarations, from Microsoft's documentation (sdk-api `nf-wldp-wldpcanexecutefile.md`,
//! `ne-wldp-wldp_execution_policy.md`, `ne-wldp-wldp_execution_evaluation_options.md`, ms.date
//! 08/23/2022; win32 `devnotes/wldp-host-guids.md`) and the numeric values of Microsoft's
//! metadata as `windows-sys` 0.61.2 carries them:
//!   HRESULT WldpCanExecuteFile(REFGUID host, WLDP_EXECUTION_EVALUATION_OPTIONS options,
//!                              HANDLE fileHandle, PCWSTR auditInfo, WLDP_EXECUTION_POLICY *result);
//!   HRESULT WldpCanExecuteBuffer(REFGUID host, WLDP_EXECUTION_EVALUATION_OPTIONS options,
//!                                const BYTE *buffer, ULONG bufferSize, PCWSTR auditInfo,
//!                                WLDP_EXECUTION_POLICY *result);
//!   WLDP_EXECUTION_POLICY: BLOCKED = 0, ALLOWED = 1, REQUIRE_SANDBOX = 2
//!   WLDP_EXECUTION_EVALUATION_OPTIONS: NONE = 0, EXECUTE_IN_INTERACTIVE_SESSION = 1
//!   WLDP_HOST_OTHER  = {626CBEC3-E1FA-4227-9800-ED210274CF7C}
//!   WLDP_HOST_PYTHON = {BFD557EF-2448-42EC-810B-0D9F09352D4A}

#[cfg(windows)]
mod ffi {
    use std::ffi::c_void;

    pub type Handle = *mut c_void;
    pub type Hmodule = *mut c_void;

    #[repr(C)]
    pub struct Guid {
        pub data1: u32,
        pub data2: u16,
        pub data3: u16,
        pub data4: [u8; 8],
    }

    pub const WLDP_HOST_OTHER: Guid =
        Guid { data1: 0x626c_bec3, data2: 0xe1fa, data3: 0x4227, data4: [0x98, 0x00, 0xed, 0x21, 0x02, 0x74, 0xcf, 0x7c] };
    pub const WLDP_HOST_PYTHON: Guid =
        Guid { data1: 0xbfd5_57ef, data2: 0x2448, data3: 0x42ec, data4: [0x81, 0x0b, 0x0d, 0x9f, 0x09, 0x35, 0x2d, 0x4a] };

    pub type CanExecuteFile = unsafe extern "system" fn(*const Guid, i32, Handle, *const u16, *mut i32) -> i32;
    pub type CanExecuteBuffer = unsafe extern "system" fn(*const Guid, i32, *const u8, u32, *const u16, *mut i32) -> i32;

    pub const GENERIC_READ: u32 = 0x8000_0000;
    pub const FILE_SHARE_READ: u32 = 0x0000_0001;
    pub const OPEN_EXISTING: u32 = 3;
    pub const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
    pub const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;

    #[link(name = "kernel32")]
    extern "system" {
        pub fn LoadLibraryW(name: *const u16) -> Hmodule;
        pub fn GetProcAddress(module: Hmodule, name: *const u8) -> *mut c_void;
        pub fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
        pub fn CreateFileW(name: *const u16, access: u32, share: u32, security: *mut c_void, disposition: u32, flags: u32, template: Handle) -> Handle;
        pub fn CloseHandle(handle: Handle) -> i32;
        pub fn GetLastError() -> u32;
    }
}

#[cfg(windows)]
pub fn run(args: &[String]) -> Result<String, String> {
    use ffi::*;
    use std::os::windows::ffi::OsStrExt;

    let path = args.first().filter(|p| !p.is_empty()).ok_or("usage: wldp <path> [file|buffer] [other|python]")?;
    let mode = args.get(1).map_or("file", String::as_str);
    let (host, host_name) = match args.get(2).map_or("other", String::as_str) {
        "other" => (&WLDP_HOST_OTHER, "OTHER"),
        "python" => (&WLDP_HOST_PYTHON, "PYTHON"),
        h => return Err(format!("unknown host `{h}`")),
    };
    let wide = |s: &std::ffi::OsStr| s.encode_wide().chain([0]).collect::<Vec<u16>>();

    // wldp.dll by its full System32 path, so no other directory can supply it.
    let mut sys = vec![0u16; 260];
    // SAFETY: the buffer is writable for its length.
    let n = unsafe { GetSystemDirectoryW(sys.as_mut_ptr(), sys.len() as u32) } as usize;
    if n == 0 || n >= sys.len() {
        return Err("GetSystemDirectoryW failed".into());
    }
    let dll = std::path::PathBuf::from(String::from_utf16_lossy(&sys[..n])).join("wldp.dll");
    // SAFETY: a NUL-terminated path.
    let module = unsafe { LoadLibraryW(wide(dll.as_os_str()).as_ptr()) };
    if module.is_null() {
        // SAFETY: no precondition.
        return Err(format!("wldp.dll did not load (error {})", unsafe { GetLastError() }));
    }
    let export = if mode == "buffer" { "WldpCanExecuteBuffer\0" } else { "WldpCanExecuteFile\0" };
    // SAFETY: a loaded module and a NUL-terminated name.
    let symbol = unsafe { GetProcAddress(module, export.as_ptr()) };
    if symbol.is_null() {
        return Err(format!("{} is not exported by wldp.dll (it needs Windows 11 build 22621 or later)", export.trim_end_matches('\0')));
    }

    let audit = wide(std::ffi::OsStr::new("goofi wldp probe"));
    let options = [(0i32, "NONE"), (1i32, "EXECUTE_IN_INTERACTIVE_SESSION")];
    let name = |r: i32| match r {
        0 => "BLOCKED".to_string(),
        1 => "ALLOWED".to_string(),
        2 => "REQUIRE_SANDBOX".to_string(),
        other => format!("UNKNOWN({other})"),
    };
    let mut answers = Vec::new();
    if mode == "buffer" {
        let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
        // SAFETY: the export has the documented signature of WldpCanExecuteBuffer.
        let f: CanExecuteBuffer = unsafe { std::mem::transmute::<*mut std::ffi::c_void, CanExecuteBuffer>(symbol) };
        for (option, option_name) in options {
            let mut result = -1i32;
            // SAFETY: valid GUID, buffer and length, NUL-terminated audit string, writable result.
            let hr = unsafe { f(host, option, bytes.as_ptr(), bytes.len() as u32, audit.as_ptr(), &mut result) };
            answers.push(format!("{option_name} hr=0x{:08X} {}", hr as u32, if hr >= 0 { name(result) } else { "-".into() }));
        }
    } else {
        // SAFETY: a NUL-terminated path; the handle is closed below.
        let handle = unsafe {
            CreateFileW(wide(std::ffi::OsStr::new(path)).as_ptr(), GENERIC_READ, FILE_SHARE_READ, std::ptr::null_mut(), OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, std::ptr::null_mut())
        };
        if handle == INVALID_HANDLE_VALUE {
            // SAFETY: no precondition.
            return Err(format!("{path}: CreateFileW error {}", unsafe { GetLastError() }));
        }
        // SAFETY: the export has the documented signature of WldpCanExecuteFile.
        let f: CanExecuteFile = unsafe { std::mem::transmute::<*mut std::ffi::c_void, CanExecuteFile>(symbol) };
        for (option, option_name) in options {
            let mut result = -1i32;
            // SAFETY: valid GUID, an open file handle, NUL-terminated audit string, writable result.
            let hr = unsafe { f(host, option, handle, audit.as_ptr(), &mut result) };
            answers.push(format!("{option_name} hr=0x{:08X} {}", hr as u32, if hr >= 0 { name(result) } else { "-".into() }));
        }
        // SAFETY: the handle CreateFileW returned.
        unsafe { CloseHandle(handle) };
    }
    Ok(format!("{mode} host={host_name} {}", answers.join("; ")))
}

#[cfg(not(windows))]
pub fn run(_: &[String]) -> Result<String, String> {
    Err("WldpCanExecuteFile exists on Windows only".into())
}
