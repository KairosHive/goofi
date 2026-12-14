//! r16/S: the speed of one goofi node as today's library against the same node file as objects
//! that `objload` links in memory, in one process, with the bench's own checks in every row.
//!
//!   speedbench row <runtime> signal|audio <type> --row <name> --lib <file> --lib2 <file>
//!       --obj <dir> [--form <label> <kind> <path>]... [--shape CxN] [--channels N]
//!       [--param group.name=value]... [--per N] [--rounds N] [--ms N]
//!   speedbench where <runtime> signal|audio <type> --lib <file> --obj <dir>
//!
//! The forms of a row, all in this process, all called with the same request bytes:
//!   lib    today's library (the reference), opened by the system's loader
//!   lib2   a copy of the same file under another name: a second mapping of the same code
//!   obj    the node's objects linked by `objload`
//!   obj2   the same objects linked a second time: a second image of the same code
//!   ctl    `lib` with one more call after each 20: the same code made 5 % slower
//!   <label> each `--form`: kind `lib`, `obj`, `obj-nounwind` (no unwind tables) or `obj-far`
//!          (Windows: the placement before round 5)
//!
//! One round runs every form for the same number of calls, each form timed as one span; the
//! order of the forms rotates from round to round. A ratio is taken in each round (a form's time
//! over `lib`'s time of the SAME round), and the row gives the median of those ratios and their
//! quartiles. So a slow phase of the machine that covers one round moves both sides of a ratio.
//!
//! The line ends with a verdict: `COUNTS` when both A/A ratios (`lib2/lib`, `obj2/obj`) are
//! inside 1 % and the control reads 1.04 to 1.06; otherwise the reason. `obj/lib` is the ratio of
//! the two pairs (`(obj + obj2) / (lib + lib2)` in each round). Above 1 is a loss of the objects.
//!
//! `where` prints, for each form, where its entry and its hot function lie: what the machine-code
//! reading of the probe takes (see probe.sh).

use std::ffi::{c_char, c_void, CStr};
use std::hint::black_box;
use std::time::Instant;

use goofi_codec::rpc::{self, Output, Response};
use goofi_core::node::NodeManifest;
use goofi_core::{Data, Meta, Param};
use goofi_sdk::audio::abi as aabi;
use goofi_sdk::audio::{BLOCK, MAX_PORTS};
use goofi_sdk::node::abi::{collect, Bytes, Ctx, Segments, VTable};

/// Audio blocks every form runs before its outputs are compared: a delay line or a reverb tank
/// is full after 2000 blocks at 48 kHz.
const CHECK: usize = 2000;
const RATE: f64 = 48_000.0;
/// The control: one more call after this many.
const CONTROL_EVERY: usize = 20;

struct Args {
    engine: String,
    node: String,
    rt: String,
    row: String,
    forms: Vec<(String, Kind, String)>,
    params: Vec<String>,
    shape: (usize, usize),
    channels: u16,
    per: f64,
    rounds: usize,
    ms: f64,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Lib,
    Obj,
    ObjNoUnwind,
    ObjFar,
}

impl Kind {
    fn parse(text: &str) -> Result<Kind, String> {
        match text {
            "lib" => Ok(Kind::Lib),
            "obj" => Ok(Kind::Obj),
            "obj-nounwind" => Ok(Kind::ObjNoUnwind),
            "obj-far" => Ok(Kind::ObjFar),
            other => Err(format!("no form kind {other}")),
        }
    }
}

fn parse(args: &[String]) -> Result<Args, String> {
    let [rt, engine, node, rest @ ..] = args else {
        return Err("usage: speedbench row|where <runtime> signal|audio <type> [options]".into());
    };
    let mut a = Args {
        engine: engine.clone(),
        node: node.clone(),
        rt: rt.clone(),
        row: format!("{engine} {node}"),
        forms: Vec::new(),
        params: Vec::new(),
        shape: (32, 1024),
        channels: 1,
        per: 1.0,
        rounds: 101,
        ms: 4.0,
    };
    let (mut lib, mut lib2, mut obj) = (None, None, None);
    let mut it = rest.iter();
    let mut next = |what: &str| it.next().cloned().ok_or_else(|| format!("{what} needs a value"));
    while let Ok(flag) = next("") {
        match flag.as_str() {
            "--lib" => lib = Some(next("--lib")?),
            "--lib2" => lib2 = Some(next("--lib2")?),
            "--obj" => obj = Some(next("--obj")?),
            "--form" => {
                let label = next("--form")?;
                let kind = Kind::parse(&next("--form")?)?;
                a.forms.push((label, kind, next("--form")?));
            }
            "--row" => a.row = next("--row")?,
            "--param" => a.params.push(next("--param")?),
            "--shape" => {
                let text = next("--shape")?;
                let (c, n) = text.split_once('x').ok_or("--shape is CxN")?;
                a.shape = (c.parse().map_err(|_| "--shape C")?, n.parse().map_err(|_| "--shape N")?);
            }
            "--channels" => a.channels = next("--channels")?.parse().map_err(|_| "--channels is a number")?,
            "--per" => a.per = next("--per")?.parse().map_err(|_| "--per is a number")?,
            "--rounds" => a.rounds = next("--rounds")?.parse().map_err(|_| "--rounds is a number")?,
            "--ms" => a.ms = next("--ms")?.parse().map_err(|_| "--ms is a number")?,
            other => return Err(format!("unknown option {other}")),
        }
    }
    let lib = lib.ok_or("--lib is required")?;
    let obj = obj.ok_or("--obj is required")?;
    let mut forms = vec![("lib".to_string(), Kind::Lib, lib.clone()), ("obj".to_string(), Kind::Obj, obj.clone())];
    if let Some(lib2) = lib2 {
        forms.push(("lib2".into(), Kind::Lib, lib2));
        forms.push(("obj2".into(), Kind::Obj, obj));
        // The control is `lib`'s own node: a third instance of the library's code.
        forms.push(("ctl".into(), Kind::Lib, lib));
    }
    forms.append(&mut a.forms);
    a.forms = forms;
    if a.rounds < 9 {
        return Err("at least 9 rounds".into());
    }
    Ok(a)
}

/// One form's code: what the system or the loader mapped, and the node's entry.
struct Entries {
    describe: String,
    entry: *const u8,
    /// Objects: the stubs and GOT slots the image needed and its distance from the runtime.
    placement: Option<String>,
    /// Where the form's code lies: the image's range, or the library's base.
    range: (usize, usize),
}

struct Forms {
    rt: Option<objload::Runtime>,
    images: Vec<objload::Image>,
}

impl Forms {
    fn open(&mut self, kind: Kind, path: &str, rt: &str, entry: &str) -> Result<Entries, String> {
        type Find<'a> = Box<dyn Fn(&str) -> Option<*const u8> + 'a>;
        let mut placement = None;
        let range;
        let find: Find<'_> = match kind {
            Kind::Lib => {
                let lib = system::open(path)?;
                let at = system::symbol(lib, entry).ok_or_else(|| format!("no `{entry}` in {path}"))?;
                range = (system::base(at), 0);
                Box::new(move |name| system::symbol(lib, name))
            }
            Kind::Obj | Kind::ObjNoUnwind | Kind::ObjFar => {
                if self.rt.is_none() {
                    self.rt = Some(objload::Runtime::open(&[rt]).map_err(|e| format!("the runtime library: {e}"))?);
                }
                let files = read(path)?;
                let slices: Vec<&[u8]> = files.iter().map(|f| &**f).collect();
                let rt = self.rt.as_ref().expect("opened above");
                let options = objload::Options { unwind: kind != Kind::ObjNoUnwind, far: kind == Kind::ObjFar, ..objload::Options::default() };
                let image = objload::Image::load_options(&slices, rt, options).map_err(|e| format!("the link in memory: {e}"))?;
                let from = rt.symbol("goofi_rt_c_symbol").map(|a| (a as usize).abs_diff(image.range().0) >> 20);
                let s = image.stats();
                placement = Some(format!("{} stubs, {} GOT slots, {} MiB from the runtime", s.stubs, s.got_slots, from.map_or("?".into(), |m| m.to_string())));
                range = image.range();
                self.images.push(image);
                let image = self.images.last().expect("pushed above");
                let names = ["goofi_describe", entry];
                let found: Vec<Option<*const u8>> = names.iter().map(|n| image.symbol(n)).collect();
                Box::new(move |name| names.iter().position(|n| *n == name).and_then(|i| found[i]))
            }
        };
        let describe = find("goofi_describe").ok_or("no `goofi_describe`")?;
        // SAFETY: `goofi_describe` is `extern "C" fn() -> *const c_char` in every goofi node.
        let describe = unsafe {
            let text = std::mem::transmute::<*const u8, extern "C" fn() -> *const c_char>(describe)();
            if text.is_null() {
                return Err("`goofi_describe` answered null".into());
            }
            CStr::from_ptr(text).to_string_lossy().into_owned()
        };
        Ok(Entries { describe, entry: find(entry).ok_or_else(|| format!("no `{entry}`"))?, placement, range })
    }
}

/// One object file, or every `.o` file of a directory (one for each codegen unit).
fn read(path: &str) -> Result<Vec<Vec<u8>>, String> {
    let path = std::path::Path::new(path);
    let mut files: Vec<_> = match path.is_dir() {
        true => std::fs::read_dir(path).map_err(|e| e.to_string())?.filter_map(|e| Some(e.ok()?.path())).filter(|p| p.extension().is_some_and(|x| x == "o")).collect(),
        false => vec![path.to_path_buf()],
    };
    files.sort();
    if files.is_empty() {
        return Err(format!("no .o file in {}", path.display()));
    }
    files.iter().map(|f| std::fs::read(f).map_err(|e| format!("{}: {e}", f.display()))).collect()
}

/// The system's loader: today's path. A library is never closed, as goofi never closes one.
#[cfg(unix)]
mod system {
    use std::ffi::{c_void, CStr, CString};

    pub fn open(path: &str) -> Result<*mut c_void, String> {
        let abs = std::path::absolute(path).map_err(|e| e.to_string())?;
        let name = CString::new(abs.into_os_string().into_encoded_bytes()).map_err(|e| e.to_string())?;
        // SAFETY: a NUL-terminated path; RTLD_NOW | RTLD_LOCAL as goofi-build's `load`.
        let lib = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if lib.is_null() {
            // SAFETY: dlerror answers a C string after a failed dlopen.
            return Err(format!("the system did not load {path}: {}", unsafe { CStr::from_ptr(libc::dlerror()) }.to_string_lossy()));
        }
        Ok(lib)
    }

    pub fn symbol(lib: *mut c_void, name: &str) -> Option<*const u8> {
        let name = CString::new(name).ok()?;
        // SAFETY: a live handle and a NUL-terminated name.
        let f = unsafe { libc::dlsym(lib, name.as_ptr()) };
        (!f.is_null()).then_some(f as *const u8)
    }

    /// The base of the library that holds `at`.
    pub fn base(at: *const u8) -> usize {
        // SAFETY: `info` is written by dladdr.
        unsafe {
            let mut info: libc::Dl_info = std::mem::zeroed();
            match libc::dladdr(at.cast(), &mut info) {
                0 => 0,
                _ => info.dli_fbase as usize,
            }
        }
    }

    /// Run this thread on one CPU (Linux), or ask for the class of the fastest cores (macOS).
    pub fn quiet(cpu: Option<usize>) -> String {
        #[cfg(target_os = "linux")]
        {
            let n = std::thread::available_parallelism().map_or(1, |n| n.get());
            let cpu = cpu.unwrap_or(n - 1);
            // SAFETY: a zeroed set with one bit, for this thread.
            unsafe {
                let mut set: libc::cpu_set_t = std::mem::zeroed();
                libc::CPU_SET(cpu, &mut set);
                match libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &set) {
                    0 => format!("pinned to CPU {cpu} of {n}"),
                    _ => format!("not pinned: {}", std::io::Error::last_os_error()),
                }
            }
        }
        #[cfg(target_os = "macos")]
        {
            let _ = cpu;
            extern "C" {
                fn pthread_set_qos_class_self_np(class: u32, relative: i32) -> i32;
            }
            // QOS_CLASS_USER_INTERACTIVE: macOS lets no program pin a thread to a core.
            // SAFETY: a plain call with a valid class.
            match unsafe { pthread_set_qos_class_self_np(0x21, 0) } {
                0 => "not pinned (macOS has no affinity): QoS user-interactive".into(),
                e => format!("not pinned, QoS refused: {e}"),
            }
        }
    }
}

#[cfg(windows)]
mod system {
    use std::ffi::{c_void, CString};
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
        fn GetLastError() -> u32;
        fn GetModuleHandleExW(flags: u32, name: *const u16, module: *mut *mut c_void) -> i32;
        fn GetCurrentThread() -> *mut c_void;
        fn SetThreadAffinityMask(thread: *mut c_void, mask: usize) -> usize;
        fn SetThreadPriority(thread: *mut c_void, priority: i32) -> i32;
    }

    pub fn open(path: &str) -> Result<*mut c_void, String> {
        let wide: Vec<u16> = std::path::absolute(path).map_err(|e| e.to_string())?.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: a NUL-terminated wide path.
        let lib = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), 0) };
        if lib.is_null() {
            // SAFETY: no other call in between.
            return Err(format!("Windows did not load {path}: os error {}", unsafe { GetLastError() }));
        }
        Ok(lib)
    }

    pub fn symbol(lib: *mut c_void, name: &str) -> Option<*const u8> {
        let name = CString::new(name).ok()?;
        // SAFETY: a live module and a NUL-terminated name.
        let f = unsafe { GetProcAddress(lib, name.as_ptr().cast()) };
        (!f.is_null()).then_some(f as *const u8)
    }

    /// The base of the module that holds `at`.
    pub fn base(at: *const u8) -> usize {
        let mut module = std::ptr::null_mut();
        // SAFETY: FROM_ADDRESS | UNCHANGED_REFCOUNT; `module` is written.
        match unsafe { GetModuleHandleExW(0x4 | 0x2, at.cast(), &mut module) } {
            0 => 0,
            _ => module as usize,
        }
    }

    /// Run this thread on one CPU, at the highest priority a normal process may give it.
    pub fn quiet(cpu: Option<usize>) -> String {
        let n = std::thread::available_parallelism().map_or(1, |n| n.get());
        let cpu = cpu.unwrap_or(n - 1);
        // SAFETY: the pseudo handle of this thread; a mask with one bit; THREAD_PRIORITY_HIGHEST.
        unsafe {
            let old = SetThreadAffinityMask(GetCurrentThread(), 1 << cpu);
            let prio = SetThreadPriority(GetCurrentThread(), 2);
            match old {
                0 => format!("not pinned: os error {}", GetLastError()),
                _ => format!("pinned to CPU {cpu} of {n}, priority {}", if prio != 0 { "highest" } else { "normal" }),
            }
        }
    }
}

fn median(v: &[f64]) -> f64 {
    quantile(v, 0.5)
}

/// The quantile `q` of `v`, linear between the two nearest values.
fn quantile(v: &[f64], q: f64) -> f64 {
    let mut v = v.to_vec();
    v.sort_by(|a, b| a.total_cmp(b));
    let at = q * (v.len() - 1) as f64;
    let (lo, hi) = (at.floor() as usize, at.ceil() as usize);
    v[lo] + (v[hi] - v[lo]) * (at - lo as f64)
}

/// One form's timed calls: what one call is, and the per-call time of each round.
struct Timed<'a> {
    label: String,
    run: Box<dyn FnMut() -> usize + 'a>,
    /// One more call after each `CONTROL_EVERY` (the control form).
    more: bool,
    times: Vec<f64>,
}

/// Warm every form, set ONE call count from the reference, then the rounds, order rotating.
fn measure(forms: &mut [Timed<'_>], rounds: usize, ms: f64, per: f64) -> usize {
    for f in forms.iter_mut() {
        for _ in 0..3 {
            black_box((f.run)());
        }
    }
    let reference = &mut forms[0];
    let t = Instant::now();
    let mut n = 0usize;
    while n < 3 || (t.elapsed().as_secs_f64() < ms / 500.0 && n < 10_000_000) {
        black_box((reference.run)());
        n += 1;
    }
    let once = t.elapsed().as_secs_f64() / n as f64;
    // A whole number of control steps, at least two: the control then does exactly 5 % more
    // calls in every round.
    let calls = ((ms / 1000.0 / once) as usize).clamp(2 * CONTROL_EVERY, 50_000_000).next_multiple_of(CONTROL_EVERY);
    for round in 0..rounds {
        for k in 0..forms.len() {
            let f = &mut forms[(k + round) % forms.len()];
            let t = Instant::now();
            for i in 0..calls {
                black_box((f.run)());
                if f.more && i % CONTROL_EVERY == CONTROL_EVERY - 1 {
                    black_box((f.run)());
                }
            }
            f.times.push(t.elapsed().as_nanos() as f64 / calls as f64 / per);
        }
    }
    calls
}

/// The per-round ratios of form `a` over form `b`, both given as sums of forms.
fn ratios(forms: &[Timed<'_>], a: &[usize], b: &[usize]) -> Vec<f64> {
    let rounds = forms[0].times.len();
    (0..rounds).map(|r| a.iter().map(|i| forms[*i].times[r]).sum::<f64>() / b.iter().map(|i| forms[*i].times[r]).sum::<f64>()).collect()
}

/// `median [q1 q3]` of per-round ratios.
fn spell(r: &[f64]) -> String {
    format!("{:.4} [{:.4} {:.4}]", median(r), quantile(r, 0.25), quantile(r, 0.75))
}

fn summary(a: &Args, check: &str, entries: &[Entries], forms: &[Timed<'_>], calls: usize, quiet: &str) -> String {
    let unit = if a.per > 1.0 { "ns per access" } else { "ns per call" };
    let idx = |label: &str| forms.iter().position(|f| f.label == label);
    let mut parts = Vec::new();
    let mut verdict = Vec::new();
    match (idx("lib"), idx("obj"), idx("lib2"), idx("obj2"), idx("ctl")) {
        (Some(l), Some(o), Some(l2), Some(o2), Some(c)) => {
            let main = ratios(forms, &[o, o2], &[l, l2]);
            let aal = ratios(forms, &[l2], &[l]);
            let aao = ratios(forms, &[o2], &[o]);
            let ctl = ratios(forms, &[c], &[l]);
            parts.push(format!("obj/lib {}", spell(&main)));
            parts.push(format!("A/A lib2/lib {} obj2/obj {}", spell(&aal), spell(&aao)));
            parts.push(format!("control {}", spell(&ctl)));
            let aa = (median(&aal) - 1.0).abs().max((median(&aao) - 1.0).abs());
            if aa > 0.01 {
                verdict.push(format!("A/A-OUT {:.1}%", 100.0 * aa));
            }
            let c = median(&ctl);
            if !(1.04..=1.06).contains(&c) {
                verdict.push(format!("CONTROL-OUT {c:.3}"));
            }
            parts.push(format!("A/A spread {:.2}%", 100.0 * aa));
        }
        (Some(l), Some(o), ..) => parts.push(format!("obj/lib {} (no A/A, no control)", spell(&ratios(forms, &[o], &[l])))),
        _ => {}
    }
    let base = idx("lib").unwrap_or(0);
    for (i, f) in forms.iter().enumerate() {
        if !["lib", "obj", "lib2", "obj2", "ctl"].contains(&f.label.as_str()) {
            parts.push(format!("{}/lib {}", f.label, spell(&ratios(forms, &[i], &[base]))));
        }
    }
    let ns: Vec<String> = forms.iter().map(|f| format!("{} {}", f.label, num(median(&f.times)))).collect();
    let placed: Vec<String> = forms.iter().zip(entries).filter_map(|(f, e)| Some(format!("{} {}", f.label, e.placement.as_ref()?))).collect();
    format!(
        "ROW {} :: {} :: {unit}: {} :: {} rounds of {calls} calls, order rotating :: {check} :: placement: {} :: {quiet} :: {}",
        a.row,
        parts.join(" :: "),
        ns.join(", "),
        a.rounds,
        placed.join(", "),
        if verdict.is_empty() { "COUNTS".to_string() } else { verdict.join(" ") }
    )
}

/// A time with the digits that mean something.
fn num(ns: f64) -> String {
    match ns {
        x if x >= 1000.0 => format!("{x:.0}"),
        x if x >= 100.0 => format!("{x:.1}"),
        x if x >= 10.0 => format!("{x:.2}"),
        x => format!("{x:.3}"),
    }
}

fn set_param(params: &mut goofi_core::node::ParamGroups, spec: &str) -> Result<(), String> {
    let (key, value) = spec.split_once('=').ok_or("--param is group.name=value")?;
    let (group, name) = key.split_once('.').ok_or("--param is group.name=value")?;
    let p = params.get_mut(group).and_then(|g| g.get_mut(name)).ok_or_else(|| format!("no param {key}"))?;
    match p {
        Param::Num { value: v, .. } => *v = vec![value.parse().map_err(|_| format!("{key} takes a number"))?],
        Param::Bool { value: v } => *v = value == "true",
        Param::Str { value: v, .. } => *v = value.to_string(),
        Param::Pulse => {}
    }
    Ok(())
}

fn manifest(node: &str, describe: &str) -> Result<&'static NodeManifest, String> {
    let intro = goofi_core::node::parse_introspection(describe)?;
    goofi_core::node::manifest_of(node, &intro)
}

/// A `channels x n` frame at 256 Hz: two tones per channel and noise, the same on every machine.
fn frame(channels: usize, n: usize) -> Result<Data, String> {
    let sfreq = 256.0f32;
    let mut bytes = Vec::with_capacity(channels * n * 4);
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    for c in 0..channels {
        for k in 0..n {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let noise = (seed >> 40) as f32 / (1u64 << 24) as f32 - 0.5;
            let t = k as f32 / sfreq;
            let v = (std::f32::consts::TAU * (4.0 + c as f32) * t).sin() + 0.5 * (std::f32::consts::TAU * 17.3 * t).sin() + 0.3 * noise;
            bytes.extend_from_slice(&v.to_le_bytes());
        }
    }
    Data::array_f32(vec![channels, n], bytes, Meta::new().with_sfreq(Some(sfreq as f64)))
}

/// Every output frame of a reply as floats, or the node's error.
fn outputs(reply: &[u8]) -> Result<Vec<Vec<f32>>, String> {
    match rpc::decode_response(reply.to_vec())? {
        Response::Process(p) => Ok(p
            .outputs
            .into_iter()
            .filter_map(|(_, o)| match o {
                Output::Frame(d) => d.as_array().ok().map(|a| a.values().collect()),
                Output::Input { .. } => None,
            })
            .collect()),
        Response::NodeError(e) => Err(format!("node error: {e}")),
        Response::Options(_) => Err("an options reply".into()),
    }
}

/// A signal node behind its C vtable.
struct Signal {
    node: *mut c_void,
    table: &'static VTable,
}

impl Signal {
    /// # Safety
    /// `entry` is a `goofi_host_node` entry.
    unsafe fn new(entry: *const u8) -> Result<Signal, String> {
        let table = &*std::mem::transmute::<*const u8, extern "C" fn() -> *const VTable>(entry)();
        let node = (table.create)();
        if node.is_null() {
            return Err("the node's constructor panicked".into());
        }
        Ok(Signal { node, table })
    }

    fn call(&mut self, now: f64, request: &[&[u8]], reply: &mut Vec<u8>) {
        let runs: [Bytes; 8] = std::array::from_fn(|i| request.get(i).map_or(Bytes::of(&[]), |r| Bytes::of(r)));
        reply.clear();
        // SAFETY: a live node of this vtable; the segments and the sink live through the call.
        unsafe { (self.table.call)(self.node, Ctx { now }, Segments::of(&runs[..request.len()]), (reply as *mut Vec<u8>).cast(), collect) };
    }
}

impl Drop for Signal {
    fn drop(&mut self) {
        // SAFETY: the node came from this vtable's `create`.
        unsafe { (self.table.destroy)(self.node) }
    }
}

fn signal(a: &Args, entries: &[Entries], quiet: &str) -> Result<String, String> {
    let manifest = manifest(&a.node, &entries[0].describe)?;
    let mut params = manifest.default_params();
    for spec in &a.params {
        set_param(&mut params, spec)?;
    }
    let setup = rpc::encode_setup_request(&params).map_err(|e| e.to_string())?;
    let data = frame(a.shape.0, a.shape.1)?;
    let request = match manifest.inputs.first() {
        Some(slot) => rpc::encode_request(&[(slot.name, "", &data)]).map_err(|e| e.to_string())?,
        None => rpc::encode_request(&[]).map_err(|e| e.to_string())?,
    };
    let segments: Vec<&[u8]> = request.iter().map(|r| &**r).collect();
    if segments.len() > 8 {
        return Err("a request of more than 8 segments".into());
    }
    let mut nodes = Vec::new();
    let mut first: Vec<Vec<u8>> = Vec::new();
    for e in entries {
        // SAFETY: the entry is the form's `goofi_host_node`.
        let mut node = unsafe { Signal::new(e.entry)? };
        let mut reply = Vec::new();
        node.call(0.0, &[&setup], &mut reply);
        outputs(&reply).map_err(|why| format!("the setup: {why}"))?;
        node.call(1.0, &segments, &mut reply);
        outputs(&reply)?;
        first.push(reply);
        nodes.push(node);
    }
    // The control shares `lib`'s mapping, so a node's own static state (a thread-local count)
    // is shared too: its reply is not compared.
    let compared = |i: &usize| a.forms[*i].0 != "ctl";
    let check = match (0..first.len()).filter(compared).find(|i| first[*i] != first[0]) {
        None => format!("first replies bit-equal ({} bytes)", first[0].len()),
        Some(i) => format!("first replies DIFFER: form {i}"),
    };
    let segments = &segments;
    let mut forms: Vec<Timed<'_>> = nodes
        .iter_mut()
        .zip(&a.forms)
        .map(|(node, (label, _, _))| {
            let mut now = 1.0;
            let mut reply = Vec::with_capacity(1 << 16);
            Timed {
                label: label.clone(),
                more: label == "ctl",
                run: Box::new(move || {
                    now += 0.01;
                    node.call(now, segments, &mut reply);
                    reply.len()
                }),
                times: Vec::new(),
            }
        })
        .collect();
    let calls = measure(&mut forms, a.rounds, a.ms, a.per);
    Ok(summary(a, &check, entries, &forms, calls, quiet))
}

/// An audio node behind its C vtable, called as the audio engine's handle calls it: the block's
/// descriptors are spelled for each call.
struct Audio {
    node: *mut c_void,
    table: &'static aabi::VTable,
}

impl Audio {
    /// # Safety
    /// `entry` is a `goofi_audio_node` entry.
    unsafe fn new(entry: *const u8) -> Result<Audio, String> {
        let table = &*std::mem::transmute::<*const u8, extern "C" fn() -> *const aabi::VTable>(entry)();
        let node = (table.create)();
        if node.is_null() {
            return Err("the node's constructor panicked".into());
        }
        Ok(Audio { node, table })
    }

    fn answer(&self, f: impl FnOnce(*mut c_void, *mut c_void) -> bool) -> Result<(), String> {
        let mut sink: Vec<u8> = Vec::new();
        match f(self.node, (&mut sink as *mut Vec<u8>).cast()) {
            true => Ok(()),
            false => Err(String::from_utf8_lossy(&sink).into_owned()),
        }
    }

    fn process(&mut self, arena: &mut Arena) -> bool {
        const NONE: aabi::PortDesc = aabi::PortDesc { data: std::ptr::null(), channels: 0, wired: false };
        let ins: [aabi::PortDesc; MAX_PORTS] = std::array::from_fn(|i| arena.ins.get(i).map_or(NONE, |(d, c, w)| aabi::PortDesc { data: d.as_ptr(), channels: *c, wired: *w }));
        let params: [aabi::PortDesc; MAX_PORTS] = std::array::from_fn(|i| arena.params.get(i).map_or(NONE, |(d, c, w)| aabi::PortDesc { data: d.as_ptr(), channels: *c, wired: *w }));
        let mut outs = arena.outs.iter_mut();
        let outs: [aabi::OutDesc; MAX_PORTS] = std::array::from_fn(|_| match outs.next() {
            Some((d, c)) => aabi::OutDesc { data: d.as_mut_ptr(), channels: *c },
            None => aabi::OutDesc { data: std::ptr::null_mut(), channels: 0 },
        });
        let desc = aabi::BlockDesc {
            ins: ins.as_ptr(),
            n_ins: arena.ins.len(),
            outs: outs.as_ptr(),
            n_outs: arena.outs.len(),
            params: params.as_ptr(),
            n_params: arena.params.len(),
            scalars: arena.scalars.as_ptr(),
            n_scalars: arena.scalars.len(),
        };
        let sink = (&mut arena.sink as *mut Vec<u8>).cast();
        // SAFETY: a live node; every descriptor addresses `channels * BLOCK` floats of `arena`.
        unsafe { (self.table.process)(self.node, &desc, sink, aabi::collect) }
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        // SAFETY: the node came from this vtable's `create`.
        unsafe { (self.table.destroy)(self.node) }
    }
}

/// One form's block storage: planar regions for every port.
#[derive(Clone)]
struct Arena {
    ins: Vec<(Vec<f32>, u16, bool)>,
    params: Vec<(Vec<f32>, u16, bool)>,
    outs: Vec<(Vec<f32>, u16)>,
    scalars: Vec<f32>,
    sink: Vec<u8>,
}

/// The value a param's port carries: a number, or a string's place among its options.
fn param_value(p: &Param) -> f32 {
    match p {
        Param::Num { value, .. } => value.first().copied().unwrap_or(0.0) as f32,
        Param::Bool { value } => *value as u8 as f32,
        Param::Str { value, options, .. } => options.as_ref().and_then(|o| o.iter().position(|x| x == value)).unwrap_or(0) as f32,
        Param::Pulse => 0.0,
    }
}

fn audio(a: &Args, entries: &[Entries], quiet: &str) -> Result<String, String> {
    let manifest = manifest(&a.node, &entries[0].describe)?;
    let mut defaults = manifest.default_params();
    for spec in &a.params {
        set_param(&mut defaults, spec)?;
    }
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut noise = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        ((seed >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 0.5
    };
    let wide = a.channels;
    let scalars: Vec<f32> = manifest.params.iter().map(|d| param_value(&defaults[d.group][d.name])).collect();
    let arena = Arena {
        ins: manifest.inputs.iter().map(|_| ((0..wide as usize * BLOCK).map(|_| noise()).collect(), wide, true)).collect(),
        params: scalars.iter().map(|v| (vec![*v; BLOCK], 1, false)).collect(),
        outs: Vec::new(),
        scalars: scalars.clone(),
        sink: Vec::new(),
    };
    let counts: Vec<u16> = arena.ins.iter().map(|(_, c, _)| *c).chain(arena.params.iter().map(|(_, c, _)| *c)).collect();
    let scalars64: Vec<f64> = scalars.iter().map(|v| *v as f64).collect();

    let mut nodes = Vec::new();
    let mut arenas = Vec::new();
    let mut last: Vec<Vec<u32>> = Vec::new();
    for e in entries {
        // SAFETY: the entry is the form's `goofi_audio_node`.
        let node = unsafe { Audio::new(e.entry)? };
        let mut outs = vec![1u16; manifest.outputs.len()];
        node.answer(|n, sink| unsafe {
            // SAFETY: every pointer addresses its stated count.
            (node.table.channels)(n, counts.as_ptr(), counts.len(), scalars64.as_ptr(), scalars64.len(), outs.as_mut_ptr(), outs.len(), sink, aabi::collect)
        })
        .map_err(|why| format!("channels: {why}"))?;
        // SAFETY: a live node.
        node.answer(|n, sink| unsafe { (node.table.prepare)(n, RATE, sink, aabi::collect) }).map_err(|why| format!("prepare: {why}"))?;
        let mut mine = arena.clone();
        mine.outs = outs.iter().map(|c| (vec![0.0; *c as usize * BLOCK], *c)).collect();
        let mut node = node;
        let mut got = Vec::new();
        for i in 0..CHECK {
            if !node.process(&mut mine) {
                return Err(format!("process: {}", String::from_utf8_lossy(&mine.sink)));
            }
            if i + 3 >= CHECK {
                got.extend(mine.outs.iter().flat_map(|(d, _)| d.iter().map(|x| x.to_bits())));
            }
        }
        last.push(got);
        nodes.push(node);
        arenas.push(mine);
    }
    let compared = |i: &usize| a.forms[*i].0 != "ctl";
    let check = match (0..last.len()).filter(compared).find(|i| last[*i] != last[0]) {
        None => format!("outputs of block {} to {CHECK} bit-equal ({} floats)", CHECK - 2, last[0].len()),
        Some(i) => format!("outputs DIFFER: form {i}"),
    };
    let mut forms: Vec<Timed<'_>> = nodes
        .iter_mut()
        .zip(arenas.iter_mut())
        .zip(&a.forms)
        .map(|((node, arena), (label, _, _))| Timed { label: label.clone(), more: label == "ctl", run: Box::new(move || node.process(arena) as usize), times: Vec::new() })
        .collect();
    let calls = measure(&mut forms, a.rounds, a.ms, a.per);
    Ok(summary(a, &check, entries, &forms, calls, quiet))
}

fn open_all(a: &Args, forms: &mut Forms) -> Result<Vec<Entries>, String> {
    let entry = match a.engine.as_str() {
        "signal" => "goofi_host_node",
        "audio" => "goofi_audio_node",
        other => return Err(format!("no engine {other}: signal or audio")),
    };
    let mut entries: Vec<Entries> = Vec::new();
    for (label, kind, path) in &a.forms {
        let e = forms.open(*kind, path, &a.rt, entry).map_err(|why| format!("form {label}: {why}"))?;
        if let Some(first) = entries.first() {
            if first.describe != e.describe {
                return Err(format!("form {label} describes another node than the first form"));
            }
        }
        entries.push(e);
    }
    Ok(entries)
}

/// The hot function of each form: the vtable's `process` (audio) or `call` (signal), its offset
/// from the base of the code that holds it, and the base. The image's own functions lie in its
/// range; a function of the runtime library lies outside it.
fn place(a: &Args, entries: &[Entries]) -> String {
    let mut out = Vec::new();
    for ((label, kind, _), e) in a.forms.iter().zip(entries) {
        // SAFETY: the entry answers the form's vtable.
        let hot = unsafe {
            match a.engine.as_str() {
                "signal" => (*std::mem::transmute::<*const u8, extern "C" fn() -> *const VTable>(e.entry)()).call as usize,
                _ => (*std::mem::transmute::<*const u8, extern "C" fn() -> *const aabi::VTable>(e.entry)()).process as usize,
            }
        };
        let holder = match kind {
            Kind::Lib => format!("library at base {:#x}, offset {:#x}", e.range.0, hot.wrapping_sub(e.range.0)),
            _ if (e.range.0..e.range.0 + e.range.1).contains(&hot) => format!("the image, offset {:#x}", hot - e.range.0),
            _ => format!("outside the image: runtime library at base {:#x}, offset {:#x}", system::base(hot as *const u8), hot.wrapping_sub(system::base(hot as *const u8))),
        };
        out.push(format!("WHERE {} {label}: hot function {hot:#x} in {holder}; image {:#x}+{:#x}", a.row, e.range.0, e.range.1));
    }
    out.join("\n")
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let answer = match args.split_first() {
        Some((mode, rest)) if mode == "row" || mode == "where" => parse(rest).and_then(|a| {
            let quiet = system::quiet(None);
            let mut forms = Forms { rt: None, images: Vec::new() };
            let entries = open_all(&a, &mut forms)?;
            let answer = match (mode.as_str(), a.engine.as_str()) {
                ("where", _) => Ok(place(&a, &entries)),
                (_, "signal") => signal(&a, &entries, &quiet),
                _ => audio(&a, &entries, &quiet),
            };
            // The images stay mapped until every node is dropped: the nodes were dropped inside.
            drop(forms);
            answer
        }),
        _ => Err("usage: speedbench row|where <runtime> signal|audio <type> [options]".into()),
    };
    match answer {
        Ok(line) => println!("{line}"),
        Err(why) => {
            println!("FAILED: {why}");
            std::process::exit(1);
        }
    }
}
