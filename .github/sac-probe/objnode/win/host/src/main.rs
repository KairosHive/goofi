//! objhost: the signed program of the object-loader probe.
//!
//! The same program on Windows (COFF objects, a DLL runtime), macOS (Mach-O, a dylib) and Linux
//! (ELF, a shared object): only the runtime library's file and the `dll` variant differ.
//!
//!   objhost obj <runtime.dll> <node.o | dir of .o>     link the object in memory, call the node
//!   objhost obj-no-unwind <runtime.dll> <node.o | dir> the same without the unwind table: the
//!                                                      broken variant, the first panic ends the process
//!   objhost goofi <runtime.dll> <node.o | dir of .o>   the same for a node of goofi: its version,
//!                                                      its description, one instance made and dropped
//!   objhost dll <file.dll> <symbol>                    the broken variant: let the system load a library
//!   objhost catch                                      the control: this program catches its own panic
//!
//! Every answer is one line without an address, so five runs of one command compare equal.

#[cfg(not(any(windows, unix)))]
fn main() {
    eprintln!("objhost runs on Windows, macOS and Linux");
    std::process::exit(2);
}

// `objhost bench ...`: the speed of a goofi node as today's library and as objects linked in
// memory (see bench.rs). It needs goofi's SDK, so only the workspace `../../bench` builds it, with
// the feature `bench`; this package's own build keeps no goofi dependency.
#[cfg(all(any(windows, unix), feature = "bench"))]
mod bench;

#[cfg(any(windows, unix))]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let answer = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        #[cfg(feature = "bench")]
        ["bench", ref rest @ ..] => bench::main(rest),
        #[cfg(not(feature = "bench"))]
        ["bench", ..] => Err("this objhost has no bench mode: it is built by the workspace objnode/bench".into()),
        ["obj", rt, node] => probe::obj(rt, node, true),
        ["obj-no-unwind", rt, node] => probe::obj(rt, node, false),
        ["goofi", rt, node] => probe::goofi(rt, node),
        ["dll", file, symbol] => probe::dll(file, symbol),
        ["catch"] => probe::catch(),
        _ => Err("usage: objhost obj|goofi <runtime.dll> <node.o|dir> | objhost dll <file.dll> <symbol>".into()),
    };
    match answer {
        Ok(text) => println!("{text}"),
        Err(text) => {
            println!("FAILED: {text}");
            std::process::exit(1);
        }
    }
}

#[cfg(any(windows, unix))]
mod probe {
    use std::ffi::{c_char, c_void, CStr, CString};
    use std::path::Path;

    type Give = unsafe extern "C" fn(reply: *mut c_void, status: i32, bytes: *const u8, len: usize);

    /// `probe_sdk::VTable`, by its C layout: the host shares no Rust type with the node.
    #[repr(C)]
    struct VTable {
        create: unsafe extern "C" fn() -> *mut c_void,
        destroy: unsafe extern "C" fn(*mut c_void),
        call: unsafe extern "C" fn(node: *mut c_void, input: *const f32, len: usize, reply: *mut c_void, give: Give),
    }

    unsafe extern "C" fn give(reply: *mut c_void, status: i32, bytes: *const u8, len: usize) {
        let bytes = std::slice::from_raw_parts(bytes, len);
        *reply.cast::<String>() = match status {
            0 => format!("{:?}", bytes.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect::<Vec<_>>()),
            _ => format!("Err({:?})", String::from_utf8_lossy(bytes)),
        };
    }

    /// One object file, or every `.o` file of a directory (one for each codegen unit).
    fn read(path: &str) -> Result<Vec<Vec<u8>>, String> {
        let path = Path::new(path);
        let mut files = if path.is_dir() {
            std::fs::read_dir(path).map_err(|e| e.to_string())?.filter_map(|e| Some(e.ok()?.path())).filter(|p| p.extension().is_some_and(|x| x == "o")).collect()
        } else {
            vec![path.to_path_buf()]
        };
        files.sort();
        if files.is_empty() {
            return Err(format!("no .o file in {}", path.display()));
        }
        files.iter().map(|f| std::fs::read(f).map_err(|e| format!("{}: {e}", f.display()))).collect()
    }

    fn link(rt: &str, node: &str, unwind: bool) -> Result<(objload::Runtime, objload::Image, String), String> {
        let rt = objload::Runtime::open(&[rt]).map_err(|e| format!("the runtime library: {e}"))?;
        let files = read(node)?;
        let slices: Vec<&[u8]> = files.iter().map(|f| &**f).collect();
        let image = objload::Image::load_with(&slices, &rt, unwind).map_err(|e| format!("the link in memory: {e}"))?;
        let s = image.stats();
        let (base, len) = image.range();
        // Mach-O code reaches the runtime only through its offset table and stubs: no reach to ask.
        let near = if cfg!(target_os = "macos") { None } else { rt.symbol("goofi_rt_c_symbol").map(|a| (a as usize).abs_diff(base) < 0x7000_0000) };
        let facts = format!(
            "linked {} object(s): text {} ro {} rw {} bytes, {} sections, {} relocations, {} symbols of the runtime, {} C symbols, {} pointer slots, {} stubs, {} unwind entries, in reach of the runtime {:?}, {} bytes mapped, pinned {:?}",
            files.len(), s.text, s.ro, s.rw, s.sections, s.relocations, s.from_runtime, s.from_system, s.got_slots, s.stubs, s.unwind_entries, near, len, s.pinned
        );
        // Windows: the `catch` continuation addresses the objects name (`-Z ehcont-guard`), and
        // whether Windows took them. A process with shadow stacks needs them to catch a panic.
        #[cfg(windows)]
        let facts = match image.eh_targets() {
            (0, _) => facts,
            (n, None) => format!("{facts}, {n} catch continuation(s) registered"),
            (n, Some(code)) => format!("{facts}, {n} catch continuation(s) NOT registered (os error {code})"),
        };
        Ok((rt, image, facts))
    }

    /// The control for the shadow-stack cases: a panic thrown and caught in this program's image.
    pub fn catch() -> Result<String, String> {
        std::panic::set_hook(Box::new(|_| {}));
        let caught = std::panic::catch_unwind(|| -> u32 { std::hint::black_box(None::<u32>).expect("boom in the host") });
        Ok(format!("the host caught its own panic: {}", caught.is_err()))
    }

    unsafe fn entry<T: Copy>(image: &objload::Image, name: &str) -> Result<T, String> {
        let addr = image.symbol(name).ok_or_else(|| format!("the object does not define `{name}`"))?;
        Ok(std::mem::transmute_copy::<*const u8, T>(&addr))
    }

    pub fn obj(rt: &str, node: &str, unwind: bool) -> Result<String, String> {
        let (rt, image, facts) = link(rt, node, unwind)?;
        // SAFETY: the symbols are the entries `probe_sdk::export!` defines, with these C types.
        unsafe {
            if let Some(quiet) = rt.symbol("probe_rt_quiet") {
                std::mem::transmute::<*const u8, extern "C" fn()>(quiet)();
            }
            let version = entry::<extern "C" fn() -> u32>(&image, "probe_version")?();
            let table = &*entry::<extern "C" fn() -> *const VTable>(&image, "probe_node")?();
            let call = |node: *mut c_void, input: &[f32]| {
                let mut reply = String::from("no answer");
                (table.call)(node, input.as_ptr(), input.len(), (&mut reply as *mut String).cast(), give);
                reply
            };
            let (a, b) = ((table.create)(), (table.create)());
            if a.is_null() || b.is_null() {
                return Err("the node's constructor panicked".into());
            }
            let mut said = vec![format!("version {version}")];
            // Arithmetic; a panic; the same instance after the panic; a thread; the heap and
            // formatting; a second instance, which counts its own calls.
            for (who, name, input) in [(a, "a", &[0.0, 0.5, 1.0, 2.0][..]), (a, "a", &[1.0]), (a, "a", &[0.0, 0.5, 1.0, 2.0]), (a, "a", &[2.0]), (a, "a", &[3.0]), (a, "a", &[3.0]), (b, "b", &[0.0, 3.0]), (b, "b", &[1.0])] {
                said.push(format!("{name}{:?} -> {}", input, call(who, input)));
            }
            (table.destroy)(a);
            (table.destroy)(b);
            drop(image);
            Ok(format!("{facts} :: {} :: unloaded", said.join("; ")))
        }
    }

    pub fn goofi(rt: &str, node: &str) -> Result<String, String> {
        let (_rt, image, facts) = link(rt, node, true)?;
        // SAFETY: the symbols are the entries goofi's `cdylib!` defines. Both vtables of goofi
        // begin with `create` and `destroy`.
        unsafe {
            let text = |name: &str| -> Result<String, String> {
                let ptr = entry::<extern "C" fn() -> *const c_char>(&image, name)?();
                if ptr.is_null() {
                    return Err(format!("`{name}` answered null"));
                }
                Ok(CStr::from_ptr(ptr).to_string_lossy().into_owned())
            };
            let (version, describe) = (text("goofi_version")?, text("goofi_describe")?);
            let table = entry::<extern "C" fn() -> *const [unsafe extern "C" fn() -> *mut c_void; 2]>(&image, "goofi_host_node").or_else(|_| entry(&image, "goofi_audio_node"))?();
            let create = (*table)[0];
            let destroy = std::mem::transmute::<unsafe extern "C" fn() -> *mut c_void, unsafe extern "C" fn(*mut c_void)>((*table)[1]);
            let node = create();
            if node.is_null() {
                return Err("the node's constructor answered null".into());
            }
            destroy(node);
            let head: String = describe.chars().take(160).collect();
            Ok(format!("{facts} :: version {version} :: describe {} bytes: {head} :: one instance made and dropped", describe.len()))
        }
    }

    #[cfg(windows)]
    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
        fn GetLastError() -> u32;
    }

    #[cfg(unix)]
    pub fn dll(file: &str, symbol: &str) -> Result<String, String> {
        let path = CString::new(std::path::absolute(file).map_err(|e| e.to_string())?.into_os_string().into_encoded_bytes()).map_err(|e| e.to_string())?;
        let name = CString::new(symbol).map_err(|e| e.to_string())?;
        // SAFETY: both strings are NUL-terminated; the symbol is `extern "C" fn() -> u32`.
        unsafe {
            let module = libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
            if module.is_null() {
                return Err(format!("the system did not load {file}: {}", CStr::from_ptr(libc::dlerror()).to_string_lossy()));
            }
            let f = libc::dlsym(module, name.as_ptr());
            if f.is_null() {
                return Err(format!("{file} is loaded and has no `{symbol}`"));
            }
            Ok(format!("the system loaded {file}; {symbol}() = {}", std::mem::transmute::<*mut c_void, extern "C" fn() -> u32>(f)()))
        }
    }

    #[cfg(windows)]
    pub fn dll(file: &str, symbol: &str) -> Result<String, String> {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = std::path::absolute(file).map_err(|e| e.to_string())?.as_os_str().encode_wide().chain(Some(0)).collect();
        let name = CString::new(symbol).map_err(|e| e.to_string())?;
        // SAFETY: both strings are NUL-terminated; the symbol is `extern "C" fn() -> u32`.
        unsafe {
            let module = LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), 0);
            if module.is_null() {
                return Err(format!("Windows did not load {file}: os error {}", GetLastError()));
            }
            let f = GetProcAddress(module, name.as_ptr().cast());
            if f.is_null() {
                return Err(format!("{file} is loaded and has no `{symbol}`"));
            }
            Ok(format!("Windows loaded {file}; {symbol}() = {}", std::mem::transmute::<*mut c_void, extern "C" fn() -> u32>(f)()))
        }
    }
}
