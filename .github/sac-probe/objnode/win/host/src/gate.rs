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
//!   objhost reload <runtime> <node> <node 2>    r11/U: an edit: link <node>, call it, drop it; the
//!                                               same for <node 2> (the next build of the node
//!                                               file) and for <node> again; after each drop the
//!                                               count of images still mapped
//!   objhost again <runtime> <node>              r12/V: an image dropped while a thread that used
//!                                               its thread-locals still runs, then a second image
//!                                               of the same objects on that thread, a new one and
//!                                               this one
//!   objhost reloads <runtime> <node> <n> [broken]
//!                                               r14/A: n edits of one node in one process: link,
//!                                               call [0, 1] on this thread and on a second thread
//!                                               that drains after its call, drop, drain here; then
//!                                               the second thread ends. The answers, the SDK's
//!                                               counters, the images still mapped and held.
//!                                               `broken`: the image goes at its drop (no holds)
//!   objhost held <runtime> <node> [broken]      r14/A: a thread of the node outlives its call and
//!                                               the drop of the image; the image is mapped until
//!                                               the thread has answered and ended
//!   objhost pool <runtime> <node> <n> [broken]  r15/L: n edits of a node whose `Drop` shuts down a
//!                                               multi-thread runtime of tokio; the images held
//!                                               right after each drop, and at the end
//!   objhost edge <runtime> <node> start         r15/L: a thread start the system refuses: the
//!                                               images mapped and held after the drop
//!   objhost edge <runtime> <node> exit|drain    r15/L: a thread-local destructor that panics, at
//!                                               a thread's exit or at a drain, in a child process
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
//!   objhost binds <libraries> <name,...>        r8/J: where each C name binds from under a grant of
//!                                               <libraries> (as for `sys`): a library the grant names,
//!                                               one that a granted library re-exports (macOS) or
//!                                               forwards to (Windows), or why it does not bind
//!   objhost names <runtime> [list] [also <name,...>]
//!                                               r8/J: every C name the loader allows without the
//!                                               system grant on this target has an address here, or
//!                                               is on the loader's list of names no compiler emits
//!                                               for this target (`caps::absent`; a stated name with
//!                                               an address fails as STALE); `list` names the
//!                                               library of each; `also` adds names to the check (the
//!                                               broken variant: a name nothing defines)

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
        ["reload", rt, first, second] => reload(rt, first, second),
        ["again", rt, node] => again(rt, node),
        // r14/A
        ["reloads", rt, node, n] => reloads(rt, node, n.parse().map_err(|_| format!("`{n}` is not a count"))?, true),
        ["reloads", rt, node, n, "broken"] => reloads(rt, node, n.parse().map_err(|_| format!("`{n}` is not a count"))?, false),
        ["held", rt, node] => held(rt, node, true),
        ["held", rt, node, "broken"] => held(rt, node, false),
        // r15/L
        ["pool", rt, node, n] => pool(rt, node, n.parse().map_err(|_| format!("`{n}` is not a count"))?, true),
        ["pool", rt, node, n, "broken"] => pool(rt, node, n.parse().map_err(|_| format!("`{n}` is not a count"))?, false),
        ["edge", rt, node, "start", how] => edge_start(rt, node, how),
        ["edge", rt, node, at @ ("exit" | "drain")] => edge_panic(rt, node, at),
        ["edge-run", rt, node, at @ ("exit" | "drain")] => edge_run(rt, node, at),
        ["rss", rt, node, n] => rss(rt, node, n.parse().map_err(|_| format!("`{n}` is not a count"))?),
        ["memfd", rt, node] => memfd(rt, node),
        ["sys", libs, grant, rt, node] => sys(libs, grant, rt, node, "0"),
        ["sys", libs, grant, rt, node, input] => sys(libs, grant, rt, node, input),
        ["cdylib", file] => cdylib(file, "0"),
        ["cdylib", file, input] => cdylib(file, input),
        // r8/J
        ["binds", libs, names] => binds(libs, names),
        // r13/W
        ["binds-after", first, libs, names] => binds_after(first, libs, names),
        ["twice", node] => twice(node),
        ["names", rt, ref rest @ ..] => names(rt, rest),
        // r8/M
        ["loadtime", libs, grant, rt, node, input] => loadtime(libs, grant, rt, node, input),
        ["libtime", file, input] => libtime(file, input),
        ["loadtwice", libs, grant, rt, node, input, rt2, change] => loadtwice(libs, grant, rt, node, input, rt2, change),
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

/// r11/U: one build replaces another in this process: each image is linked, called twice with
/// input [1] and dropped before the next is linked.
fn reload(rt: &str, first: &str, second: &str) -> Result<String, String> {
    let rt = runtime(rt)?;
    rt_call(&rt, "probe_rt_quiet");
    let mut said = Vec::new();
    for (label, node) in [("first", first), ("second", second), ("first again", first)] {
        let files = read(node)?;
        let slices: Vec<&[u8]> = files.iter().map(|f| &**f).collect();
        let (image, _) = objload::load(&slices, &rt, Caps::grantable())?;
        let pinned = image.stats().pinned.clone();
        let replies = [call_once(&image, &[1.0])?, call_once(&image, &[1.0])?];
        drop(image);
        said.push(format!("{label}: call [1] -> {} and {}, pinned {pinned:?}, dropped, images still mapped {}", replies[0], replies[1], objload::trace::images()));
    }
    Ok(said.join("; "))
}

/// r12/V: a thread that used the thread-locals of an image still runs when the image is
/// dropped; a second image of the same objects then starts from the initial values on that
/// thread, on a new thread and on this one, and the older thread ends after both drops (a
/// destructor of the first image runs then, if it registered one: the image is held until then).
fn again(rt: &str, node: &str) -> Result<String, String> {
    let rt = runtime(rt)?;
    rt_call(&rt, "probe_rt_quiet");
    let files = read(node)?;
    let slices: Vec<&[u8]> = files.iter().map(|f| &**f).collect();
    // The older thread: one call for each image address it gets.
    let (ask, asked) = std::sync::mpsc::channel::<usize>();
    let (answer, answers) = std::sync::mpsc::channel::<Result<String, String>>();
    let call = |image: &objload::Image| {
        image.enter();
        call_once(image, &[0.0])
    };
    let older = std::thread::spawn(move || {
        for image in asked {
            // SAFETY: the sender keeps the image at this address until it has the answer.
            let _ = answer.send(call(unsafe { &*(image as *const objload::Image) }));
        }
    });
    let on_older = |image: &objload::Image| -> Result<String, String> {
        ask.send(image as *const objload::Image as usize).map_err(|e| e.to_string())?;
        answers.recv().map_err(|e| e.to_string())?
    };
    let (first, _) = objload::load(&slices, &rt, Caps::grantable())?;
    let pinned = first.stats().pinned.clone();
    let replies = [call(&first)?, on_older(&first)?, on_older(&first)?];
    drop(first);
    let mut said = format!("first: this thread {}, an older thread {} and {}, pinned {pinned:?}, dropped, images still mapped {}", replies[0], replies[1], replies[2], objload::trace::images());
    let (second, _) = objload::load(&slices, &rt, Caps::grantable())?;
    let replies = [call(&second)?, on_older(&second)?, std::thread::scope(|s| s.spawn(|| call(&second)).join()).map_err(|_| "the new thread panicked")??];
    drop(second);
    said += &format!("; second: this thread {}, the older thread {}, a new thread {}, dropped, images still mapped {}", replies[0], replies[1], replies[2], objload::trace::images());
    drop(ask);
    older.join().map_err(|_| "the older thread panicked")?;
    objload::drain(&rt);
    Ok(format!("{said}; the older thread ended, this thread drained: images still mapped {}, held {}", objload::trace::images(), objload::held(&rt)))
}

/// Link `node` under the grant `all`: with the holds of the runtime, or (`holds` false, the
/// broken variant) an image that goes at its drop.
fn link_all(slices: &[&[u8]], rt: &objload::Runtime, holds: bool) -> Result<objload::Image, String> {
    objload::caps::check(slices, rt, Caps::grantable())?;
    objload::Image::load_options(slices, rt, objload::Options { holds, ..Default::default() })
}

/// The SDK's counter `i` (`probe_sdk::tally`), and an add to it.
fn tally(rt: &objload::Runtime, i: usize) -> u64 {
    rt.symbol("probe_sdk_tally").map_or(0, |f| {
        // SAFETY: the SDK's `probe_sdk_tally(i) -> u64`.
        unsafe { std::mem::transmute::<*const u8, extern "C" fn(usize) -> u64>(f)(i) }
    })
}

fn tally_add(rt: &objload::Runtime, i: usize, n: u64) {
    if let Some(f) = rt.symbol("probe_sdk_tally_add") {
        // SAFETY: the SDK's `probe_sdk_tally_add(i, n)`.
        unsafe { std::mem::transmute::<*const u8, extern "C" fn(usize, u64)>(f)(i, n) };
    }
}

/// r14/A: the claim of the holds for one node: `n` edits in one process, each called on this
/// thread and on a second thread that lives through all of them, as an engine thread does,
/// and drains after its call. Every image goes; every destructor runs once, on its own thread.
fn reloads(rt: &str, node: &str, n: usize, holds: bool) -> Result<String, String> {
    let rt = runtime(rt)?;
    rt_call(&rt, "probe_rt_quiet");
    let files = read(node)?;
    let slices: Vec<&[u8]> = files.iter().map(|f| &**f).collect();
    let (ask, asked) = std::sync::mpsc::channel::<usize>();
    let (answer, answers) = std::sync::mpsc::channel::<Result<String, String>>();
    let call = |image: &objload::Image| {
        image.enter();
        call_once(image, &[0.0, 1.0])
    };
    let (mut here, mut there) = (Vec::<String>::new(), Vec::<String>::new());
    let mut loaded = 0;
    std::thread::scope(|s| -> Result<(), String> {
        let rt = &rt;
        let second = s.spawn(move || {
            for image in asked {
                // SAFETY: the sender keeps the image at this address until it has the answer.
                let said = call(unsafe { &*(image as *const objload::Image) });
                objload::drain(rt);
                let _ = answer.send(said);
            }
        });
        for _ in 0..n {
            let image = link_all(&slices, rt, holds)?;
            let mine = call(&image)?;
            ask.send(&image as *const objload::Image as usize).map_err(|e| e.to_string())?;
            let theirs = answers.recv().map_err(|e| e.to_string())??;
            drop(image);
            objload::drain(rt);
            loaded += 1;
            for (said, seen) in [(mine, &mut here), (theirs, &mut there)] {
                if !seen.contains(&said) {
                    seen.push(said);
                }
            }
        }
        drop(ask);
        // A join waits for the end of the thread, its destructors included (the end of a scope
        // does not: it waits for the thread's closure alone).
        second.join().map_err(|_| "the second thread panicked".to_string())
    })?;
    let first = |seen: &[String]| seen.first().cloned().unwrap_or_default();
    Ok(format!(
        "{loaded} of {n} loads; answers: this thread {} ({} different), the second thread {} ({} different); after the second thread ended: images still mapped {}, held {}; destructors on their own thread {}, on another {}, made in a destructor {}",
        first(&here),
        here.len(),
        first(&there),
        there.len(),
        objload::trace::images(),
        objload::held(&rt),
        tally(&rt, 0),
        tally(&rt, 1),
        tally(&rt, 2)
    ))
}

/// r14/A: an image is not unmapped while a thread it started runs. The node's thread waits for
/// the host; the host drops the image, then lets the thread go, and the thread answers from the
/// image's code and data. The image goes when the thread has ended.
fn held(rt: &str, node: &str, holds: bool) -> Result<String, String> {
    let rt = runtime(rt)?;
    rt_call(&rt, "probe_rt_quiet");
    let files = read(node)?;
    let slices: Vec<&[u8]> = files.iter().map(|f| &**f).collect();
    let image = link_all(&slices, &rt, holds)?;
    let started = call_once(&image, &[1.0])?;
    drop(image);
    let mut said = format!("call [1] -> {started}; dropped while its thread waits: images still mapped {}, held {}", objload::trace::images(), objload::held(&rt));
    tally_add(&rt, 5, 1);
    let until = |done: &dyn Fn() -> bool| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !done() && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        done()
    };
    let answered = until(&|| tally(&rt, 3) != 0);
    said += &format!("; the thread answered {} ({answered})", tally(&rt, 3));
    let gone = until(&|| objload::held(&rt) == 0);
    said += &format!("; it ended ({gone}): images still mapped {}, held {}, its destructor ran on its own thread {}, on another {}", objload::trace::images(), objload::held(&rt), tally(&rt, 0), tally(&rt, 1));
    Ok(said)
}

/// Wait up to 60 seconds for `done`; its answer then.
fn until(done: &dyn Fn() -> bool) -> bool {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !done() && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    done()
}

/// r15/L: `n` edits of a node that owns a multi-thread runtime of tokio: link, make the node
/// (its runtime starts two worker threads), call it, drop it (its `Drop` shuts the runtime down),
/// drop the image, drain. After each drop: the images held. At the end: the images still mapped.
fn pool(rt: &str, node: &str, n: usize, holds: bool) -> Result<String, String> {
    let rt = runtime(rt)?;
    rt_call(&rt, "probe_rt_quiet");
    let files = read(node)?;
    let slices: Vec<&[u8]> = files.iter().map(|f| &**f).collect();
    let (mut answers, mut most, mut loaded) = (Vec::<String>::new(), 0, 0);
    for _ in 0..n {
        let image = link_all(&slices, &rt, holds)?;
        let said = call_once(&image, &[1.0])?;
        drop(image);
        objload::drain(&rt);
        most = most.max(objload::held(&rt));
        loaded += 1;
        if !answers.contains(&said) {
            answers.push(said);
        }
    }
    let gone = until(&|| objload::held(&rt) == 0);
    Ok(format!(
        "{loaded} of {n} loads; answers: {} ({} different); an image held right after a drop: {}; then the last hold went ({gone}): images still mapped {}, held {}",
        answers.first().cloned().unwrap_or_default(),
        answers.len(),
        most > 0,
        objload::trace::images(),
        objload::held(&rt)
    ))
}

/// r15/L: thread starts that the system refuses. Each start takes a hold before std asks the
/// system; a start that fails gives it back. `start N`: N refused starts in one call, then the
/// drop. `running`: a thread of the image runs while one start fails; the image goes when that
/// thread ends.
fn edge_start(rt: &str, node: &str, how: &str) -> Result<String, String> {
    let rt = runtime(rt)?;
    rt_call(&rt, "probe_rt_quiet");
    let files = read(node)?;
    let slices: Vec<&[u8]> = files.iter().map(|f| &**f).collect();
    let image = link_all(&slices, &rt, true)?;
    if how == "running" {
        let said = call_once(&image, &[2.0])?;
        drop(image);
        objload::drain(&rt);
        let mut said = format!("call [2] (refused starts, a thread that runs) -> {said}; dropped while that thread runs: images still mapped {}, held {}", objload::trace::images(), objload::held(&rt));
        tally_add(&rt, 5, 1);
        let answered = until(&|| tally(&rt, 3) != 0);
        let gone = until(&|| objload::held(&rt) == 0);
        said += &format!("; the thread answered {} ({answered}); it ended ({gone}): images still mapped {}, held {}", tally(&rt, 3), objload::trace::images(), objload::held(&rt));
        return Ok(said);
    }
    let said = call_once(&image, &[0.0, how.parse::<f32>().map_err(|_| format!("`{how}` is not a count"))?])?;
    drop(image);
    objload::drain(&rt);
    Ok(format!("call [0, {how}] (refused starts) -> {said}; dropped: images still mapped {}, held {}", objload::trace::images(), objload::held(&rt)))
}

/// r15/L: a thread-local destructor of a node that panics, at the thread's exit (`exit`) or at a
/// drain of the host after the drop (`drain`). In a child process (`edge-run`): what the parent
/// reads is how the child ended and what it wrote.
fn edge_panic(rt: &str, node: &str, at: &str) -> Result<String, String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let out = std::process::Command::new(me).args(["edge-run", rt, node, at]).output().map_err(|e| e.to_string())?;
    let (said, err) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    Ok(format!(
        "the process ended with success: {}; it wrote before the end: {}; its standard error names `thread local panicked on drop`: {}",
        out.status.success(),
        said.lines().last().unwrap_or("nothing"),
        err.contains("thread local panicked on drop")
    ))
}

fn edge_run(rt: &str, node: &str, at: &str) -> Result<String, String> {
    use std::io::Write;
    let rt = runtime(rt)?;
    rt_call(&rt, "probe_rt_quiet");
    let files = read(node)?;
    let slices: Vec<&[u8]> = files.iter().map(|f| &**f).collect();
    let image = link_all(&slices, &rt, true)?;
    let mut out = std::io::stdout();
    if at == "exit" {
        let said = std::thread::scope(|s| s.spawn(|| call_once(&image, &[1.0])).join()).map_err(|_| "the thread panicked".to_string())??;
        let _ = writeln!(out, "the thread's call [1] -> {said}; the thread ended");
    } else {
        let said = call_once(&image, &[1.0])?;
        drop(image);
        let _ = writeln!(out, "call [1] -> {said}; the image dropped, held {}; the drain next", objload::held(&rt));
        let _ = out.flush();
        objload::drain(&rt);
        let _ = writeln!(out, "the drain returned");
    }
    let _ = out.flush();
    Ok("the end of the process".into())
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
    let files = crate::probe::bundle(objects, grant == "program")?;
    let slices: Vec<&[u8]> = files.objects.iter().map(|f| &**f).collect();
    let (image, _) = match grant {
        // `program`: what a process of its own may do to itself, as a build script does today: every
        // grantable class; the hooks, the environment and the exit of THIS process, which serves this
        // one program and ends with it; and `system` with the C library of the operating system (the
        // `cc` crate starts the C compiler and shares its jobserver over pipes). The program never
        // runs in goofi's process or in a node's image. `forbidden` and `unknown` are refused as for a
        // node, and the checked loaders stay: it opens no library made on the machine.
        "program" => {
            let grant = Caps::grantable().with(Class::Hooks).with(Class::Global).with(Class::Exit).with(Class::System);
            let libs = program_libraries(&files.imports).map_err(|e| format!("REFUSED: {e}"))?;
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
fn program_libraries(records: &[objload::archive::Import]) -> Result<objload::Libraries, String> {
    let mut names: Vec<String> = objload::HERE.program_libraries().iter().map(|d| d.to_string()).collect();
    for r in records {
        let dll = r.dll.to_ascii_lowercase();
        if !names.contains(&dll) {
            names.push(dll);
        }
    }
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    objload::Libraries::open(&names, records).map_err(|e| format!("the program's libraries: {e}"))
}
// ---- r5/Z end ----

// ---- r6/C begin: the system grant, and its control ----
fn inputs(text: &str) -> Result<Vec<f32>, String> {
    text.split(',').map(|v| v.trim().parse::<f32>().map_err(|_| format!("`{v}` is not a number"))).collect()
}

/// The libraries of a grant's list, with the import records of the node's archives: where
/// Windows takes each symbol of a `raw-dylib` crate or of an import library.
pub(crate) fn libraries(list: &str, records: &[objload::archive::Import]) -> Result<objload::Libraries, String> {
    let names: Vec<&str> = if list == "-" { Vec::new() } else { list.split(',').collect() };
    objload::Libraries::open(&names, records).map_err(|e| format!("REFUSED: the grant's libraries: {e}"))
}

fn sys(libs: &str, grant: &str, rt: &str, node: &str, input: &str) -> Result<String, String> {
    let grant = Caps::parse_grant(grant)?;
    let input = inputs(input)?;
    let rt = runtime(rt)?;
    rt_call(&rt, "probe_rt_quiet");
    let bundle = crate::probe::bundle(node, grant.has(Class::System))?;
    let files = bundle.objects;
    let slices: Vec<&[u8]> = files.iter().map(|f| &**f).collect();
    // r7/G: the libraries live as long as the call: the checked loaders open only what they name.
    let granted;
    let loaded = if grant.has(Class::System) {
        granted = match libraries(libs, &bundle.imports) {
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

// ---- r8/M begin: where the time of one load goes ----
/// The phases of one load as one line: `LOADTIME <total> ms :: <phase> <ms>, ...`, then the reply
/// of one call with `input` (outside the time). The total runs from the first read of a node file
/// to the entry's address; the runtime library is opened before (goofi opens it once at boot).
fn loadtime(libs: &str, grant: &str, rt: &str, node: &str, input: &str) -> Result<String, String> {
    let grant = Caps::parse_grant(grant)?;
    let input = inputs(input)?;
    let rt = runtime(rt)?;
    rt_call(&rt, "probe_rt_quiet");
    objload::profile::start();
    let bundle = crate::probe::bundle(node, grant.has(Class::System))?;
    objload::profile::lap("read");
    let granted = if grant.has(Class::System) { Some(libraries(libs, &bundle.imports)?) } else { None };
    objload::profile::lap("libraries");
    let files = bundle.objects;
    let slices: Vec<&[u8]> = files.iter().map(|f| &**f).collect();
    let loaded = match &granted {
        Some(libraries) => objload::load_granted(&slices, &rt, grant, libraries),
        None => objload::load(&slices, &rt, grant),
    };
    let (image, report) = match loaded {
        Ok(loaded) => loaded,
        Err(why) => return Ok(format!("REFUSED: {why}")),
    };
    let entry = image.symbol("probe_node").ok_or("the object does not define `probe_node`")?;
    objload::profile::lap("entry");
    let laps = objload::profile::take();
    let total: f64 = laps.iter().map(|(_, d)| d.as_secs_f64() * 1e3).sum();
    let split: Vec<String> = laps.iter().map(|(p, d)| format!("{p} {:.3}", d.as_secs_f64() * 1e3)).collect();
    Ok(format!("LOADTIME {total:.3} ms :: {} :: asks `{}`, {} objects :: call {input:?} -> {}", split.join(", "), report.caps(), files.len(), call_entry(entry, &input)?))
}

/// Two loads of `node` in this process through one [`objload::cache::Memo`], each as one
/// `LOADTIME` line that ends with `memo used`, `memo kept` (a load the memo then holds) or
/// `memo not kept (why)`, or as the refusal of the load with `memo not used`. Between the two: with `rt2` other than `-`, the second load is against
/// that runtime (opened beside the first); with `change` other than `-` (`<file>:<from>:<to>`,
/// two texts of one length), every `from` in the file becomes `to`, its modification time is set
/// back to what it was, and the second load waits [`objload::cache::SETTLE`] first, so that the
/// key differs by the change time alone. This is the fixture of the claim that a changed byte
/// misses. With `change` as `grant=<classes>`, the second load has that grant: the memo
/// gives its image only to a grant that holds what the image asks for.
fn loadtwice(libs: &str, grant: &str, rt: &str, node: &str, input: &str, rt2: &str, change: &str) -> Result<String, String> {
    let mut grant = Caps::parse_grant(grant)?;
    let input = inputs(input)?;
    let first = runtime(rt)?;
    rt_call(&first, "probe_rt_quiet");
    let second = if rt2 == "-" { None } else { Some(runtime(rt2)?) };
    let mut memo = objload::cache::Memo::default();
    let mut lines = Vec::new();
    for round in 0..2 {
        if let (1, Some(second)) = (round, change.strip_prefix("grant=")) {
            grant = Caps::parse_grant(second)?;
        } else if round == 1 && change != "-" {
            let (file, from, to) = change.split_once(':').and_then(|(f, rest)| Some((f, rest.split_once(':')?))).map(|(f, (a, b))| (f, a, b)).ok_or("change is <file>:<from>:<to>")?;
            edit_keep_mtime(file, from.as_bytes(), to.as_bytes())?;
            std::thread::sleep(objload::cache::SETTLE + std::time::Duration::from_millis(100));
        }
        let rt = if round == 1 { second.as_ref().unwrap_or(&first) } else { &first };
        let cpu = thread_cpu();
        objload::profile::start();
        let paths = crate::probe::inputs(node)?;
        // A memo that is used reads no object: the import records alone, for the libraries.
        let records = if grant.has(Class::System) && objload::HERE.import_records() { objload::archive::read_files(&paths, false, true)?.imports } else { Vec::new() };
        let granted = if grant.has(Class::System) { Some(libraries(libs, &records)?) } else { None };
        objload::profile::lap("libraries");
        let key = objload::cache::Memo::key(&paths, rt, grant, libs, std::time::SystemTime::now())?;
        objload::profile::lap("key");
        let (linked, said) = match key.as_deref().and_then(|k| memo.get(k, grant)) {
            Some(linked) => (linked, "memo used".to_string()),
            None => {
                let files = crate::probe::read_files(&paths)?;
                objload::profile::lap("read");
                let slices: Vec<&[u8]> = files.iter().map(|f| &**f).collect();
                let loaded = match &granted {
                    Some(libraries) => objload::load_granted(&slices, rt, grant, libraries),
                    None => objload::load(&slices, rt, grant),
                };
                let (image, report) = match loaded {
                    Ok(loaded) => loaded,
                    Err(why) => {
                        lines.push(format!("REFUSED: {why} :: memo not used"));
                        continue;
                    }
                };
                let linked = objload::cache::Linked { image, report };
                match key {
                    Some(key) => (memo.put(key, linked), "memo kept".to_string()),
                    None => (std::rc::Rc::new(linked), "memo not kept (no key: a file changed in the last seconds, or the system has no change time)".to_string()),
                }
            }
        };
        let entry = linked.image.symbol("probe_node").ok_or("the object does not define `probe_node`")?;
        objload::profile::lap("entry");
        let laps = objload::profile::take();
        let cpu = cpu.zip(thread_cpu()).map_or(String::new(), |(a, b)| format!(" (cpu {:.3} ms)", b - a));
        let total: f64 = laps.iter().map(|(_, d)| d.as_secs_f64() * 1e3).sum();
        let split: Vec<String> = laps.iter().map(|(p, d)| format!("{p} {:.3}", d.as_secs_f64() * 1e3)).collect();
        lines.push(format!("LOADTIME {total:.3} ms{cpu} :: {} :: {said} :: asks `{}` :: call {input:?} -> {}", split.join(", "), linked.report.caps(), call_entry(entry, &input)?));
    }
    Ok(lines.join("\n"))
}

/// The processor time of this thread in milliseconds, where the system answers it: beside a
/// wall time, it shows a run that waited for a processor.
#[cfg(unix)]
fn thread_cpu() -> Option<f64> {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `t` is a valid timespec for the call to fill.
    (unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) } == 0).then(|| t.tv_sec as f64 * 1e3 + t.tv_nsec as f64 / 1e6)
}

#[cfg(not(unix))]
fn thread_cpu() -> Option<f64> {
    None
}

/// The fixture's edit: every `from` in `file` becomes `to` (one length), and the modification
/// time is set back, as a deliberate edit would leave it.
fn edit_keep_mtime(file: &str, from: &[u8], to: &[u8]) -> Result<(), String> {
    if from.len() != to.len() || from.is_empty() {
        return Err("the change keeps the length".into());
    }
    let modified = std::fs::metadata(file).and_then(|m| m.modified()).map_err(|e| format!("{file}: {e}"))?;
    let mut bytes = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
    let mut count = 0;
    let mut i = 0;
    while i + from.len() <= bytes.len() {
        if &bytes[i..i + from.len()] == from {
            bytes[i..i + from.len()].copy_from_slice(to);
            count += 1;
            i += from.len();
        } else {
            i += 1;
        }
    }
    if count == 0 {
        return Err(format!("{file} does not hold the text to change"));
    }
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().write(true).truncate(true).open(file).map_err(|e| format!("{file}: {e}"))?;
    f.write_all(&bytes).map_err(|e| format!("{file}: {e}"))?;
    f.set_modified(modified).map_err(|e| format!("{file}: {e}"))
}

/// The control of `loadtime`: today's form, the library opened by the system loader and its entry
/// looked up: `LOADTIME <total> ms :: open <ms>, entry <ms>`, then one call.
#[cfg(unix)]
fn libtime(file: &str, input: &str) -> Result<String, String> {
    let input = inputs(input)?;
    let path = std::ffi::CString::new(std::path::absolute(file).map_err(|e| e.to_string())?.into_os_string().into_encoded_bytes()).map_err(|e| e.to_string())?;
    objload::profile::start();
    // SAFETY: a NUL-terminated path; the library is today's form of a probe node.
    let module = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    if module.is_null() {
        return Err(format!("the system did not load {file}"));
    }
    objload::profile::lap("open");
    // SAFETY: a lookup in the handle just opened.
    let table = unsafe { libc::dlsym(module, c"probe_node".as_ptr()) };
    if table.is_null() {
        return Err(format!("{file} has no `probe_node`"));
    }
    objload::profile::lap("entry");
    let laps = objload::profile::take();
    let total: f64 = laps.iter().map(|(_, d)| d.as_secs_f64() * 1e3).sum();
    let split: Vec<String> = laps.iter().map(|(p, d)| format!("{p} {:.3}", d.as_secs_f64() * 1e3)).collect();
    // SAFETY: the probe's quiet switch takes nothing, when the library has it.
    unsafe {
        let quiet = libc::dlsym(module, c"probe_quiet".as_ptr());
        if !quiet.is_null() {
            std::mem::transmute::<*mut c_void, extern "C" fn()>(quiet)();
        }
    }
    Ok(format!("LOADTIME {total:.3} ms :: {} :: call {input:?} -> {}", split.join(", "), call_entry(table as *const u8, &input)?))
}

#[cfg(windows)]
fn libtime(file: &str, input: &str) -> Result<String, String> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    }
    let input = inputs(input)?;
    let wide: Vec<u16> = std::path::absolute(file).map_err(|e| e.to_string())?.as_os_str().encode_wide().chain(Some(0)).collect();
    objload::profile::start();
    // SAFETY: a NUL-terminated path; the library is today's form of a probe node.
    let module = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), 0) };
    if module.is_null() {
        return Err(format!("Windows did not load {file}"));
    }
    objload::profile::lap("open");
    // SAFETY: a lookup in the module just loaded.
    let table = unsafe { GetProcAddress(module, c"probe_node".as_ptr().cast()) };
    if table.is_null() {
        return Err(format!("{file} has no `probe_node`"));
    }
    objload::profile::lap("entry");
    let laps = objload::profile::take();
    let total: f64 = laps.iter().map(|(_, d)| d.as_secs_f64() * 1e3).sum();
    let split: Vec<String> = laps.iter().map(|(p, d)| format!("{p} {:.3}", d.as_secs_f64() * 1e3)).collect();
    // SAFETY: the probe's quiet switch takes nothing, when the library has it.
    unsafe {
        let quiet = GetProcAddress(module, c"probe_quiet".as_ptr().cast());
        if !quiet.is_null() {
            std::mem::transmute::<*mut c_void, extern "C" fn()>(quiet)();
        }
    }
    Ok(format!("LOADTIME {total:.3} ms :: {} :: call {input:?} -> {}", split.join(", "), call_entry(table as *const u8, &input)?))
}
// ---- r8/M end ----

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

// ---- r8/J begin: what binds is what the grant names; every allowed name has an address ----
fn binds(list: &str, names: &str) -> Result<String, String> {
    let libs = match libraries(list, &[]) {
        Ok(libs) => libs,
        Err(why) => return Ok(why),
    };
    Ok(names.split(',').map(|n| libs.explain(n.trim())).collect::<Vec<_>>().join(" :: "))
}

/// r13/W: `binds`, after another grant of this process opened the libraries of `first` and
/// while that grant lives. The process keeps each library it opened in one table; a grant
/// still binds from the libraries it names alone.
fn binds_after(first: &str, list: &str, names: &str) -> Result<String, String> {
    let _other = match libraries(first, &[]) {
        Ok(libs) => libs,
        Err(why) => return Ok(why),
    };
    binds(list, names)
}

/// r13/W: the objects of `node` linked against made-up addresses, read on one thread and twice
/// on four, and the three images compared byte for byte; then the same objects with two of
/// them cut short, and the three refusals compared. A large bundle is read on more than one
/// thread: what a load writes and what it says must not depend on which thread read which
/// object.
fn twice(node: &str) -> Result<String, String> {
    struct Made(u64);
    impl objload::link::Host for Made {
        fn find(&mut self, name: &str) -> Option<(u64, bool)> {
            self.0 += 64;
            Some((self.0, objload::rust_symbol(name) || name == objload::plan::BRIDGE_FN || name.starts_with("goofi_rt_")))
        }
        fn tls_entry(&mut self) -> Option<u64> {
            self.0 += 64;
            Some(self.0)
        }
        /// A made-up block and a made-up handle, of the kind the system of this host has.
        fn tls_block(&mut self, _template: &[u8], _at: u64, _align: usize) -> Result<objload::link::Block, String> {
            use objload::link::Block;
            Ok(match objload::HERE {
                objload::System::Linux => Block::Fixed(-0x1000),
                objload::System::Windows => Block::Index(7, 0x40),
                objload::System::Macos => Block::Key(0x7ffa_0000_0000, 7, 0x40),
            })
        }
        fn thread_local(&mut self, name: &str) -> Option<objload::link::Var> {
            use objload::link::Var;
            match objload::HERE {
                objload::System::Macos => self.find(name).map(|f| Var::Descriptor(f.0)),
                _ => objload::rust_symbol(name).then_some(Var::Pair(1, 64)),
            }
        }
        fn selector(&mut self, _name: &str) -> Option<u64> {
            Some(0x1000)
        }
    }
    let link = |slices: &[&[u8]], threads: usize| -> Result<Vec<u8>, String> {
        let plan = objload::plan::Plan::read_on(slices, threads)?;
        let base = 0x7ff8_1000_0000u64;
        let mut image = vec![0u8; plan.size()];
        // macOS: the data mapping lies just above the code mapping.
        let data = base + plan.text as u64 + if cfg!(target_os = "macos") { 0x10_0000 } else { 0 };
        plan.write(base, data, &mut image, &mut Made(base + 0x400_0000))?;
        Ok(image)
    };
    let files = read(node)?;
    let slices: Vec<&[u8]> = files.iter().map(|f| &**f).collect();
    let (one, four, again) = (link(&slices, 1)?, link(&slices, 4)?, link(&slices, 4)?);
    // Two objects cut short at two lengths: the refusal is that of the first in the order.
    let (early, late) = (slices.len() / 3, 2 * slices.len() / 3);
    let mut cut = slices.clone();
    (cut[early], cut[late]) = (&slices[early][..slices[early].len() / 2], &slices[late][..slices[late].len() / 3]);
    let refusals = [link(&cut, 1).err(), link(&cut, 4).err(), link(&cut, 4).err()];
    let mut first = slices.clone();
    first[early] = cut[early];
    Ok(format!(
        "one link on one thread and two on four: the same image bytes: {}; two cut objects, read so: the same refusal: {}, and it is that of the first cut object: {}",
        !one.is_empty() && one == four && one == again,
        refusals[0].is_some() && refusals[0] == refusals[1] && refusals[0] == refusals[2],
        refusals[0].is_some() && refusals[0] == link(&first, 1).err()
    ))
}

/// The file of the loaded image that holds `addr`.
#[cfg(unix)]
fn image_of(addr: usize) -> String {
    let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
    // SAFETY: dladdr fills `info` for an address of a loaded image.
    if unsafe { libc::dladdr(addr as *const c_void, &mut info) } == 0 || info.dli_fname.is_null() {
        return "(no image)".into();
    }
    // SAFETY: dladdr's file name is a NUL-terminated string of the loader.
    unsafe { CStr::from_ptr(info.dli_fname) }.to_string_lossy().into_owned()
}

#[cfg(windows)]
fn image_of(addr: usize) -> String {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleExW(flags: u32, name: *const u16, module: *mut *mut c_void) -> i32;
        fn GetModuleFileNameW(module: *mut c_void, name: *mut u16, len: u32) -> u32;
    }
    let mut module = std::ptr::null_mut();
    let mut buf = [0u16; 1024];
    // SAFETY: GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | UNCHANGED_REFCOUNT, then the module's file.
    unsafe {
        if GetModuleHandleExW(6, addr as *const u16, &mut module) == 0 {
            return "(no module)".into();
        }
        let n = GetModuleFileNameW(module, buf.as_mut_ptr(), buf.len() as u32) as usize;
        String::from_utf16_lossy(&buf[..n.min(buf.len())])
    }
}

fn names(rt: &str, rest: &[&str]) -> Result<String, String> {
    use objload::{caps, Arch};
    let runtime = runtime(rt)?;
    let system = objload::HERE;
    let arch = if cfg!(target_arch = "aarch64") { Arch::Aarch64 } else { Arch::X86_64 };
    let list = rest.contains(&"list");
    let mut allowed: Vec<String> = caps::allowed_c_names(system).into_iter().map(|(n, _)| n).collect();
    if let Some(i) = rest.iter().position(|a| *a == "also") {
        allowed.extend(rest.get(i + 1).ok_or("`also` takes a list of names")?.split(',').map(str::to_string));
    }
    let (mut bound, mut missing, mut stale) = (0, Vec::new(), Vec::new());
    let mut reasons: Vec<(&str, Vec<String>)> = Vec::new();
    let mut lines = Vec::new();
    for name in &allowed {
        let addr = runtime.c_address(name);
        let why = caps::absent(name, system, arch);
        match (addr, why) {
            (Some(a), None) => {
                bound += 1;
                if list {
                    lines.push(format!("{name} {}", image_of(a)));
                }
            }
            (Some(_), Some(_)) => stale.push(name.clone()),
            (None, Some(why)) => match reasons.iter_mut().find(|(w, _)| *w == why) {
                Some((_, names)) => names.push(name.clone()),
                None => reasons.push((why, vec![name.clone()])),
            },
            (None, None) => missing.push(name.clone()),
        }
    }
    let stated = reasons.iter().map(|(why, names)| format!("{} ({why}: {})", names.len(), if names.len() > 6 { format!("{}, ...", names[..6].join(", ")) } else { names.join(", ") })).collect::<Vec<_>>().join("; ");
    let absent: usize = reasons.iter().map(|(_, n)| n.len()).sum();
    let text = format!(
        "{system:?} {arch:?}: {} C names the loader allows without the system grant; {bound} have an address here; {absent} have none and no compiler emits them for this target: {}; STALE (an address, and on the absent list) {}: {}; MISSING (no address, no reason) {}: {}",
        allowed.len(),
        if stated.is_empty() { "none".into() } else { stated },
        stale.len(),
        stale.join(", "),
        missing.len(),
        missing.join(", ")
    );
    let text = if list { format!("{text}\n{}", lines.join("\n")) } else { text };
    // A hole lets a node ask for a name that does not bind; a stale reason states what is false.
    match (missing.is_empty(), stale.is_empty()) {
        (true, true) => Ok(format!("EVERY ALLOWED NAME BINDS OR IS STATED :: {text}")),
        (false, _) => Err(format!("HOLE :: {text}")),
        (true, false) => Err(format!("STALE :: {text}")),
    }
}
// ---- r8/J end ----
