//! A node whose dependencies hold C code, compiled to objects by goofi's C front and linked in
//! memory under the capability gate, against the same node built by cargo and the system's C
//! compiler and linker (today's form). `objhost sys` and `objhost cdylib` give one answer of each
//! form; this mode times them.
//!
//!   objhost cbench <libraries> <classes> <runtime> <dir> <library> <input> <rounds>
//!       one call of each form per round, the order swapped each round: each form's medians and
//!       spread. <libraries> and <classes> as for `objhost sys` (`-` for no library).
//!   objhost ccompare <libraries> <classes> <runtime> <dir> <library> <input> [bound]
//!       (r8/J) one call of each form, and how their numbers compare: BITS (every value has the
//!       same bits), ROUNDING (the largest difference is at most <bound> times the largest
//!       magnitude, default 1e-5), or DIFFERENT. See `compare` for what equality can mean.

use crate::probe::{give, VTable};
use objload::caps::{Caps, Class};
use std::ffi::c_void;

pub fn run(args: &[&str]) -> Result<String, String> {
    match args {
        ["cbench", libs, grant, rt, node, lib, input, rounds] => cbench(libs, grant, rt, node, lib, input, rounds.parse().map_err(|_| format!("`{rounds}` is not a count"))?),
        ["ccompare", libs, grant, rt, node, lib, input] => ccompare(libs, grant, rt, node, lib, input, "1e-5"),
        ["ccompare", libs, grant, rt, node, lib, input, bound] => ccompare(libs, grant, rt, node, lib, input, bound),
        _ => Err("usage: objhost cbench|ccompare <libraries> <classes> <rt> <dir> <library> <input> <rounds>|[bound]".into()),
    }
}

fn input(text: &str) -> Result<Vec<f32>, String> {
    text.split(',').map(|v| v.trim().parse::<f32>().map_err(|_| format!("`{text}` is not a list of numbers"))).collect()
}

/// One instance of the node behind `table`, one call for each input, the instance dropped.
///
/// # Safety
/// `table` is a live vtable of `probe_sdk::export!`.
unsafe fn calls(table: *const VTable, inputs: &[Vec<f32>]) -> Result<Vec<String>, String> {
    let table = &*table;
    let node = (table.create)();
    if node.is_null() {
        return Err("the node's constructor panicked".into());
    }
    let replies = inputs
        .iter()
        .map(|input| {
            let mut reply = String::from("no answer");
            (table.call)(node, input.as_ptr(), input.len(), (&mut reply as *mut String).cast::<c_void>(), give);
            format!("{input:?} -> {reply}")
        })
        .collect();
    (table.destroy)(node);
    Ok(replies)
}

/// The node's objects linked under `grant`, its `system` names bound from `libs`: the gate's rule.
fn link(rt: &objload::Runtime, libs: &str, grant: &str, node: &str) -> Result<(objload::Image, String), String> {
    let grant = Caps::parse_grant(grant)?;
    let bundle = crate::probe::bundle(node, grant.has(Class::System))?;
    let slices: Vec<&[u8]> = bundle.objects.iter().map(|f| &**f).collect();
    let (image, report) = if grant.has(Class::System) {
        objload::load_granted(&slices, rt, grant, &crate::gate::libraries(libs, &bundle.imports)?)
    } else {
        objload::load(&slices, rt, grant)
    }
    .map_err(|e| format!("REFUSED: {e}"))?;
    let s = image.stats();
    let facts = format!("linked {} object(s) asking `{}` under `{grant}`: {} relocations, {} symbols of the runtime, {} C symbols", bundle.objects.len(), report.caps(), s.relocations, s.from_runtime, s.from_system);
    Ok((image, facts))
}

fn vtable(image: &objload::Image) -> Result<*const VTable, String> {
    let f = image.symbol("probe_node").ok_or("the objects define no `probe_node`")?;
    // SAFETY: `probe_node` is the entry `probe_sdk::export!` defines.
    Ok(unsafe { std::mem::transmute::<*const u8, extern "C" fn() -> *const VTable>(f)() })
}

/// A library the system loads (the cargo `cdylib` form), and its node table.
fn system_library(lib: &str) -> Result<*const VTable, String> {
    let path = std::path::absolute(lib).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    // SAFETY: NUL-terminated strings; `probe_node` is `extern "C" fn() -> *const VTable`.
    unsafe {
        let c = std::ffi::CString::new(path.into_os_string().into_encoded_bytes()).map_err(|e| e.to_string())?;
        let module = libc::dlopen(c.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        if module.is_null() {
            return Err(format!("the system did not load {lib}: {}", std::ffi::CStr::from_ptr(libc::dlerror()).to_string_lossy()));
        }
        let f = libc::dlsym(module, c"probe_node".as_ptr());
        if f.is_null() {
            return Err(format!("{lib} has no `probe_node`"));
        }
        Ok(std::mem::transmute::<*mut c_void, extern "C" fn() -> *const VTable>(f)())
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        extern "system" {
            fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
            fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
            fn GetLastError() -> u32;
        }
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: as above.
        unsafe {
            let module = LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), 0);
            if module.is_null() {
                return Err(format!("Windows did not load {lib}: os error {}", GetLastError()));
            }
            let f = GetProcAddress(module, c"probe_node".as_ptr().cast());
            if f.is_null() {
                return Err(format!("{lib} has no `probe_node`"));
            }
            Ok(std::mem::transmute::<*mut c_void, extern "C" fn() -> *const VTable>(f)())
        }
    }
}

/// The time of this thread on a processor, in ms, where the system gives it (a wait for another
/// process does not count); the wall clock elsewhere.
#[cfg(unix)]
fn clock() -> f64 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `t` is a valid timespec.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
    t.tv_sec as f64 * 1e3 + t.tv_nsec as f64 / 1e6
}

#[cfg(not(unix))]
fn clock() -> f64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64() * 1e3
}

fn median(v: &[f64]) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    s[s.len() / 2]
}

/// One call of each form per round, the order swapped each round; both forms answer the same.
fn cbench(libs: &str, grant: &str, rt: &str, node: &str, lib: &str, input_text: &str, rounds: usize) -> Result<String, String> {
    if rounds < 1 {
        return Err("at least one round".into());
    }
    let rt = objload::Runtime::open(&[rt]).map_err(|e| format!("the runtime library: {e}"))?;
    if let Some(quiet) = rt.symbol("probe_rt_quiet") {
        // SAFETY: the runtime's `probe_rt_quiet` takes and answers nothing.
        unsafe { std::mem::transmute::<*const u8, extern "C" fn()>(quiet)() };
    }
    let (image, facts) = link(&rt, libs, grant, node)?;
    let forms = [("obj", vtable(&image)?), ("lib", system_library(lib)?)];
    let one = input(input_text)?;
    let mut times = [Vec::new(), Vec::new()];
    let mut answers = [String::new(), String::new()];
    for round in 0..rounds {
        for k in [round % 2, 1 - round % 2] {
            let start = clock();
            // SAFETY: the tables of the image and the library above.
            let reply = unsafe { calls(forms[k].1, std::slice::from_ref(&one))? };
            times[k].push(clock() - start);
            answers[k] = reply.join("");
        }
    }
    if answers[0] != answers[1] {
        return Err(format!("the forms answer differently: obj {} lib {}", answers[0], answers[1]));
    }
    let spread = |v: &[f64]| {
        let (lo, hi) = (v.iter().copied().fold(f64::MAX, f64::min), v.iter().copied().fold(0.0, f64::max));
        (hi - lo) / median(v) * 100.0
    };
    let line = |k: usize| format!("{} ms: median {:.3} min {:.3} max {:.3} spread {:.1}% [{}]", forms[k].0, median(&times[k]), times[k].iter().copied().fold(f64::MAX, f64::min), times[k].iter().copied().fold(0.0, f64::max), spread(&times[k]), times[k].iter().map(|t| format!("{t:.3}")).collect::<Vec<_>>().join(" "));
    let noisy = if spread(&times[0]) > 5.0 || spread(&times[1]) > 5.0 { " NOISY" } else { "" };
    let what = if cfg!(unix) { "thread processor time" } else { "wall time" };
    Ok(format!("{facts} :: {rounds} rounds of {input_text}, {what} :: {} :: {} :: obj/lib median {:.3}{noisy} :: answer {}", line(0), line(1), median(&times[0]) / median(&times[1]), answers[0]))
}

// ---- r8/J begin: the C objects against the C library form, by what equality can mean ----
/// The numbers of one reply (`[input] -> [v, ...]`), or the reply when it holds no list.
fn numbers(reply: &str) -> Result<Vec<f32>, String> {
    let list = reply.rsplit_once("-> [").and_then(|(_, r)| r.strip_suffix(']')).ok_or_else(|| format!("no list of numbers: {reply}"))?;
    list.split(',').filter(|v| !v.trim().is_empty()).map(|v| v.trim().parse::<f32>().map_err(|_| format!("`{v}` is not a number"))).collect()
}

/// How two answers of one C source from two compilers compare. Without `-ffast-math` both follow
/// IEEE 754 in the order the source gives, and every value has the same bits, except where a
/// compiler may choose: a contraction of `a * b + c` into one fused multiply-add (C's
/// `FP_CONTRACT`; clang contracts by default, MSVC does not), and a library function it calls by
/// another name or folds at compile time. Each such choice changes one rounding, so the answers
/// differ by a few units in the last place of the values a filter adds up. BITS: all bits equal.
/// ROUNDING: the largest difference is at most `bound` times the largest magnitude of the answer.
/// DIFFERENT: anything else, or answers of other lengths.
pub fn compare(a: &[f32], b: &[f32], bound: f64) -> String {
    if a.len() != b.len() {
        return format!("DIFFERENT: {} values against {}", a.len(), b.len());
    }
    let same = a.iter().zip(b).filter(|(x, y)| x.to_bits() == y.to_bits()).count();
    let ordered = |v: f32| {
        let i = v.to_bits() as i32;
        (if i < 0 { i32::MIN - i } else { i }) as i64
    };
    let ulp = a.iter().zip(b).map(|(x, y)| (ordered(*x) - ordered(*y)).abs()).max().unwrap_or(0);
    let peak = a.iter().chain(b).map(|v| v.abs() as f64).fold(0.0, f64::max);
    let diff = a.iter().zip(b).map(|(x, y)| (*x as f64 - *y as f64).abs()).fold(0.0, f64::max);
    let rel = if peak > 0.0 { diff / peak } else { diff };
    let verdict = if same == a.len() {
        "BITS"
    } else if rel <= bound && a.iter().chain(b).all(|v| v.is_finite()) {
        "ROUNDING"
    } else {
        "DIFFERENT"
    };
    format!("{verdict}: {} values, {same} with the same bits, largest difference {ulp} ulp, {diff:.3e} = {rel:.3e} of the peak {peak:.4} (bound {bound:e})", a.len())
}

fn ccompare(libs: &str, grant: &str, rt: &str, node: &str, lib: &str, input_text: &str, bound: &str) -> Result<String, String> {
    let bound: f64 = bound.parse().map_err(|_| format!("`{bound}` is not a number"))?;
    let rt = objload::Runtime::open(&[rt]).map_err(|e| format!("the runtime library: {e}"))?;
    if let Some(quiet) = rt.symbol("probe_rt_quiet") {
        // SAFETY: the runtime's `probe_rt_quiet` takes and answers nothing.
        unsafe { std::mem::transmute::<*const u8, extern "C" fn()>(quiet)() };
    }
    let (image, _) = link(&rt, libs, grant, node)?;
    let one = input(input_text)?;
    // SAFETY: the tables of the image and the library.
    let obj = unsafe { calls(vtable(&image)?, std::slice::from_ref(&one))? }.join("");
    let lib = unsafe { calls(system_library(lib)?, std::slice::from_ref(&one))? }.join("");
    Ok(format!("input {input_text}: obj against lib: {}", compare(&numbers(&obj)?, &numbers(&lib)?, bound)))
}
// ---- r8/J end ----
