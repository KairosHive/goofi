//! The speed of one goofi node in two forms: today's library, which the system loads (a DLL, a
//! dylib or a shared object that cargo built with goofi's own profile), and the same node file as
//! objects that `objload` links in memory against the runtime library. Both forms get the same
//! request bytes through the node's real C entry (`goofi_sdk::node::abi::VTable::call` for a
//! signal node, `goofi_sdk::audio::abi::VTable::process` for an audio node).
//!
//!   objhost bench signal|audio <type> --lib <label> <file> --obj <label> <dir> [--rt <runtime>]
//!       [--obj <label> <dir> ...] [--obj-far <label> <dir> ...] [--obj-vcrt <label> <dir> ...]
//!       [--shape CxN] [--channels N]
//!       [--param group.name=value ...] [--per N] [--rounds N] [--ms N] [--row <name>]
//!       [--child <label> <dir> <bell> <mode> <confine> ...] [--cpus P,C]
//!
//! `--obj-far` (Windows): the objects at the loader's placement before round 5, within 1.75 GiB
//! of the runtime and no nearer by intent: on ARM64 every call into the runtime then goes through
//! a veneer. Each objects form adds its placement to the line: the stubs the image needed and its
//! distance from the runtime library in MiB.
//!
//! r5/Y: `--child` is a third form: the same objects linked in a child of this program, confined
//! at <confine> (`box`, `seccomp`, `landlock`, or `open` for none), called over the shared region
//! of `hop.rs` with the bell and mode given. Each call copies the request into the region and the
//! reply out of it, as goofi's exchange does. `--cpus P,C` pins this process to CPU P and every
//! child to CPU C.
//!
//! The first form is the reference. The first replies of every form are compared bit for bit
//! before any timing. Then `--rounds` rounds (at least 9): in each round every form runs the same
//! fixed number of calls, timed as one span; the order of the forms rotates from round to round.
//! The call count is set once from the reference so that one span lasts about `--ms`. `--per N`
//! divides every time by N (a node that does N accesses in one call). The answer is ONE line with
//! no address in it: for each form the median, min and max of the per-call times, the ratios of the
//! medians and of the minimums to the reference, the spread of each form, the machine's load, and
//! the verdict `steady` or `NOISY` (see `verdict`).

use std::ffi::{c_char, c_void, CStr};
use std::hint::black_box;
use std::time::Instant;

use goofi_codec::rpc::{self, Output, Response};
use goofi_core::node::NodeManifest;
use goofi_core::{Data, Meta, Param};
use goofi_sdk::audio::abi as aabi;
use goofi_sdk::audio::{BLOCK, MAX_PORTS};
use goofi_sdk::node::abi::{collect, Bytes, Ctx, Segments, VTable};

/// The fewest rounds a row may have: fewer cannot give a median with a spread beside it.
const MIN_ROUNDS: usize = 9;
/// Audio blocks every form runs before its outputs are compared: 2000 blocks are 2.7 s at 48 kHz,
/// so a delay line or a reverb tank is full.
const CHECK: usize = 2000;
const RATE: f64 = 48_000.0;

struct Args {
    engine: String,
    node: String,
    rt: Option<String>,
    forms: Vec<(String, Kind, String)>,
    params: Vec<String>,
    shape: (usize, usize),
    channels: u16,
    per: f64,
    rounds: usize,
    ms: f64,
    row: Option<String>,
    cpus: Option<(usize, usize)>,
}

#[derive(Clone, PartialEq)]
enum Kind {
    Lib,
    Obj,
    /// The objects at the placement before round 5 (`objload::Image::load_far`).
    ObjFar,
    /// The objects with the memory functions of `vcruntime140.dll` (`objload::Runtime::open_memory`).
    ObjVcrt,
    /// The objects in a confined child: bell, mode, confinement.
    Child(String, String, String),
}

fn parse(args: &[&str]) -> Result<Args, String> {
    let [engine, node, rest @ ..] = args else {
        return Err("usage: objhost bench signal|audio <type> --lib <label> <file> --obj <label> <dir> --rt <runtime> [options]".into());
    };
    let mut a = Args {
        engine: engine.to_string(),
        node: node.to_string(),
        rt: None,
        forms: Vec::new(),
        params: Vec::new(),
        shape: (32, 1024),
        channels: 1,
        per: 1.0,
        rounds: MIN_ROUNDS,
        ms: 100.0,
        row: None,
        cpus: None,
    };
    let mut it = rest.iter();
    let mut next = |what: &str| it.next().map(|s| s.to_string()).ok_or_else(|| format!("{what} needs a value"));
    while let Ok(flag) = next("") {
        match flag.as_str() {
            "--lib" | "--obj" | "--obj-far" | "--obj-vcrt" => {
                let kind = match flag.as_str() {
                    "--lib" => Kind::Lib,
                    "--obj" => Kind::Obj,
                    "--obj-vcrt" => Kind::ObjVcrt,
                    _ => Kind::ObjFar,
                };
                let label = next(&flag)?;
                a.forms.push((label, kind, next(&flag)?));
            }
            "--child" => {
                let label = next(&flag)?;
                let dir = next(&flag)?;
                let kind = Kind::Child(next(&flag)?, next(&flag)?, next(&flag)?);
                a.forms.push((label, kind, dir));
            }
            "--cpus" => {
                let text = next("--cpus")?;
                let (p, c) = text.split_once(',').ok_or("--cpus P,C")?;
                a.cpus = Some((p.parse().map_err(|_| "--cpus P")?, c.parse().map_err(|_| "--cpus C")?));
            }
            "--rt" => a.rt = Some(next("--rt")?),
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
            "--row" => a.row = Some(next("--row")?),
            other => return Err(format!("unknown option {other}")),
        }
    }
    if a.forms.len() < 2 {
        return Err("give at least two forms (--lib and --obj)".into());
    }
    if a.rounds < MIN_ROUNDS {
        return Err(format!("at least {MIN_ROUNDS} rounds"));
    }
    if a.per < 1.0 {
        return Err("--per is at least 1".into());
    }
    Ok(a)
}

/// The entries of one form of the node, wherever its code is.
struct Entries {
    describe: String,
    entry: *const u8,
    /// Objects: the stubs the image needed and its distance from the runtime library.
    placement: Option<String>,
    /// A form in a child: its end of the region and the child.
    remote: Option<Remote>,
}

/// A form's symbol lookup: the system's for a library, the image's for objects.
type Find<'a> = Box<dyn Fn(&str) -> Option<*const u8> + 'a>;

/// Every form keeps its code mapped for the process, as goofi keeps a loaded library.
struct Forms {
    rt: Option<objload::Runtime>,
    /// The runtime of the `--obj-vcrt` forms.
    rt_vcrt: Option<objload::Runtime>,
    images: Vec<objload::Image>,
}

impl Forms {
    fn open(&mut self, kind: &Kind, path: &str, rt: Option<&str>, entry: &str, engine: &str, cpus: Option<(usize, usize)>) -> Result<Entries, String> {
        if let Kind::Child(bell, mode, level) = kind {
            let rt = rt.ok_or("a --child form needs --rt <runtime library>")?;
            let remote = Remote::spawn(engine, rt, path, bell, mode, level, cpus.map(|c| c.1))?;
            return Ok(Entries { describe: remote.describe.clone(), entry: std::ptr::null(), placement: None, remote: Some(remote) });
        }
        let mut placement = None;
        let find: Find<'_> = match kind {
            Kind::Lib => {
                let lib = system::open(path)?;
                Box::new(move |name| system::symbol(lib, name))
            }
            Kind::Child(..) => unreachable!("handled above"),
            Kind::Obj | Kind::ObjFar | Kind::ObjVcrt => {
                let rt = rt.ok_or("an --obj form needs --rt <runtime library>")?;
                let slot = if *kind == Kind::ObjVcrt { &mut self.rt_vcrt } else { &mut self.rt };
                if slot.is_none() {
                    let opened = if *kind == Kind::ObjVcrt { vcrt(rt) } else { objload::Runtime::open(&[rt]) };
                    *slot = Some(opened.map_err(|e| format!("the runtime library: {e}"))?);
                }
                let files = read(path)?;
                let slices: Vec<&[u8]> = files.iter().map(|f| &**f).collect();
                let rt = slot.as_ref().expect("opened above");
                let image = match kind {
                    Kind::ObjFar => far(&slices, rt),
                    _ => objload::Image::load(&slices, rt),
                }
                .map_err(|e| format!("the link in memory: {e}"))?;
                let from = rt.symbol("goofi_rt_c_symbol").map(|a| (a as usize).abs_diff(image.range().0) >> 20);
                placement = Some(format!("{} stubs, {} MiB from the runtime", image.stats().stubs, from.map_or("?".into(), |m| m.to_string())));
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
        Ok(Entries { describe, entry: find(entry).ok_or_else(|| format!("no `{entry}`"))?, placement, remote: None })
    }
}

/// The objects at the placement before round 5: Windows only, where the loader keeps it.
#[cfg(windows)]
fn far(slices: &[&[u8]], rt: &objload::Runtime) -> Result<objload::Image, String> {
    objload::Image::load_far(slices, rt)
}

#[cfg(not(windows))]
fn far(_: &[&[u8]], _: &objload::Runtime) -> Result<objload::Image, String> {
    Err("--obj-far is a Windows form: the placement it keeps is the COFF loader's".into())
}

/// The runtime with the memory functions of `vcruntime140.dll`: Windows only.
#[cfg(windows)]
fn vcrt(rt: &str) -> Result<objload::Runtime, String> {
    objload::Runtime::open_memory(&[rt])
}

#[cfg(not(windows))]
fn vcrt(_: &str) -> Result<objload::Runtime, String> {
    Err("--obj-vcrt is a Windows form: the C runtime library it names is that of Visual C++".into())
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
}

/// The machine's load as this platform tells it, for the line beside each ratio.
mod load {
    pub struct Probe {
        #[cfg(windows)]
        times: (u64, u64),
    }

    #[cfg(unix)]
    pub fn start() -> Probe {
        Probe {}
    }

    #[cfg(unix)]
    impl Probe {
        /// The 1, 5 and 15 minute load averages and the number of CPUs the system reports.
        pub fn end(self) -> String {
            let mut avg = [0f64; 3];
            // SAFETY: `avg` holds three doubles.
            let n = unsafe { libc::getloadavg(avg.as_mut_ptr(), 3) };
            // SAFETY: sysconf reads a number.
            let cpus = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) };
            match n {
                3 => format!("load average {:.2} {:.2} {:.2} on {cpus} CPUs (this row is 1 CPU)", avg[0], avg[1], avg[2]),
                _ => format!("load average unknown on {cpus} CPUs"),
            }
        }
    }

    #[cfg(windows)]
    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[cfg(windows)]
    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemTimes(idle: *mut FileTime, kernel: *mut FileTime, user: *mut FileTime) -> i32;
    }

    /// Idle time and all time of every CPU since boot (kernel time includes idle time).
    #[cfg(windows)]
    fn times() -> (u64, u64) {
        let (mut idle, mut kernel, mut user) = (FileTime::default(), FileTime::default(), FileTime::default());
        // SAFETY: three writable FILETIMEs.
        if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
            return (0, 0);
        }
        let v = |t: &FileTime| (t.high as u64) << 32 | t.low as u64;
        (v(&idle), v(&kernel) + v(&user))
    }

    #[cfg(windows)]
    pub fn start() -> Probe {
        Probe { times: times() }
    }

    #[cfg(windows)]
    impl Probe {
        /// How busy all CPUs were during the row; this row's own thread is one CPU of them.
        pub fn end(self) -> String {
            let (idle, all) = times();
            let cpus = std::thread::available_parallelism().map_or(0, |n| n.get());
            let (di, da) = (idle.saturating_sub(self.times.0), all.saturating_sub(self.times.1));
            match da {
                0 => format!("cpu busy unknown on {cpus} CPUs"),
                _ => format!("cpu busy {:.0}% of {cpus} CPUs during the row (this row is 1 CPU)", 100.0 * (1.0 - di as f64 / da as f64)),
            }
        }
    }
}

/// One form's timed calls: what one call is, and the per-call times of each round.
struct Timed<'a> {
    label: String,
    run: Box<dyn FnMut() -> usize + 'a>,
    times: Vec<f64>,
}

fn median(v: &[f64]) -> f64 {
    let mut v = v.to_vec();
    v.sort_by(|a, b| a.total_cmp(b));
    let n = v.len();
    if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 }
}

fn min(v: &[f64]) -> f64 {
    v.iter().copied().fold(f64::INFINITY, f64::min)
}

fn max(v: &[f64]) -> f64 {
    v.iter().copied().fold(0.0, f64::max)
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
    while n < 3 || (t.elapsed().as_secs_f64() < ms / 5000.0 && n < 10_000_000) {
        black_box((reference.run)());
        n += 1;
    }
    let once = t.elapsed().as_secs_f64() / n as f64;
    let calls = ((ms / 1000.0 / once) as usize).clamp(3, 50_000_000);
    for round in 0..rounds {
        for k in 0..forms.len() {
            let f = &mut forms[(k + round) % forms.len()];
            let t = Instant::now();
            for _ in 0..calls {
                black_box((f.run)());
            }
            f.times.push(t.elapsed().as_nanos() as f64 / calls as f64 / per);
        }
    }
    calls
}

/// `steady` or `NOISY`. NOISY: a form's spread ((max - min) / median) is over 10 %, or the ratio
/// of the minimums differs from the ratio of the medians by more than 3 %. On a shared machine a
/// NOISY row's ratio is not evidence either way; repeat it, or read the ratio of the minimums.
fn verdict(forms: &[Timed<'_>]) -> &'static str {
    let (rm, rn) = (median(&forms[0].times), min(&forms[0].times));
    let noisy = forms.iter().any(|f| {
        let spread = (max(&f.times) - min(&f.times)) / median(&f.times);
        let by_median = median(&f.times) / rm;
        let by_min = min(&f.times) / rn;
        spread > 0.10 || (by_min / by_median - 1.0).abs() > 0.03
    });
    if noisy { "NOISY" } else { "steady" }
}

fn summary(a: &Args, row: &str, check: &str, placements: &[Option<String>], forms: &[Timed<'_>], calls: usize, load: String) -> String {
    let unit = if a.per > 1.0 { "ns per access" } else { "ns per call" };
    let (rm, rn) = (median(&forms[0].times), min(&forms[0].times));
    let each: Vec<String> = forms
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let (md, lo, hi) = (median(&f.times), min(&f.times), max(&f.times));
            let spread = 100.0 * (hi - lo) / md;
            let ratio = if i == 0 { "reference".to_string() } else { format!("ratio {:.3} (of minimums {:.3})", md / rm, lo / rn) };
            format!("{} median {} min {} max {} spread {spread:.1}% {ratio}", f.label, num(md), num(lo), num(hi))
        })
        .collect();
    let placed: Vec<String> = forms.iter().zip(placements).filter_map(|(f, p)| Some(format!("{} {}", f.label, p.as_ref()?))).collect();
    let placed = match placed.is_empty() {
        true => String::new(),
        false => format!(" :: placement: {}", placed.join(", ")),
    };
    format!(
        "row {row} :: {unit}: {} :: {} rounds of {calls} calls each, order rotating :: {check}{placed} :: {load} :: {}",
        each.join(" | "),
        a.rounds,
        verdict(forms)
    )
}

/// A time with the digits that mean something: 4 significant digits, no exponent.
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

    fn call(&mut self, now: f64, request: &[&[u8]]) -> Vec<u8> {
        let runs: Vec<Bytes> = request.iter().map(|r| Bytes::of(r)).collect();
        let mut reply: Vec<u8> = Vec::new();
        // SAFETY: a live node of this vtable; the segments and the sink live through the call.
        unsafe { (self.table.call)(self.node, Ctx { now }, Segments::of(&runs), (&mut reply as *mut Vec<u8>).cast(), collect) };
        reply
    }
}

impl Drop for Signal {
    fn drop(&mut self) {
        // SAFETY: the node came from this vtable's `create`.
        unsafe { (self.table.destroy)(self.node) }
    }
}

fn signal(a: &Args, entries: Vec<Entries>) -> Result<String, String> {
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

    let placements: Vec<Option<String>> = entries.iter().map(|e| e.placement.clone()).collect();
    let mut nodes = Vec::new();
    let mut first: Vec<Vec<u8>> = Vec::new();
    for e in entries {
        let mut node = match e.remote {
            Some(r) => SigNode::Remote(r),
            // SAFETY: the entry is the form's `goofi_host_node`.
            None => SigNode::Local(unsafe { Signal::new(e.entry)? }),
        };
        outputs(&node.call(0.0, &[&setup])).map_err(|why| format!("the setup: {why}"))?;
        let reply = node.call(1.0, &segments);
        outputs(&reply)?;
        first.push(reply);
        nodes.push(node);
    }
    let check = match first.iter().position(|r| *r != first[0]) {
        None => format!("first replies bit-equal ({} bytes)", first[0].len()),
        Some(i) => {
            let (r, o) = (outputs(&first[0])?, outputs(&first[i])?);
            let worst = r.iter().flatten().zip(o.iter().flatten()).map(|(x, y)| (x - y).abs()).fold(0f32, f32::max);
            format!("first replies DIFFER: form {i} has {} bytes against {}, largest difference {worst:e}", first[i].len(), first[0].len())
        }
    };

    let probe = load::start();
    let segments = &segments;
    let mut forms: Vec<Timed<'_>> = nodes
        .iter_mut()
        .zip(&a.forms)
        .map(|(node, (label, _, _))| {
            let mut now = 1.0;
            Timed {
                label: label.clone(),
                run: Box::new(move || {
                    now += 0.01;
                    node.call(now, segments).len()
                }),
                times: Vec::new(),
            }
        })
        .collect();
    let calls = measure(&mut forms, a.rounds, a.ms, a.per);
    let row = a.row.clone().unwrap_or_else(|| format!("{} {}x{}", a.node, a.shape.0, a.shape.1));
    Ok(summary(a, &row, &check, &placements, &forms, calls, probe.end()))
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

    fn process(&mut self, arena: &mut Arena) -> Result<(), String> {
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
        // SAFETY: a live node; every descriptor addresses `channels * BLOCK` floats of `arena`.
        self.answer(|node, sink| unsafe { (self.table.process)(node, &desc, sink, aabi::collect) })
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

fn audio(a: &Args, entries: Vec<Entries>) -> Result<String, String> {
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
    let mut arena = Arena {
        ins: manifest.inputs.iter().map(|_| ((0..wide as usize * BLOCK).map(|_| noise()).collect(), wide, true)).collect(),
        params: scalars.iter().map(|v| (vec![*v; BLOCK], 1, false)).collect(),
        outs: Vec::new(),
        scalars: scalars.clone(),
    };
    let counts: Vec<u16> = arena.ins.iter().map(|(_, c, _)| *c).chain(arena.params.iter().map(|(_, c, _)| *c)).collect();
    let scalars64: Vec<f64> = scalars.iter().map(|v| *v as f64).collect();

    let placements: Vec<Option<String>> = entries.iter().map(|e| e.placement.clone()).collect();
    let mut nodes = Vec::new();
    let mut arenas = Vec::new();
    let mut last: Vec<Vec<u32>> = Vec::new();
    for e in entries {
        let mut node = match e.remote {
            Some(r) => AudNode::Remote(r),
            // SAFETY: the entry is the form's `goofi_audio_node`.
            None => AudNode::Local(unsafe { Audio::new(e.entry)? }),
        };
        let mut outs = vec![1u16; manifest.outputs.len()];
        node.channels(&counts, &scalars64, &mut outs).map_err(|why| format!("channels: {why}"))?;
        node.prepare(RATE).map_err(|why| format!("prepare: {why}"))?;
        let mut mine = arena.clone();
        mine.outs = outs.iter().map(|c| (vec![0.0; *c as usize * BLOCK], *c)).collect();
        let mut got = Vec::new();
        for i in 0..CHECK {
            node.process(&mut mine)?;
            if i + 3 >= CHECK {
                got.extend(mine.outs.iter().flat_map(|(d, _)| d.iter().map(|x| x.to_bits())));
            }
        }
        last.push(got);
        nodes.push(node);
        arenas.push(mine);
    }
    arena.outs.clear();
    let check = match last.iter().position(|o| *o != last[0]) {
        None => format!("outputs of block {} to {CHECK} bit-equal ({} floats)", CHECK - 2, last[0].len()),
        Some(i) => {
            let worst = last[0].iter().zip(&last[i]).map(|(x, y)| (f32::from_bits(*x) - f32::from_bits(*y)).abs()).fold(0f32, f32::max);
            format!("outputs DIFFER: form {i}, largest difference {worst:e}")
        }
    };

    let probe = load::start();
    let mut forms: Vec<Timed<'_>> = nodes
        .iter_mut()
        .zip(arenas.iter_mut())
        .zip(&a.forms)
        .map(|((node, arena), (label, _, _))| Timed {
            label: label.clone(),
            run: Box::new(move || match node.process(arena) {
                Ok(()) => 1,
                Err(_) => 0,
            }),
            times: Vec::new(),
        })
        .collect();
    let calls = measure(&mut forms, a.rounds, a.ms, a.per);
    let row = a.row.clone().unwrap_or_else(|| format!("{} {}ch", a.node, a.channels));
    Ok(summary(a, &row, &check, &placements, &forms, calls, probe.end()))
}

pub fn main(args: &[&str]) -> Result<String, String> {
    let a = parse(args)?;
    let entry = match a.engine.as_str() {
        "signal" => "goofi_host_node",
        "audio" => "goofi_audio_node",
        other => return Err(format!("no engine {other}: signal or audio")),
    };
    if let Some((p, _)) = a.cpus {
        crate::confine::pin(p)?;
    }
    let mut forms = Forms { rt: None, rt_vcrt: None, images: Vec::new() };
    let mut entries = Vec::new();
    for (label, kind, path) in &a.forms {
        let e = forms.open(kind, path, a.rt.as_deref(), entry, &a.engine, a.cpus).map_err(|why| format!("form {label}: {why}"))?;
        if let Some(first) = entries.first().map(|f: &Entries| &f.describe) {
            if *first != e.describe {
                return Err(format!("form {label} describes another node than the first form"));
            }
        }
        entries.push(e);
    }
    let answer = match entry {
        "goofi_host_node" => signal(&a, entries),
        _ => audio(&a, entries),
    };
    // The images stay mapped until every node is dropped: the nodes were dropped inside.
    drop(forms);
    answer
}

// ---- r5/Y: the same node in a confined child ----

use crate::hop;

/// The bench child's own ops, above those of `hop.rs`.
const OP_SIG_CALL: u32 = 16;
const OP_AUD_CHANNELS: u32 = 17;
const OP_AUD_PREPARE: u32 = 18;
const OP_AUD_PROCESS: u32 = 19;

/// Each area of a child's region: a 32x1024 frame and its reply fit many times over.
const AREA: usize = 8 << 20;

/// A form whose node runs in a confined child.
struct Remote {
    chan: hop::Channel,
    child: crate::confine::Proc,
    describe: String,
}

impl Remote {
    fn spawn(engine: &str, rt: &str, dir: &str, bell: &str, mode: &str, level: &str, cpu: Option<usize>) -> Result<Remote, String> {
        let level = crate::confine::Level::parse(level)?;
        let mut ends = hop::ends(bell, hop::Mode::parse(mode)?, AREA)?;
        let mut args = vec!["bench-child".to_string(), engine.to_string(), level.arg().to_string(), rt.to_string()];
        args.append(&mut ends.child_args);
        if let Some(c) = cpu {
            args.push(c.to_string());
        }
        let mut child = crate::confine::spawn(&args, level, &ends.inherit)?;
        let mut chan = ends.parent;
        let said = crate::confine::send_objects(&mut chan, dir, &mut || child.alive())?;
        // HELLO answers `<confinement>\n<describe>`.
        let (confined, describe) = said.split_once('\n').ok_or("the child's HELLO has no description")?;
        eprintln!("bench child ({level:?}, {bell}, {mode}): {confined}");
        Ok(Remote { chan, child, describe: describe.to_string() })
    }

    fn ask(&mut self, op: u32, len: usize) -> Result<Vec<u8>, String> {
        let child = &mut self.child;
        let (status, len) = self.chan.ask(op, len, &mut || child.alive())?;
        let reply = self.chan.region.take_rep(len)?;
        match status {
            0 => Ok(reply),
            _ => Err(String::from_utf8_lossy(&reply).into_owned()),
        }
    }

    fn put(&self, at: usize, bytes: &[u8]) -> Result<(), String> {
        self.chan.region.put_req(at, bytes)
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        let child = &mut self.child;
        let _ = self.chan.ask(hop::OP_QUIT, 0, &mut || child.alive());
    }
}

enum SigNode {
    Local(Signal),
    Remote(Remote),
}

impl SigNode {
    fn call(&mut self, now: f64, request: &[&[u8]]) -> Vec<u8> {
        match self {
            SigNode::Local(s) => s.call(now, request),
            SigNode::Remote(r) => {
                // [f64 now][u32 n][u32 len]...[bytes]
                let mut at = 0;
                let mut head = now.to_le_bytes().to_vec();
                head.extend((request.len() as u32).to_le_bytes());
                for seg in request {
                    head.extend((seg.len() as u32).to_le_bytes());
                }
                let ok = r.put(0, &head).is_ok() && {
                    at += head.len();
                    request.iter().all(|seg| {
                        let ok = r.put(at, seg).is_ok();
                        at += seg.len();
                        ok
                    })
                };
                if !ok {
                    return rpc::encode_error_response("the request does not fit the region");
                }
                r.ask(OP_SIG_CALL, at).unwrap_or_else(|e| rpc::encode_error_response(&format!("the child: {e}")))
            }
        }
    }
}

enum AudNode {
    Local(Audio),
    Remote(Remote),
}

impl AudNode {
    fn channels(&mut self, counts: &[u16], scalars: &[f64], outs: &mut [u16]) -> Result<(), String> {
        match self {
            AudNode::Local(node) => node.answer(|n, sink| unsafe {
                // SAFETY: every pointer addresses its stated count.
                (node.table.channels)(n, counts.as_ptr(), counts.len(), scalars.as_ptr(), scalars.len(), outs.as_mut_ptr(), outs.len(), sink, aabi::collect)
            }),
            AudNode::Remote(r) => {
                let mut req = (counts.len() as u32).to_le_bytes().to_vec();
                req.extend(counts.iter().flat_map(|c| (*c as u32).to_le_bytes()));
                req.extend((scalars.len() as u32).to_le_bytes());
                req.extend(scalars.iter().flat_map(|v| v.to_le_bytes()));
                req.extend((outs.len() as u32).to_le_bytes());
                r.put(0, &req)?;
                let reply = r.ask(OP_AUD_CHANNELS, req.len())?;
                for (o, c) in outs.iter_mut().zip(reply.chunks_exact(2)) {
                    *o = u16::from_le_bytes([c[0], c[1]]);
                }
                Ok(())
            }
        }
    }

    fn prepare(&mut self, rate: f64) -> Result<(), String> {
        match self {
            // SAFETY: a live node.
            AudNode::Local(node) => node.answer(|n, sink| unsafe { (node.table.prepare)(n, rate, sink, aabi::collect) }),
            AudNode::Remote(r) => {
                r.put(0, &rate.to_le_bytes())?;
                r.ask(OP_AUD_PREPARE, 8).map(|_| ())
            }
        }
    }

    /// One block. The child form copies the ports in and the outputs out each call.
    fn process(&mut self, arena: &mut Arena) -> Result<(), String> {
        match self {
            AudNode::Local(node) => node.process(arena),
            AudNode::Remote(r) => {
                let mut head: Vec<u8> = Vec::with_capacity(256);
                for n in [arena.ins.len(), arena.params.len(), arena.outs.len(), arena.scalars.len()] {
                    head.extend((n as u32).to_le_bytes());
                }
                for (_, c, w) in arena.ins.iter().chain(arena.params.iter()) {
                    head.extend(c.to_le_bytes());
                    head.extend([*w as u8, 0]);
                }
                for (_, c) in &arena.outs {
                    head.extend(c.to_le_bytes());
                    head.extend([0, 0]);
                }
                head.extend(arena.scalars.iter().flat_map(|v| v.to_le_bytes()));
                r.put(0, &head)?;
                let mut at = head.len();
                for (d, _, _) in arena.ins.iter().chain(arena.params.iter()) {
                    // SAFETY: plain floats viewed as bytes.
                    let bytes = unsafe { std::slice::from_raw_parts(d.as_ptr().cast::<u8>(), d.len() * 4) };
                    r.put(at, bytes)?;
                    at += bytes.len();
                }
                let child = &mut r.child;
                let (status, len) = r.chan.ask(OP_AUD_PROCESS, at, &mut || child.alive())?;
                if status != 0 {
                    return Err(String::from_utf8_lossy(&r.chan.region.take_rep(len)?).into_owned());
                }
                let want: usize = arena.outs.iter().map(|(d, _)| d.len() * 4).sum();
                if len != want {
                    return Err(format!("the child answered {len} bytes of outputs, not {want}"));
                }
                let mut from = r.chan.region.rep() as *const u8;
                for (d, _) in arena.outs.iter_mut() {
                    // SAFETY: `want` bytes of the reply area, checked against the length above.
                    unsafe {
                        std::ptr::copy_nonoverlapping(from, d.as_mut_ptr().cast::<u8>(), d.len() * 4);
                        from = from.add(d.len() * 4);
                    }
                }
                Ok(())
            }
        }
    }
}

/// A sink that writes the node's reply straight into the reply area.
struct AreaSink {
    base: *mut u8,
    cap: usize,
    len: usize,
    over: bool,
}

unsafe extern "C" fn area_write(sink: *mut c_void, bytes: goofi_sdk::node::abi::Bytes) {
    let s = &mut *(sink as *mut AreaSink);
    if s.len + bytes.len > s.cap {
        s.over = true;
        return;
    }
    std::ptr::copy_nonoverlapping(bytes.ptr, s.base.add(s.len), bytes.len);
    s.len += bytes.len;
}

fn u32_at(b: &[u8], at: usize) -> Result<u32, String> {
    b.get(at..at + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap())).ok_or_else(|| "a short request".into())
}

/// The node a child holds.
enum Held {
    Signal(Signal),
    Audio(Audio),
}

/// `objhost bench-child <engine> <confine> <runtime> <region> <bell> <mode> [cpu]`: open the
/// runtime, confine, take the objects (HELLO), link them inside the confinement, and serve.
pub fn child(args: &[&str]) -> Result<String, String> {
    let [engine, level, rt, region, bell, mode, rest @ ..] = args else {
        return Err("usage: objhost bench-child <engine> <confine> <runtime> <region> <bell> <mode> [cpu]".into());
    };
    if let [cpu] = rest {
        crate::confine::pin(cpu.parse().map_err(|_| "a cpu")?)?;
    }
    let mut chan = hop::child_end(region, bell, mode)?;
    let rt = objload::Runtime::open(&[rt]).map_err(|e| format!("the runtime library: {e}"));
    let heap = keep_heap();
    let applied = crate::confine::enter(crate::confine::Level::parse(level)?, &crate::confine::keep_of(bell)).map(|a| format!("{a} :: {heap}"));
    let (op, len) = chan.next()?;
    if op != hop::OP_HELLO {
        return Err(format!("the first request was op {op}"));
    }
    let mut keep: Option<objload::Image> = None;
    let made = (|| -> Result<(String, Held), String> {
        let applied = applied?;
        let rt = rt?;
        // SAFETY: `len` bytes of the request area, checked by `next`.
        let req = unsafe { std::slice::from_raw_parts(chan.region.req(), len) };
        let objects = crate::confine::unpack(req)?;
        let image = objload::Image::load(&objects, &rt).map_err(|e| format!("the link in memory: {e}"))?;
        let describe = image.symbol("goofi_describe").ok_or("no `goofi_describe`")?;
        // SAFETY: `goofi_describe` is `extern "C" fn() -> *const c_char` in every goofi node.
        let describe = unsafe { CStr::from_ptr(std::mem::transmute::<*const u8, extern "C" fn() -> *const c_char>(describe)()) }.to_string_lossy().into_owned();
        let held = match *engine {
            // SAFETY: the entries `entries!` defines.
            "signal" => Held::Signal(unsafe { Signal::new(image.symbol("goofi_host_node").ok_or("no `goofi_host_node`")?)? }),
            _ => Held::Audio(unsafe { Audio::new(image.symbol("goofi_audio_node").ok_or("no `goofi_audio_node`")?)? }),
        };
        keep = Some(image);
        // The runtime stays open for the process: the image's code calls into it.
        std::mem::forget(rt);
        Ok((format!("{applied}\n{describe}"), held))
    })();
    let mut held = match made {
        Ok((text, held)) => {
            chan.reply_text(0, &text)?;
            held
        }
        Err(text) => {
            chan.reply_text(1, &text)?;
            return Err(text);
        }
    };
    hop::serve(&mut chan, |region, op, len| {
        // SAFETY: `len` bytes of the request area, checked by `next`.
        let req = unsafe { std::slice::from_raw_parts(region.req(), len) };
        let fail = |text: String| {
            let b = &text.as_bytes()[..text.len().min(region.cap())];
            let _ = region.put_rep(0, b);
            (1, b.len())
        };
        match (&mut held, op) {
            (Held::Signal(node), OP_SIG_CALL) => {
                let parse = || -> Result<(f64, Vec<goofi_sdk::node::abi::Bytes>), String> {
                    let now = f64::from_le_bytes(req.get(..8).ok_or("a short request")?.try_into().unwrap());
                    let n = u32_at(req, 8)? as usize;
                    let mut at = 12 + 4 * n;
                    let mut runs = Vec::with_capacity(n);
                    for i in 0..n {
                        let l = u32_at(req, 12 + 4 * i)? as usize;
                        runs.push(Bytes::of(req.get(at..at + l).ok_or("a segment past the request's end")?));
                        at += l;
                    }
                    Ok((now, runs))
                };
                match parse() {
                    Err(e) => fail(e),
                    Ok((now, runs)) => {
                        let mut sink = AreaSink { base: region.rep(), cap: region.cap(), len: 0, over: false };
                        // SAFETY: a live node; the segments point into the request area, which
                        // the parent does not write until this call is answered.
                        unsafe { (node.table.call)(node.node, Ctx { now }, Segments::of(&runs), (&mut sink as *mut AreaSink).cast(), area_write) };
                        match sink.over {
                            true => fail("the reply does not fit the region".into()),
                            false => (0, sink.len),
                        }
                    }
                }
            }
            (Held::Audio(node), OP_AUD_CHANNELS) => {
                let parse = || -> Result<(Vec<u16>, Vec<f64>, usize), String> {
                    let n = u32_at(req, 0)? as usize;
                    let counts = (0..n).map(|i| u32_at(req, 4 + 4 * i).map(|c| c as u16)).collect::<Result<Vec<_>, _>>()?;
                    let at = 4 + 4 * n;
                    let m = u32_at(req, at)? as usize;
                    let scalars = (0..m).map(|i| req.get(at + 4 + 8 * i..at + 12 + 8 * i).map(|b| f64::from_le_bytes(b.try_into().unwrap())).ok_or("a short request")).collect::<Result<Vec<_>, _>>()?;
                    Ok((counts, scalars, u32_at(req, at + 4 + 8 * m)? as usize))
                };
                match parse() {
                    Err(e) => fail(e),
                    Ok((counts, scalars, n_outs)) => {
                        let mut outs = vec![1u16; n_outs];
                        let r = node.answer(|n, sink| unsafe {
                            // SAFETY: every pointer addresses its stated count.
                            (node.table.channels)(n, counts.as_ptr(), counts.len(), scalars.as_ptr(), scalars.len(), outs.as_mut_ptr(), outs.len(), sink, aabi::collect)
                        });
                        match r {
                            Err(e) => fail(e),
                            Ok(()) => {
                                let bytes: Vec<u8> = outs.iter().flat_map(|c| c.to_le_bytes()).collect();
                                let _ = region.put_rep(0, &bytes);
                                (0, bytes.len())
                            }
                        }
                    }
                }
            }
            (Held::Audio(node), OP_AUD_PREPARE) => match req.get(..8) {
                None => fail("a short request".into()),
                // SAFETY: a live node.
                Some(b) => match node.answer(|n, sink| unsafe { (node.table.prepare)(n, f64::from_le_bytes(b.try_into().unwrap()), sink, aabi::collect) }) {
                    Ok(()) => (0, 0),
                    Err(e) => fail(e),
                },
            },
            (Held::Audio(node), OP_AUD_PROCESS) => match process_in_area(node, region, req) {
                Ok(len) => (0, len),
                Err(e) => fail(e),
            },
            (_, op) => fail(format!("op {op} is not for this node")),
        }
    })?;
    drop(held);
    drop(keep);
    Ok(String::new())
}

/// One block in the child: the ports are read where they lie in the request area, the outputs
/// are written into the reply area.
fn process_in_area(node: &mut Audio, region: &hop::Region, req: &[u8]) -> Result<usize, String> {
    const NONE: aabi::PortDesc = aabi::PortDesc { data: std::ptr::null(), channels: 0, wired: false };
    let (n_ins, n_params, n_outs, n_scalars) = (u32_at(req, 0)? as usize, u32_at(req, 4)? as usize, u32_at(req, 8)? as usize, u32_at(req, 12)? as usize);
    if n_ins > MAX_PORTS || n_params > MAX_PORTS || n_outs > MAX_PORTS {
        return Err("more ports than an audio node has".into());
    }
    let port = |i: usize| -> Result<(u16, bool), String> { Ok((u32_at(req, 16 + 4 * i)? as u16, req[16 + 4 * i + 2] != 0)) };
    let mut at = 16 + 4 * (n_ins + n_params + n_outs);
    let scalars = req.get(at..at + 4 * n_scalars).ok_or("a short request")?.as_ptr().cast::<f32>();
    at += 4 * n_scalars;
    let base = req.as_ptr();
    let mut ins = [NONE; MAX_PORTS];
    let mut params = [NONE; MAX_PORTS];
    for i in 0..n_ins + n_params {
        let (channels, wired) = port(i)?;
        let len = channels as usize * BLOCK * 4;
        if at + len > req.len() {
            return Err("a port past the request's end".into());
        }
        // SAFETY: inside the request, checked above; 4-aligned (the header is whole words).
        let d = aabi::PortDesc { data: unsafe { base.add(at) }.cast(), channels, wired };
        if i < n_ins { ins[i] = d } else { params[i - n_ins] = d }
        at += len;
    }
    let mut outs: [aabi::OutDesc; MAX_PORTS] = std::array::from_fn(|_| aabi::OutDesc { data: std::ptr::null_mut(), channels: 0 });
    let mut out_at = 0usize;
    for (i, o) in outs.iter_mut().enumerate().take(n_outs) {
        let channels = port(n_ins + n_params + i)?.0;
        let len = channels as usize * BLOCK * 4;
        if out_at + len > region.cap() {
            return Err("the outputs do not fit the region".into());
        }
        // SAFETY: inside the reply area, checked above.
        *o = aabi::OutDesc { data: unsafe { region.rep().add(out_at) }.cast(), channels };
        out_at += len;
    }
    let desc = aabi::BlockDesc { ins: ins.as_ptr(), n_ins, outs: outs.as_ptr(), n_outs, params: params.as_ptr(), n_params, scalars, n_scalars };
    // SAFETY: a live node; every descriptor addresses `channels * BLOCK` floats of the region.
    node.answer(|n, sink| unsafe { (node.table.process)(n, &desc, sink, aabi::collect) })?;
    Ok(out_at)
}

/// glibc gives the top of the heap back after each free above 128 KiB and maps each block above
/// 128 KiB on its own: in a child that serves one node, every call of a node that allocates a
/// frame then faults its pages in again (measured: Filter 32x1024, 2500 `brk` calls in one row).
/// The child keeps its heap. `GOOFI_CHILD_HEAP=default` is the broken variant.
fn keep_heap() -> &'static str {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        if std::env::var("GOOFI_CHILD_HEAP").as_deref() == Ok("default") {
            return "heap: glibc default";
        }
        // SAFETY: mallopt with integer arguments, before this process allocates in a loop.
        unsafe {
            libc::mallopt(libc::M_TRIM_THRESHOLD, 256 << 20);
            libc::mallopt(libc::M_MMAP_THRESHOLD, 32 << 20);
        }
        "heap: kept (trim 256 MiB, map 32 MiB)"
    }
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    "heap: system default"
}
