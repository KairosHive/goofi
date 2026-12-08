//! One way of running code per subcommand. Each prints one line: `<name>: OK <detail>` or
//! `<name>: FAILED <os error>`, and exits 0 either way, so a policy's answer is data, not a crash.

use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let what = args.get(1).map(String::as_str).unwrap_or("");
    let arg = args.get(2).map(String::as_str).unwrap_or("");
    let answer = match what {
        "dll" => dll(arg),
        "exe" => exe(arg),
        "jit" => jit(),
        "precompile" => precompile(arg),
        "cwasm" => cwasm(arg),
        "wasmfile" => wasmfile(arg),
        "rawmap" => rawmap(false),
        "rawmap-jit" => rawmap(true),
        other => Err(format!("unknown probe `{other}`")),
    };
    match answer {
        Ok(detail) => println!("{what}: OK {detail}"),
        Err(why) => println!("{what}: FAILED {why}"),
    }
}

/// Load a DLL through the OS loader, and call its one export.
fn dll(path: &str) -> Result<String, String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::GetLastError;
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW};
        let wide: Vec<u16> = Path::new(path).as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: a NUL-terminated path; the export has this signature.
        unsafe {
            let module = LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), 0);
            if module.is_null() {
                return Err(os_error(GetLastError()));
            }
            let f = GetProcAddress(module, c"victim_answer".as_ptr() as *const u8).ok_or("no export")?;
            let f: extern "C" fn() -> u32 = std::mem::transmute(f);
            Ok(format!("the DLL answered {}", f()))
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let name = std::ffi::CString::new(Path::new(path).as_os_str().as_bytes()).map_err(|e| e.to_string())?;
        // SAFETY: a NUL-terminated path; the export has this signature.
        unsafe {
            let module = libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
            if module.is_null() {
                let why = libc::dlerror();
                return Err(if why.is_null() { "dlopen failed".into() } else { std::ffi::CStr::from_ptr(why).to_string_lossy().into_owned() });
            }
            let f = libc::dlsym(module, c"victim_answer".as_ptr());
            if f.is_null() {
                return Err("no export".into());
            }
            let f: extern "C" fn() -> u32 = std::mem::transmute(f);
            Ok(format!("the library answered {}", f()))
        }
    }
}

/// Start an EXE and wait for it.
fn exe(path: &str) -> Result<String, String> {
    match std::process::Command::new(path).output() {
        Ok(out) => Ok(format!("exit {:?}, said {:?}", out.status.code(), String::from_utf8_lossy(&out.stdout).trim())),
        Err(e) => Err(format!("{e} (raw {:?})", e.raw_os_error())),
    }
}

const WAT: &str = r#"(module (func (export "answer") (param i32) (result i32) local.get 0 i32.const 1000 i32.add))"#;

fn run(engine: &wasmtime::Engine, module: &wasmtime::Module) -> Result<String, String> {
    let mut store = wasmtime::Store::new(engine, ());
    let instance = wasmtime::Instance::new(&mut store, module, &[]).map_err(|e| format!("{e:#}"))?;
    let f = instance.get_typed_func::<i32, i32>(&mut store, "answer").map_err(|e| format!("{e:#}"))?;
    let got = f.call(&mut store, 234).map_err(|e| format!("{e:#}"))?;
    Ok(format!("the wasm answered {got}"))
}

/// Compile WebAssembly to native code in memory and run it.
fn jit() -> Result<String, String> {
    let engine = wasmtime::Engine::default();
    let module = wasmtime::Module::new(&engine, WAT).map_err(|e| format!("{e:#}"))?;
    run(&engine, &module)
}

/// Write the native code of a module to a cache file.
fn precompile(path: &str) -> Result<String, String> {
    let engine = wasmtime::Engine::default();
    let bytes = engine.precompile_module(WAT.as_bytes()).map_err(|e| format!("{e:#}"))?;
    std::fs::write(path, &bytes).map_err(|e| e.to_string())?;
    Ok(format!("wrote {} bytes", bytes.len()))
}

/// Load native code from a cache file through the runtime's own loader, and run it.
fn cwasm(path: &str) -> Result<String, String> {
    let engine = wasmtime::Engine::default();
    // SAFETY: the file is the one `precompile` wrote with this same build.
    let module = unsafe { wasmtime::Module::deserialize_file(&engine, path) }.map_err(|e| format!("{e:#}"))?;
    run(&engine, &module)
}

/// Compile a WebAssembly file some compiler wrote, in memory, and run it: a node's whole path.
fn wasmfile(path: &str) -> Result<String, String> {
    let engine = wasmtime::Engine::default();
    let module = wasmtime::Module::from_file(&engine, path).map_err(|e| format!("{e:#}"))?;
    run(&engine, &module)
}

// mov eax, 1234 ; ret
#[cfg(target_arch = "x86_64")]
const CODE: &[u8] = &[0xB8, 0xD2, 0x04, 0x00, 0x00, 0xC3];
// movz w0, #1234 ; ret
#[cfg(target_arch = "aarch64")]
const CODE: &[u8] = &[0x40, 0x9A, 0x80, 0x52, 0xC0, 0x03, 0x5F, 0xD6];

/// Write machine code into fresh memory, make it executable, call it: what any JIT does. With
/// `jit` the memory is asked for the way macOS wants a JIT to ask (`MAP_JIT`).
fn rawmap(jit: bool) -> Result<String, String> {
    #[cfg(windows)]
    {
        let _ = jit;
        let code = CODE;
        use windows_sys::Win32::Foundation::GetLastError;
        use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
        use windows_sys::Win32::System::Memory::{VirtualAlloc, VirtualProtect, MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_READWRITE};
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        // SAFETY: the page is ours, and holds a whole function before it is called.
        unsafe {
            let page = VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
            if page.is_null() {
                return Err(os_error(GetLastError()));
            }
            std::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len());
            let mut old = 0;
            if VirtualProtect(page, 4096, PAGE_EXECUTE_READ, &mut old) == 0 {
                return Err(os_error(GetLastError()));
            }
            FlushInstructionCache(GetCurrentProcess(), page, 4096);
            let f: extern "C" fn() -> u32 = std::mem::transmute(page);
            Ok(format!("the mapped code answered {}", f()))
        }
    }
    #[cfg(unix)]
    {
        const LEN: usize = 1 << 16;
        let last = || std::io::Error::last_os_error().to_string();
        // SAFETY: the mapping is ours, and holds a whole function before it is called.
        unsafe {
            let (protection, flags) = if jit {
                (libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC, libc::MAP_PRIVATE | libc::MAP_ANON | map_jit())
            } else {
                (libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANON)
            };
            let page = libc::mmap(std::ptr::null_mut(), LEN, protection, flags, -1, 0);
            if page == libc::MAP_FAILED {
                return Err(format!("mmap: {}", last()));
            }
            jit_write(jit, true);
            std::ptr::copy_nonoverlapping(CODE.as_ptr(), page as *mut u8, CODE.len());
            jit_write(jit, false);
            if !jit && libc::mprotect(page, LEN, libc::PROT_READ | libc::PROT_EXEC) != 0 {
                return Err(format!("mprotect: {}", last()));
            }
            flush(page, LEN);
            let f: extern "C" fn() -> u32 = std::mem::transmute(page);
            Ok(format!("the mapped code answered {}", f()))
        }
    }
}

#[cfg(target_os = "macos")]
fn map_jit() -> i32 {
    libc::MAP_JIT
}

#[cfg(all(unix, not(target_os = "macos")))]
fn map_jit() -> i32 {
    0
}

/// Apple silicon keeps a `MAP_JIT` page writable or executable per thread, never both.
#[cfg(unix)]
unsafe fn jit_write(jit: bool, writable: bool) {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    if jit {
        extern "C" {
            fn pthread_jit_write_protect_np(enabled: i32);
        }
        pthread_jit_write_protect_np(if writable { 0 } else { 1 });
    }
    let _ = (jit, writable);
}

#[cfg(unix)]
unsafe fn flush(page: *mut libc::c_void, len: usize) {
    #[cfg(target_os = "macos")]
    {
        extern "C" {
            fn sys_icache_invalidate(start: *mut libc::c_void, len: usize);
        }
        sys_icache_invalidate(page, len);
    }
    let _ = (page, len);
}

#[cfg(windows)]
fn os_error(code: u32) -> String {
    format!("{} (os error {code})", std::io::Error::from_raw_os_error(code as i32))
}
