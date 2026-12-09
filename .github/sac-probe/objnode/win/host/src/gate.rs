//! The capability gate, the build tag, node names in backtraces and the unmap of an image whose
//! threads have ended: the modes of objhost that `objload::caps` and the runtime's `hook` add.
//!
//!   objhost tag <runtime>                       the runtime's build tag: the symbol a wrapper names
//!   objhost grant <classes> <runtime> <node>    link under a grant (`none`, `files,network`, `all`)
//!                                               and call the node once with input [0]; a refusal
//!                                               comes before any memory is mapped
//!   objhost trace <runtime> <node> [unnamed]    a panic in the node, with the runtime's traced hook:
//!                                               the backtrace names node frames; `unnamed` is the
//!                                               broken variant, with no symbolizer
//!   objhost rss <runtime> <node> <n>            n edits: link, start a thread, join it, drop; the
//!                                               resident size after edit 10 and after edit n
//!   objhost memfd <runtime> <node>              Linux: the text backed by a memfd, and its mapping
//!   objhost sys <libraries> <classes> <runtime> <node> [input]
//!                                               r6/C: link a node that brings its own device code
//!                                               under a grant that holds `system`, its system names
//!                                               bound from <libraries> (comma-separated: Linux
//!                                               `libudev.so.1`, Windows `setupapi.dll`, macOS
//!                                               `/usr/lib/libSystem.B.dylib`; `-` for none), and
//!                                               call it once with input (`2` or `8,100000`)
//!   objhost cdylib <library> [input]            the control of `sys`: today's form, the same node
//!                                               built by the system linker into a library that the
//!                                               system loader opens; one call with input

use crate::probe::{give, read, VTable};
use objload::caps::{Caps, Class};
use std::ffi::{c_void, CStr};

pub fn run(args: &[&str]) -> Result<String, String> {
    match args {
        ["tag", rt] => tag(rt),
        ["grant", classes, rt, node] => grant(classes, rt, node),
        ["trace", rt, node] => trace(rt, node, true),
        ["trace", rt, node, "unnamed"] => trace(rt, node, false),
        ["script", grant, rt, objects, ref args @ ..] => script(grant, rt, objects, args),
        ["rss", rt, node, n] => rss(rt, node, n.parse().map_err(|_| format!("`{n}` is not a count"))?),
        ["memfd", rt, node] => memfd(rt, node),
        ["sys", libs, grant, rt, node] => sys(libs, grant, rt, node, "0"),
        ["sys", libs, grant, rt, node, input] => sys(libs, grant, rt, node, input),
        ["cdylib", file] => cdylib(file, "0"),
        ["cdylib", file, input] => cdylib(file, input),
        _ => Err("usage: objhost tag <rt> | grant <classes> <rt> <node> | trace <rt> <node> [unnamed] | rss <rt> <node> <n> | memfd <rt> <node>".into()),
    }
}

fn runtime(rt: &str) -> Result<objload::Runtime, String> {
    objload::Runtime::open(&[rt]).map_err(|e| format!("the runtime library: {e}"))
}

/// Call a runtime function `extern "C" fn()` by name, when the runtime has it.
fn rt_call(rt: &objload::Runtime, name: &str) {
    if let Some(f) = rt.symbol(name) {
        // SAFETY: the runtime's hook functions of this name take nothing and answer nothing.
        unsafe { std::mem::transmute::<*const u8, extern "C" fn()>(f)() };
    }
}

fn tag(rt: &str) -> Result<String, String> {
    let rt = runtime(rt)?;
    let f = rt.symbol("goofi_rt_build_tag").ok_or("the runtime exports no `goofi_rt_build_tag`")?;
    // SAFETY: `goofi_rt_build_tag` answers a static NUL-terminated name.
    Ok(unsafe { CStr::from_ptr(std::mem::transmute::<*const u8, extern "C" fn() -> *const std::ffi::c_char>(f)()) }.to_string_lossy().into_owned())
}

/// One instance of the node, one call with `input`, the instance dropped: the reply.
fn call_once(image: &objload::Image, input: &[f32]) -> Result<String, String> {
    call_entry(image.symbol("probe_node").ok_or("the object does not define `probe_node`")?, input)
}

/// One call through the entry `probe_node` at `table`, of an image or of a library.
fn call_entry(table: *const u8, input: &[f32]) -> Result<String, String> {
    // SAFETY: `probe_node` is the entry `probe_sdk::export!` defines; the table has the C layout.
    unsafe {
        let table = &*std::mem::transmute::<*const u8, extern "C" fn() -> *const VTable>(table)();
        let node = (table.create)();
        if node.is_null() {
            return Err("the node's constructor panicked".into());
        }
        let mut reply = String::from("no answer");
        (table.call)(node, input.as_ptr(), input.len(), (&mut reply as *mut String).cast::<c_void>(), give);
        (table.destroy)(node);
        Ok(reply)
    }
}

fn grant(grant: &str, rt: &str, node: &str) -> Result<String, String> {
    let grant = Caps::parse_grant(grant)?;
    let rt = runtime(rt)?;
    rt_call(&rt, "probe_rt_quiet");
    let files = read(node)?;
    let slices: Vec<&[u8]> = files.iter().map(|f| &**f).collect();
    match objload::load(&slices, &rt, grant) {
        Err(why) => Ok(format!("REFUSED: {why}")),
        Ok((image, report)) => Ok(format!("LOADED asks `{}` grant `{grant}`: call [0] -> {}", report.caps(), call_once(&image, &[0.0])?)),
    }
}

fn trace(rt: &str, node: &str, named: bool) -> Result<String, String> {
    let rt = runtime(rt)?;
    if named {
        let set = rt.symbol("goofi_rt_set_symbolizer").ok_or("the runtime exports no `goofi_rt_set_symbolizer`")?;
        // SAFETY: `goofi_rt_set_symbolizer` takes an optional `Symbolizer`, which `symbolize_c` is.
        unsafe { std::mem::transmute::<*const u8, extern "C" fn(Option<objload::trace::Symbolizer>)>(set)(Some(objload::trace::symbolize_c)) };
    }
    rt_call(&rt, "goofi_rt_trace_panics");
    let files = read(node)?;
    let slices: Vec<&[u8]> = files.iter().map(|f| &**f).collect();
    let (image, _) = objload::load(&slices, &rt, Caps::grantable())?;
    // Input [1] panics in the node; the SDK's glue catches it, the hook has printed the frames.
    Ok(format!("call [1] -> {}", call_once(&image, &[1.0])?))
}

/// The resident set of this process, in KiB.
#[cfg(target_os = "linux")]
fn resident() -> String {
    let statm = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
    // SAFETY: sysconf reads a constant of the system.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64;
    statm.split_whitespace().nth(1).and_then(|p| p.parse::<u64>().ok()).map_or("?".into(), |p| format!("{} KiB", p * page / 1024))
}

#[cfg(not(target_os = "linux"))]
fn resident() -> String {
    "not read on this system".into()
}

fn rss(rt: &str, node: &str, n: usize) -> Result<String, String> {
    let rt = runtime(rt)?;
    rt_call(&rt, "probe_rt_quiet");
    let files = read(node)?;
    let slices: Vec<&[u8]> = files.iter().map(|f| &**f).collect();
    let (mut early, mut pinned) = (String::new(), None);
    for edit in 1..=n {
        let (image, _) = objload::load(&slices, &rt, Caps::grantable())?;
        pinned = image.stats().pinned.clone();
        // Input [2] starts a thread and joins it.
        let reply = call_once(&image, &[2.0])?;
        if !reply.starts_with('[') {
            return Err(format!("edit {edit}: {reply}"));
        }
        drop(image);
        if edit == 10 {
            early = resident();
        }
    }
    Ok(format!("{n} edits, pinned {pinned:?}: images still mapped {}, resident after edit 10 {early}, after edit {n} {}", objload::trace::images(), resident()))
}

#[cfg(target_os = "linux")]
fn memfd(rt: &str, node: &str) -> Result<String, String> {
    let rt = runtime(rt)?;
    rt_call(&rt, "probe_rt_quiet");
    let files = read(node)?;
    let slices: Vec<&[u8]> = files.iter().map(|f| &**f).collect();
    objload::caps::check(&slices, &rt, Caps::grantable())?;
    let image = objload::Image::load_memfd(&slices, &rt)?;
    let (base, _) = image.range();
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap_or_default();
    let text = maps.lines().find(|l| l.split('-').next().and_then(|a| usize::from_str_radix(a, 16).ok()) == Some(base)).map(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        format!("{} {}", f.get(1).unwrap_or(&"?"), f.get(5).unwrap_or(&"(anonymous)"))
    });
    Ok(format!("text mapping {}: call [0] -> {}; call [2] -> {}", text.unwrap_or_else(|| "not found".into()), call_once(&image, &[0.0])?, call_once(&image, &[2.0])?))
}

#[cfg(not(target_os = "linux"))]
fn memfd(_rt: &str, _node: &str) -> Result<String, String> {
    Err("the memfd text is an option of the ELF backend on Linux".into())
}

// ---- r5/Z begin: a Rust program's objects run in memory (a build script of a dependency) ----
/// Link the objects of a Rust program (`rustc --crate-type bin --emit=obj`, a build script of a
/// dependency) in memory and call its C `main` with `args`, then end this process with its
/// code. The program's environment is this process's: the caller (cargo, or goofi's build step)
/// sets `OUT_DIR`, `TARGET`, `CARGO_*` and `RUSTC` before it starts this signed program. No
/// executable file is made: rustc wrote objects, and this program is the one Windows judges.
pub fn script(grant: &str, rt: &str, objects: &str, args: &[&str]) -> Result<String, String> {
    let rt = runtime(rt)?;
    let files = read(objects)?;
    let slices: Vec<&[u8]> = files.iter().map(|f| &**f).collect();
    let (image, _) = match grant {
        // `program`: what a process of its own may do to itself, as a build script does today: every
        // grantable class; the hooks, the environment and the exit of THIS process, which serves this
        // one program and ends with it; and `system` with the C library of the operating system (the
        // `cc` crate starts the C compiler and shares its jobserver over pipes). The program never
        // runs in goofi's process or in a node's image. `forbidden` and `unknown` are refused as for a
        // node, and the checked loaders stay: it opens no library made on the machine.
        "program" => {
            let grant = Caps::grantable().with(Class::Hooks).with(Class::Global).with(Class::Exit).with(Class::System);
            let libs = program_libraries(objects).map_err(|e| format!("REFUSED: {e}"))?;
            objload::load_granted(&slices, &rt, grant, &libs)
        }
        other => objload::load(&slices, &rt, Caps::parse_grant(other)?),
    }
    .map_err(|e| format!("REFUSED: {e}"))?;
    let main = image.symbol("main").ok_or("the objects define no `main`: not a program")?;
    let argv: Vec<std::ffi::CString> = std::iter::once(objects).chain(args.iter().copied()).map(|a| std::ffi::CString::new(a).map_err(|e| e.to_string())).collect::<Result<_, _>>()?;
    let mut ptrs: Vec<*const std::ffi::c_char> = argv.iter().map(|a| a.as_ptr()).collect();
    ptrs.push(std::ptr::null());
    // SAFETY: `main` is the C entry rustc writes for a bin crate: `int main(int, char **)`.
    let code = unsafe { std::mem::transmute::<*const u8, extern "C" fn(i32, *const *const std::ffi::c_char) -> i32>(main)(argv.len() as i32, ptrs.as_ptr()) };
    use std::io::Write;
    let _ = std::io::stdout().flush();
    std::process::exit(code);
}

/// The libraries of the system a program (a build script) may call: the C library of the system,
/// and on Windows the DLLs of the import records of its archives and the Win32 API's base DLLs.
/// Each is opened by the rule of the system grant (`objload::system`).
fn program_libraries(objects: &str) -> Result<objload::Libraries, String> {
    #[cfg(target_os = "linux")]
    let names: Vec<String> = vec!["libc.so.6".into(), "libm.so.6".into()];
    #[cfg(target_os = "macos")]
    let names: Vec<String> = vec!["/usr/lib/libSystem.B.dylib".into()];
    #[cfg(windows)]
    let records = import_records(objects)?;
    #[cfg(windows)]
    let names: Vec<String> = {
        let mut names: Vec<String> = PROGRAM_DLLS.iter().map(|d| d.to_string()).collect();
        for r in &records {
            let dll = r.dll.to_ascii_lowercase();
            if !names.contains(&dll) {
                names.push(dll);
            }
        }
        names
    };
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    #[cfg(windows)]
    return objload::Libraries::open(&names, &records).map_err(|e| format!("the program's libraries: {e}"));
    #[cfg(not(windows))]
    {
        let _ = objects;
        objload::Libraries::open(&names).map_err(|e| format!("the program's libraries: {e}"))
    }
}

/// The Win32 DLLs a Rust program binds by name without an import record (`#[link(name = ...)]`
/// with an import library of the Windows SDK, as `jobserver` and `find-msvc-tools` do).
#[cfg(windows)]
const PROGRAM_DLLS: &[&str] = &["kernel32.dll", "kernelbase.dll", "ntdll.dll", "advapi32.dll", "ole32.dll", "oleaut32.dll", "ws2_32.dll", "bcryptprimitives.dll", "userenv.dll", "shell32.dll", "ucrtbase.dll"];
// ---- r5/Z end ----

// ---- r6/C begin: the system grant, and its control ----
fn inputs(text: &str) -> Result<Vec<f32>, String> {
    text.split(',').map(|v| v.trim().parse::<f32>().map_err(|_| format!("`{v}` is not a number"))).collect()
}

/// The import records of the archives (`.rlib`, `.lib`) at `node`: where Windows takes each
/// symbol of a `raw-dylib` crate or of an import library.
#[cfg(windows)]
fn import_records(node: &str) -> Result<Vec<objload::archive::Import>, String> {
    let path = std::path::Path::new(node);
    let mut out = Vec::new();
    if path.is_dir() {
        let mut files = Vec::new();
        for entry in std::fs::read_dir(path).map_err(|e| e.to_string())? {
            let p = entry.map_err(|e| e.to_string())?.path();
            if p.extension().is_some_and(|x| x == "list") {
                // `deps.list` of the wrapper: the rlibs of a program's or a node's closure.
                let text = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
                files.extend(text.lines().filter(|l| !l.is_empty()).map(std::path::PathBuf::from));
            } else {
                files.push(p);
            }
        }
        for p in files.iter().filter(|p| p.extension().is_some_and(|x| x == "rlib" || x == "lib")) {
            let bytes = std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?;
            out.extend(objload::archive::imports(&bytes).map_err(|e| format!("{}: {e}", p.display()))?);
        }
    }
    Ok(out)
}

pub(crate) fn libraries(list: &str, _node: &str) -> Result<objload::Libraries, String> {
    let names: Vec<&str> = if list == "-" { Vec::new() } else { list.split(',').collect() };
    #[cfg(windows)]
    let libs = objload::Libraries::open(&names, &import_records(_node)?);
    #[cfg(not(windows))]
    let libs = objload::Libraries::open(&names);
    libs.map_err(|e| format!("REFUSED: the grant's libraries: {e}"))
}

fn sys(libs: &str, grant: &str, rt: &str, node: &str, input: &str) -> Result<String, String> {
    let grant = Caps::parse_grant(grant)?;
    let input = inputs(input)?;
    let rt = runtime(rt)?;
    rt_call(&rt, "probe_rt_quiet");
    let files = read(node)?;
    let slices: Vec<&[u8]> = files.iter().map(|f| &**f).collect();
    // r7/G: the libraries live as long as the call: the checked loaders open only what they name.
    let granted;
    let loaded = if grant.has(Class::System) {
        granted = match libraries(libs, node) {
            Ok(libs) => libs,
            Err(why) => return Ok(why),
        };
        objload::load_granted(&slices, &rt, grant, &granted)
    } else {
        objload::load(&slices, &rt, grant)
    };
    match loaded {
        Err(why) => Ok(format!("REFUSED: {why}")),
        Ok((image, report)) => {
            let s = image.stats();
            Ok(format!("LOADED asks `{}` grant `{grant}`, {} objects, {} symbols of the runtime, {} C symbols, {} pointer slots, {} stubs :: call {input:?} -> {}", report.caps(), files.len(), s.from_runtime, s.from_system, s.got_slots, s.stubs, call_once(&image, &input)?))
        }
    }
}

#[cfg(unix)]
fn cdylib(file: &str, input: &str) -> Result<String, String> {
    let input = inputs(input)?;
    let path = std::ffi::CString::new(std::path::absolute(file).map_err(|e| e.to_string())?.into_os_string().into_encoded_bytes()).map_err(|e| e.to_string())?;
    // SAFETY: a NUL-terminated path and name; the library is today's form of a probe node.
    unsafe {
        let module = libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        if module.is_null() {
            return Err(format!("the system did not load {file}: {}", CStr::from_ptr(libc::dlerror()).to_string_lossy()));
        }
        let quiet = libc::dlsym(module, c"probe_quiet".as_ptr());
        if !quiet.is_null() {
            std::mem::transmute::<*mut c_void, extern "C" fn()>(quiet)();
        }
        let table = libc::dlsym(module, c"probe_node".as_ptr());
        if table.is_null() {
            return Err(format!("{file} has no `probe_node`"));
        }
        Ok(format!("LIBRARY :: call {input:?} -> {}", call_entry(table as *const u8, &input)?))
    }
}

#[cfg(windows)]
fn cdylib(file: &str, input: &str) -> Result<String, String> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
        fn GetLastError() -> u32;
    }
    let input = inputs(input)?;
    let wide: Vec<u16> = std::path::absolute(file).map_err(|e| e.to_string())?.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: a NUL-terminated path and name; the library is today's form of a probe node.
    unsafe {
        let module = LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), 0);
        if module.is_null() {
            return Err(format!("Windows did not load {file}: os error {}", GetLastError()));
        }
        let quiet = GetProcAddress(module, c"probe_quiet".as_ptr().cast());
        if !quiet.is_null() {
            std::mem::transmute::<*mut c_void, extern "C" fn()>(quiet)();
        }
        let table = GetProcAddress(module, c"probe_node".as_ptr().cast());
        if table.is_null() {
            return Err(format!("{file} has no `probe_node`"));
        }
        Ok(format!("LIBRARY :: call {input:?} -> {}", call_entry(table as *const u8, &input)?))
    }
}
// ---- r6/C end ----
