//! One way of running code per subcommand. Each prints one line: `<name>: OK <detail>` or
//! `<name>: FAILED <os error>`, and exits 0 either way, so a policy's answer is data, not a crash.

use std::path::Path;

mod wldp;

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
        "cwasm-read" => cwasm_read(arg),
        "jit-raw" => jit_raw(),
        "wasmfile" => wasmfile(arg),
        "node" => node(arg),
        "wldp" => wldp::run(&args[2..]),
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

/// Load native code from a cache file that was read into memory first: no file is mapped.
fn cwasm_read(path: &str) -> Result<String, String> {
    let engine = wasmtime::Engine::default();
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    // SAFETY: the file is the one `precompile` wrote with this same build.
    let module = unsafe { wasmtime::Module::deserialize(&engine, &bytes) }.map_err(|e| format!("{e:#}"))?;
    run(&engine, &module)
}

/// The host owns the code memory: where the system has a kind of memory for a JIT (`MAP_JIT`),
/// that kind. The runtime compiles to bytes, the host copies them in, and the runtime runs them
/// in place.
struct HostCode;

impl wasmtime::CustomCodeMemory for HostCode {
    fn required_alignment(&self) -> usize {
        page_size()
    }

    fn publish_executable(&self, ptr: *const u8, len: usize) -> wasmtime::Result<()> {
        host_code::executable(ptr, len).map_err(wasmtime::Error::msg)
    }

    fn unpublish_executable(&self, _: *const u8, _: usize) -> wasmtime::Result<()> {
        Ok(())
    }
}

fn jit_raw() -> Result<String, String> {
    let mut config = wasmtime::Config::new();
    config.with_custom_code_memory(Some(std::sync::Arc::new(HostCode)));
    let engine = wasmtime::Engine::new(&config).map_err(|e| format!("{e:#}"))?;
    let bytes = engine.precompile_module(WAT.as_bytes()).map_err(|e| format!("{e:#}"))?;
    let memory = host_code::filled(&bytes)?;
    // SAFETY: the bytes are what this engine compiled, and the mapping is never released.
    let module = unsafe { wasmtime::Module::deserialize_raw(&engine, memory) }.map_err(|e| format!("{e:#}"))?;
    run(&engine, &module)
}

#[cfg(unix)]
fn page_size() -> usize {
    // SAFETY: a query with no argument to get wrong.
    unsafe { libc::sysconf(libc::_SC_PAGESIZE) as usize }
}

#[cfg(windows)]
fn page_size() -> usize {
    4096
}

#[cfg(unix)]
mod host_code {
    use super::{flush, jit_write, map_jit};
    use std::ptr::NonNull;

    const JIT: bool = cfg!(target_os = "macos");

    /// A fresh mapping that holds `bytes`: writable and not yet executable, except where the
    /// system gives a JIT its own kind of memory, which is executable from the start.
    pub fn filled(bytes: &[u8]) -> Result<NonNull<[u8]>, String> {
        let len = bytes.len().next_multiple_of(super::page_size());
        // SAFETY: the mapping is ours and `bytes` fits in it.
        unsafe {
            let (protection, flags) = if JIT {
                (libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC, libc::MAP_PRIVATE | libc::MAP_ANON | map_jit())
            } else {
                (libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANON)
            };
            let at = libc::mmap(std::ptr::null_mut(), len, protection, flags, -1, 0);
            if at == libc::MAP_FAILED {
                return Err(format!("mmap: {}", std::io::Error::last_os_error()));
            }
            jit_write(JIT, true);
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), at as *mut u8, bytes.len());
            jit_write(JIT, false);
            flush(at, len);
            Ok(NonNull::slice_from_raw_parts(NonNull::new_unchecked(at as *mut u8), bytes.len()))
        }
    }

    pub fn executable(ptr: *const u8, len: usize) -> Result<(), String> {
        // SAFETY: the runtime names a page-aligned part of the mapping `filled` made.
        unsafe {
            if !JIT && libc::mprotect(ptr as *mut libc::c_void, len, libc::PROT_READ | libc::PROT_EXEC) != 0 {
                return Err(format!("mprotect: {}", std::io::Error::last_os_error()));
            }
            flush(ptr as *mut libc::c_void, len);
        }
        Ok(())
    }
}

#[cfg(windows)]
mod host_code {
    use super::os_error;
    use std::ptr::NonNull;
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows_sys::Win32::System::Memory::{VirtualAlloc, VirtualProtect, MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_READWRITE};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    pub fn filled(bytes: &[u8]) -> Result<NonNull<[u8]>, String> {
        // SAFETY: the pages are ours and `bytes` fits in them.
        unsafe {
            let at = VirtualAlloc(std::ptr::null(), bytes.len(), MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
            if at.is_null() {
                return Err(os_error(GetLastError()));
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), at as *mut u8, bytes.len());
            Ok(NonNull::slice_from_raw_parts(NonNull::new_unchecked(at as *mut u8), bytes.len()))
        }
    }

    pub fn executable(ptr: *const u8, len: usize) -> Result<(), String> {
        // SAFETY: the runtime names a page-aligned part of the pages `filled` made.
        unsafe {
            let mut old = 0;
            if VirtualProtect(ptr as *const _, len, PAGE_EXECUTE_READ, &mut old) == 0 {
                return Err(os_error(GetLastError()));
            }
            FlushInstructionCache(GetCurrentProcess(), ptr as *const _, len);
        }
        Ok(())
    }
}

/// Compile a WebAssembly file some compiler wrote, in memory, and run it: a node's whole path.
fn wasmfile(path: &str) -> Result<String, String> {
    let engine = wasmtime::Engine::default();
    let module = wasmtime::Module::from_file(&engine, path).map_err(|e| format!("{e:#}"))?;
    run(&engine, &module)
}

/// The guest's memory, for an import that writes into it.
fn memory(caller: &mut wasmtime::Caller<'_, ()>) -> wasmtime::Result<wasmtime::Memory> {
    caller.get_export("memory").and_then(|e| e.into_memory()).ok_or_else(|| wasmtime::Error::msg("the module exports no memory"))
}

/// A NUL-terminated text the guest holds at `at`.
fn text(store: &wasmtime::Store<()>, memory: &wasmtime::Memory, at: i32) -> Result<String, String> {
    let bytes = memory.data(store).get(at as usize..).ok_or("a pointer outside the guest's memory")?;
    let end = bytes.iter().position(|b| *b == 0).ok_or("a text with no end")?;
    Ok(String::from_utf8_lossy(&bytes[..end]).into_owned())
}

/// A goofi node as `rustc --target wasm32-wasip1` made it from a node file and the SDK: compile it
/// in memory, give it the few system calls its `std` names, and ask it who it is.
fn node(path: &str) -> Result<String, String> {
    use wasmtime::{Caller, Engine, Linker, Module, Store};
    const WASI: &str = "wasi_snapshot_preview1";
    let engine = Engine::default();
    let module = Module::from_file(&engine, path).map_err(|e| format!("{e:#}"))?;
    let mut linker = Linker::new(&engine);
    let wrap = |e: wasmtime::Error| format!("{e:#}");
    // No environment: both counts are zero.
    linker
        .func_wrap(WASI, "environ_sizes_get", |mut caller: Caller<'_, ()>, count: i32, size: i32| -> wasmtime::Result<i32> {
            let memory = memory(&mut caller)?;
            memory.write(&mut caller, count as usize, &0u32.to_le_bytes())?;
            memory.write(&mut caller, size as usize, &0u32.to_le_bytes())?;
            Ok(0)
        })
        .map_err(wrap)?;
    linker.func_wrap(WASI, "environ_get", |_: i32, _: i32| -> i32 { 0 }).map_err(wrap)?;
    // The seed of a hash map: fixed bytes here.
    linker
        .func_wrap(WASI, "random_get", |mut caller: Caller<'_, ()>, at: i32, len: i32| -> wasmtime::Result<i32> {
            let memory = memory(&mut caller)?;
            memory.write(&mut caller, at as usize, &vec![7u8; len as usize])?;
            Ok(0)
        })
        .map_err(wrap)?;
    linker.func_wrap(WASI, "clock_time_get", |mut caller: Caller<'_, ()>, _: i32, _: i64, at: i32| -> wasmtime::Result<i32> {
        let memory = memory(&mut caller)?;
        memory.write(&mut caller, at as usize, &1u64.to_le_bytes())?;
        Ok(0)
    })
    .map_err(wrap)?;
    // What the node prints (a panic text) goes to this process's stderr.
    linker
        .func_wrap(WASI, "fd_write", |mut caller: Caller<'_, ()>, _fd: i32, iovs: i32, count: i32, written: i32| -> wasmtime::Result<i32> {
            let memory = memory(&mut caller)?;
            let mut total = 0u32;
            for i in 0..count as usize {
                let mut pair = [0u8; 8];
                memory.read(&caller, iovs as usize + i * 8, &mut pair)?;
                let at = u32::from_le_bytes([pair[0], pair[1], pair[2], pair[3]]) as usize;
                let len = u32::from_le_bytes([pair[4], pair[5], pair[6], pair[7]]) as usize;
                let mut text = vec![0u8; len];
                memory.read(&caller, at, &mut text)?;
                eprint!("{}", String::from_utf8_lossy(&text));
                total += len as u32;
            }
            memory.write(&mut caller, written as usize, &total.to_le_bytes())?;
            Ok(0)
        })
        .map_err(wrap)?;
    linker.func_wrap(WASI, "proc_exit", |code: i32| -> wasmtime::Result<()> { Err(wasmtime::Error::msg(format!("the node asked to exit with {code}"))) }).map_err(wrap)?;
    let mut store = Store::new(&engine, ());
    // Any other import is one this probe does not call into: it traps if the node does.
    linker.define_unknown_imports_as_traps(&module).map_err(wrap)?;
    let imports: Vec<String> = module.imports().map(|i| format!("{}.{}", i.module(), i.name())).collect();
    let instance = linker.instantiate(&mut store, &module).map_err(wrap)?;
    if let Ok(start) = instance.get_typed_func::<(), ()>(&mut store, "_initialize") {
        start.call(&mut store, ()).map_err(wrap)?;
    }
    let memory = instance.get_memory(&mut store, "memory").ok_or("the module exports no memory")?;
    let mut ask = |name: &str| -> Result<String, String> {
        let f = instance.get_typed_func::<(), i32>(&mut store, name).map_err(wrap)?;
        let at = f.call(&mut store, ()).map_err(wrap)?;
        text(&store, &memory, at)
    };
    let version = ask("goofi_version")?;
    let manifest = ask("goofi_describe")?;
    let head: String = manifest.chars().take(120).collect();
    Ok(format!("version {version}; manifest of {} bytes: {head}; {} imports: {}", manifest.len(), imports.len(), imports.join(" ")))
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
