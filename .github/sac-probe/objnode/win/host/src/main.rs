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
//!   objhost shadow                                     Windows: the shadow stack policy of this process
//!   objhost obj-helper <runtime.dll> <node.o | dir>    Windows: as `obj`, and a second process registers the
//!                                                      `catch` continuation addresses for this one first
//!   objhost ehreg <pid> <hex address>...               Windows: that second process
//!   objhost script <grant> <runtime.dll> <dir of .o> [args]  a Rust program (a build script) as objects:
//!                                                      link in memory, call its `main`, exit with its code
//!   objhost hop <bell> <mode> <confine> [options]      r5/Y: the round trip to a confined child (hop.rs)
//!   objhost reach <confine> <runtime.dll> <node dir>   r5/Y: the confinement control (confine.rs)
//!   objhost cbench <libs> <classes> <rt> <dir> <lib> <input> <rounds>  a node with C code in its
//!                                                      dependencies: objects against today's library (cdeps.rs)
//!   objhost ccompare <libs> <classes> <rt> <dir> <lib> <input> [bound]  r8/J: how the two forms' numbers
//!                                                      compare: BITS, ROUNDING or DIFFERENT (cdeps.rs)
//!   objhost [wrap] <rustc> <args...>                   cargo's RUSTC_WRAPPER: no linker runs (see wrap.rs)
//!   goofi-cc|goofi-c++ <compiler arguments>           this program by that file name (a hard link): cargo's
//!                                                      CC and CXX, compile only, no link step (cfront.rs)
//!   <a launcher of this program> [args]                a build script: its directory's `goofi-script`
//!                                                      names the runtime and the objects (see wrap.rs)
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
    if let Some(driver) = cfront::called_as() {
        match cfront::run(driver, &args) {
            Ok(code) => std::process::exit(code),
            Err(text) => {
                eprintln!("{text}");
                std::process::exit(1);
            }
        }
    }
    if let Some((rt, objects)) = wrap::launcher() {
        let rest: Vec<&str> = args.iter().map(String::as_str).collect();
        let answer = gate::script("program", &rt, &objects, &rest);
        println!("FAILED: {}", answer.unwrap_or_else(|e| e));
        std::process::exit(1);
    }
    if wrap::called_as_wrapper(&args) {
        wrap::run(&args);
    }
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
        #[cfg(windows)]
        ["shadow"] => probe::shadow(),
        #[cfg(windows)]
        ["obj-helper", rt, node] => probe::obj_helper(rt, node),
        #[cfg(windows)]
        ["ehreg", pid, ref targets @ ..] => probe::ehreg(pid, targets),
        // r5/Y: the confined child tier: the hop, the reach control, the bench child.
        ["hop", ref rest @ ..] => hop::hop(rest),
        ["hop-child", ref rest @ ..] => hop::hop_child(rest),
        ["reach", ref rest @ ..] => confine::reach(rest),
        ["reach-child", ref rest @ ..] => confine::reach_child(rest),
        ["reach-diag", ref rest @ ..] => confine::reach_diag(rest), // r7/I
        #[cfg(feature = "bench")]
        ["bench-child", ref rest @ ..] => bench::child(rest),
        ["wrap", ..] => wrap::run(&args[1..]),
        ["cbench" | "ccompare", ..] => cdeps::run(&args.iter().map(String::as_str).collect::<Vec<_>>()),
        ["tag" | "grant" | "trace" | "rss" | "reload" | "again" | "reloads" | "held" | "pool" | "edge" | "edge-run" | "memfd" | "script" | "sys" | "cdylib" | "binds" | "binds-after" | "twice" | "names" | "loadtime" | "libtime" | "loadtwice", ..] => gate::run(&args.iter().map(String::as_str).collect::<Vec<_>>()),
        _ => Err("usage: objhost obj|goofi <runtime.dll> <node.o|dir> | objhost dll <file.dll> <symbol>".into()),
    };
    match answer {
        // A child that served its parent has nothing to say.
        Ok(text) if text.is_empty() => {}
        Ok(text) => println!("{text}"),
        Err(text) => {
            println!("FAILED: {text}");
            std::process::exit(1);
        }
    }
}

#[cfg(any(windows, unix))]
mod gate;

#[cfg(any(windows, unix))]
mod cdeps;

#[cfg(any(windows, unix))]
mod cfront;

#[cfg(any(windows, unix))]
mod confine;

#[cfg(any(windows, unix))]
mod hop;

#[cfg(any(windows, unix))]
mod wrap;

#[cfg(any(windows, unix))]
mod probe {
    use std::ffi::{c_char, c_void, CStr, CString};
    use std::path::Path;

    type Give = unsafe extern "C" fn(reply: *mut c_void, status: i32, bytes: *const u8, len: usize);

    /// `probe_sdk::VTable`, by its C layout: the host shares no Rust type with the node.
    #[repr(C)]
    pub(crate) struct VTable {
        pub(crate) create: unsafe extern "C" fn() -> *mut c_void,
        pub(crate) destroy: unsafe extern "C" fn(*mut c_void),
        pub(crate) call: unsafe extern "C" fn(node: *mut c_void, input: *const f32, len: usize, reply: *mut c_void, give: Give),
    }

    pub(crate) unsafe extern "C" fn give(reply: *mut c_void, status: i32, bytes: *const u8, len: usize) {
        let bytes = std::slice::from_raw_parts(bytes, len);
        *reply.cast::<String>() = match status {
            0 => format!("{:?}", bytes.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect::<Vec<_>>()),
            _ => format!("Err({:?})", String::from_utf8_lossy(bytes)),
        };
    }

    /// One object file, or every `.o` file of a directory (one for each codegen unit), and the
    /// objects inside every `.rlib` there (r5/Z: a dependency crate, read by the loader's own
    /// archive reader: no tool runs), and every file a `.list` there names, one path a line
    /// (r6/B: the rlibs of a crate the wrapper built, read after cargo wrote them).
    pub(crate) fn read(path: &str) -> Result<Vec<Vec<u8>>, String> {
        read_files(&inputs(path)?)
    }

    /// r8/M: the files of a node, in the order the loader reads them: each `.o` and `.rlib` of
    /// the directory, sorted, a `.list` replaced by the files it names.
    pub(crate) fn inputs(path: &str) -> Result<Vec<std::path::PathBuf>, String> {
        let path = Path::new(path);
        let mut files: Vec<std::path::PathBuf> = if path.is_dir() {
            std::fs::read_dir(path).map_err(|e| e.to_string())?.filter_map(|e| Some(e.ok()?.path())).filter(|p| p.extension().is_some_and(|x| x == "o" || x == "rlib" || x == "list")).collect()
        } else {
            vec![path.to_path_buf()]
        };
        files.sort();
        if files.is_empty() {
            return Err(format!("no .o file in {}", path.display()));
        }
        let mut named = Vec::new();
        for f in files {
            if f.extension().is_some_and(|x| x == "list") {
                let text = std::fs::read_to_string(&f).map_err(|e| format!("{}: {e}", f.display()))?;
                named.extend(text.lines().filter(|l| !l.is_empty()).map(std::path::PathBuf::from));
            } else {
                named.push(f);
            }
        }
        Ok(named)
    }

    /// The objects of `files`: each `.o` file, and the `.o` members of each `.rlib`.
    pub(crate) fn read_files(files: &[std::path::PathBuf]) -> Result<Vec<Vec<u8>>, String> {
        // r8/M: the objects of an archive alone, not its metadata.
        Ok(objload::archive::read_files(files, true, false)?.objects)
    }

    /// r14/A: the objects of the node at `path` and, where the system binds by them and `records`
    /// asks for them, the import records of its archives, in one walk of each archive.
    pub(crate) fn bundle(path: &str, records: bool) -> Result<objload::archive::Bundle, String> {
        objload::archive::read_files(&inputs(path)?, true, records && objload::HERE.import_records())
    }

    fn link(rt: &str, node: &str, unwind: bool) -> Result<(objload::Runtime, objload::Image, String), String> {
        let rt = objload::Runtime::open(&[rt]).map_err(|e| format!("the runtime library: {e}"))?;
        let files = read(node)?;
        let slices: Vec<&[u8]> = files.iter().map(|f| &**f).collect();
        let (image, _) = objload::load_with(&slices, &rt, objload::caps::Caps::grantable(), unwind).map_err(|e| format!("the link in memory: {e}"))?;
        let s = image.stats();
        let (base, len) = image.range();
        // Mach-O code reaches the runtime only through its offset table and stubs: no reach to ask.
        // Elsewhere: whether a call into the runtime is direct (ARM64 `BL` 128 MiB, x86-64 2 GiB).
        let arch = if cfg!(target_arch = "aarch64") { objload::Arch::Aarch64 } else { objload::Arch::X86_64 };
        let near = if cfg!(target_os = "macos") { None } else { rt.symbol("goofi_rt_c_symbol").map(|a| (a as usize).abs_diff(base) < objload::call_reach(arch)) };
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
        calls(&rt, image, facts)
    }

    /// The calls of the probe node: its version, eight calls of two instances, the unload.
    fn calls(rt: &objload::Runtime, image: objload::Image, facts: String) -> Result<String, String> {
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
        fn GetCurrentProcess() -> *mut c_void;
        fn GetProcessMitigationPolicy(process: *mut c_void, policy: i32, buffer: *mut c_void, len: usize) -> i32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }

    /// PROCESS_MITIGATION_USER_SHADOW_STACK_POLICY of this process, by the names of its bits.
    #[cfg(windows)]
    fn shadow_policy() -> String {
        const USER_SHADOW_STACK: i32 = 15;
        const BITS: [&str; 10] = [
            "EnableUserShadowStack", "AuditUserShadowStack", "SetContextIpValidation", "AuditSetContextIpValidation", "EnableUserShadowStackStrictMode",
            "BlockNonCetBinaries", "BlockNonCetBinariesNonEhcont", "AuditBlockNonCetBinaries", "CetDynamicApisOutOfProcOnly", "SetContextIpValidationRelaxedMode",
        ];
        let mut flags = 0u32;
        // SAFETY: the policy's buffer is one DWORD.
        if unsafe { GetProcessMitigationPolicy(GetCurrentProcess(), USER_SHADOW_STACK, (&mut flags as *mut u32).cast(), 4) } == 0 {
            return format!("not answered (os error {})", unsafe { GetLastError() });
        }
        let names: Vec<&str> = BITS.iter().enumerate().filter(|(bit, _)| flags & (1 << bit) != 0).map(|(_, name)| *name).collect();
        format!("{flags:#x} [{}]", names.join(", "))
    }

    #[cfg(windows)]
    pub fn shadow() -> Result<String, String> {
        Ok(format!("shadow stack policy {}", shadow_policy()))
    }

    /// As `obj`, with one step before the node runs: a second process of this program registers
    /// the `catch` continuation addresses for this process. Run 17: Windows refuses the
    /// registration a process makes for itself (os error 5). The first line is printed before any
    /// node code runs, so it stays when the process ends at the first caught panic.
    #[cfg(windows)]
    pub fn obj_helper(rt: &str, node: &str) -> Result<String, String> {
        use std::io::Write;
        let (rt, image, facts) = link(rt, node, true)?;
        let (count, own) = image.eh_targets();
        let own = match own {
            None => "taken".to_string(),
            Some(code) => format!("os error {code}"),
        };
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut helper = std::process::Command::new(exe);
        helper.arg("ehreg").arg(std::process::id().to_string()).args(image.eh_addresses().iter().map(|a| format!("{a:x}")));
        let helper = match helper.output() {
            Ok(out) => format!("{} (exit {:?})", String::from_utf8_lossy(&out.stdout).trim(), out.status.code()),
            Err(e) => format!("not started: {e}"),
        };
        println!("shadow stack policy {}; {count} catch continuation(s); registration by this process: {own}; by a second process: {helper}", shadow_policy());
        let _ = std::io::stdout().flush();
        calls(&rt, image, facts)
    }

    /// The second process of `obj-helper`: register the addresses for the process `pid`.
    #[cfg(windows)]
    pub fn ehreg(pid: &str, targets: &[&str]) -> Result<String, String> {
        #[repr(C)]
        struct EhTarget {
            address: usize,
            flags: usize,
        }
        const PROCESS_SET_INFORMATION: u32 = 0x0200;
        const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
        const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0800;
        let pid: u32 = pid.parse().map_err(|_| format!("`{pid}` is not a process id"))?;
        let mut targets = targets.iter().map(|t| usize::from_str_radix(t, 16).map(|address| EhTarget { address, flags: 1 }).map_err(|_| format!("`{t}` is not a hex address"))).collect::<Result<Vec<_>, _>>()?;
        // SAFETY: the names are NUL-terminated; the function, when present, has this signature
        // and reads `count` records; the handle is closed once.
        unsafe {
            let name: Vec<u16> = "kernel32.dll".encode_utf16().chain(Some(0)).collect();
            let set = GetProcAddress(LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32), c"SetProcessDynamicEHContinuationTargets".as_ptr().cast());
            if set.is_null() {
                return Err("this Windows has no SetProcessDynamicEHContinuationTargets".into());
            }
            let set = std::mem::transmute::<*mut c_void, unsafe extern "system" fn(*mut c_void, u16, *mut EhTarget) -> i32>(set);
            let process = OpenProcess(PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                return Err(format!("OpenProcess: os error {}", GetLastError()));
            }
            let answer = match set(process, targets.len() as u16, targets.as_mut_ptr()) {
                0 => Err(format!("os error {}", GetLastError())),
                _ => Ok(format!("taken ({})", targets.len())),
            };
            CloseHandle(process);
            answer
        }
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
