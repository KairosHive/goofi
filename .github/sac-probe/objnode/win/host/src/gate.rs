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
    let table = image.symbol("probe_node").ok_or("the object does not define `probe_node`")?;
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
    // `program`: what a process of its own may do to itself: every grantable class, and the
    // hooks, the environment and the exit of THIS process, which serves this one program and
    // ends with it. `forbidden` and `unknown` are refused as for a node.
    let grant = match grant {
        "program" => Caps::grantable().with(Class::Hooks).with(Class::Global).with(Class::Exit),
        other => Caps::parse_grant(other)?,
    };
    let rt = runtime(rt)?;
    let files = read(objects)?;
    let slices: Vec<&[u8]> = files.iter().map(|f| &**f).collect();
    let (image, _) = objload::load(&slices, &rt, grant).map_err(|e| format!("REFUSED: {e}"))?;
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
// ---- r5/Z end ----
