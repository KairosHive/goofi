//! r11/U, r12/V, r13/W: the speed of two loaders in one process, against one runtime library.
//!
//! `speed <runtime library> <row>...` where a row is
//!   `load,<label>,<node directory>,<grant>,<libraries or ->,<rounds>`
//!   `loadq,...` the same load with the phase clock off, as a host that prints no phases loads
//!   `first,...` all that a host does for a load: the files read (their objects, and on Windows
//!       their import records), the grant's libraries opened, the load. Its parts are told.
//!   `call,<label>,<node directory>,<grant>,<input>,<calls in one round>,<rounds>`
//!   `fill,<label>,<node directory>,<grant>,<input>,<calls in one round>,<rounds>` the limit of
//!       the thread-local place: how many loads of the node, each dropped before the next, have
//!       a place of their own; how many images that stay have one; the time of a call with a
//!       place and without. Give it last: it can fill the place of a loader for good.
//!   `fillold,...` the same with the loader `old` first: the two loaders share the places that
//!       stay where they are the runtime library's (Windows) or the system's (macOS).
//!   `reload,<label>,<node directory>,<grant>[@<libraries>],<input>,<loads>,1` (r14/A) edits of
//!       a node with the loader `new`: each image loaded, called on this thread and on a second
//!       thread, dropped; then how many images are still mapped and held. Input `-`: no call. `reloadold,...` the same
//!       with the loader `old`. Each in a process of its own.
//!   `reloadkeep,...` (r15/L) the loader `new` with the range of every unmapped image kept (the
//!       rule before round 15). `stay,<label>,<dir>,<grant>[@<libraries>],-,<cap>,1`: images
//!       that all stay, until a load is refused or the cap. Each line ends with where the images
//!       lay and the memory of the process (resident and mapped, MiB) at load 100, at each
//!       1000th load and at the end.
//!   `firstaccess,<label>,<node directory>,<grant>,<input>,<threads>,1` (r14/A) the first call of
//!       a node on a new thread (its thread-locals made, a destructor registered) and the second.
//!       r16/L: with the arm `old, 5 % longer`, the loader `old` whose first call waits 5 % of
//!       its own time more: the control of what this runner resolves.
//!   `tls,<label>,<node directory>` (r16/L) what the thread-local template of the node's image
//!       holds, the loader `new`'s plan of the objects: each part and its bytes.
//! (`+` for the comma of a grant or of a list of libraries). One round more runs first and is
//! not counted.
//!
//! A load row times `load` (the directives, the parse, the gate, the map, the link, the
//! protection) and the lookup of the entry; the files are read before. A call row loads the node
//! once with each loader and times rounds of calls of its `process`.
//!
//! The arms of each round, in an order that turns by one each round: `old` (today's loader),
//! `new` (the proposed one), `old again` (the control: the same loader as `old`, measured as
//! one more arm; what separates its row from `old` is what this runner cannot resolve). A load
//! row has the arm `new again` as well, so that the two loaders take turns: a load is short, and
//! a loader that runs after the other one finds its own code cold (with three arms, the loader
//! that ran once in a round was 13 to 16 % slower than itself). A call row has the arm
//! `old, 5 % more calls`: its round does 5 % more work.
//!
//! One line for each arm: `SPEED <row> | <arm> | median <n> | min <n> | max <n> | <unit> | ...`,
//! then `SPEED <row> | new/old <ratio> | old again/old <ratio> | ...`.
//! A load row says the page faults of one load as well (0: the system does not count them).

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// `probe_sdk::VTable`, by its C layout.
#[repr(C)]
struct VTable {
    create: unsafe extern "C" fn() -> *mut c_void,
    destroy: unsafe extern "C" fn(*mut c_void),
    call: unsafe extern "C" fn(node: *mut c_void, input: *const f32, len: usize, reply: *mut c_void, give: Give),
}
type Give = unsafe extern "C" fn(reply: *mut c_void, status: i32, bytes: *const u8, len: usize);

unsafe extern "C" fn give(reply: *mut c_void, status: i32, _bytes: *const u8, len: usize) {
    *reply.cast::<(i32, usize)>() = (status, len);
}

/// The files of a node, in the order the host reads them: each `.o` and `.rlib`, sorted.
fn inputs(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?.filter_map(|e| Some(e.ok()?.path())).filter(|p| p.extension().is_some_and(|x| x == "o" || x == "rlib")).collect();
    files.sort();
    if files.is_empty() {
        return Err(format!("no .o file in {}", dir.display()));
    }
    Ok(files)
}

type Laps = Vec<(&'static str, Duration)>;

/// The page faults of this process so far, 0 when the system does not say: the faults of a load
/// are the pages it touched for the first time.
/// PROCESS_MEMORY_COUNTERS of this process (zero when the system does not answer).
#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct Counters {
    cb: u32,
    faults: u32,
    peak: usize,
    working_set: usize,
    rest: [usize; 6],
}

#[cfg(windows)]
fn counters() -> Counters {
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(process: isize, counters: *mut Counters, cb: u32) -> i32;
    }
    let mut c = Counters { cb: std::mem::size_of::<Counters>() as u32, ..Counters::default() };
    // SAFETY: the structure has the layout and the size the call is told.
    if unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) } == 0 {
        return Counters::default();
    }
    c
}

#[cfg(windows)]
fn faults() -> u64 {
    counters().faults as u64
}

#[cfg(unix)]
fn faults() -> u64 {
    extern "C" {
        fn getrusage(who: i32, usage: *mut [i64; 18]) -> i32;
    }
    let mut usage = [0i64; 18];
    // SAFETY: `struct rusage` of a 64-bit Linux or macOS is 18 words; word 8 is `ru_minflt`.
    if unsafe { getrusage(0, &mut usage) } != 0 {
        return 0;
    }
    usage[8] as u64
}

/// r15/L: the memory of this process, in bytes: resident, and mapped (every range the process
/// holds, with or without pages).
#[cfg(target_os = "linux")]
fn memory() -> (u64, u64) {
    let statm = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
    let f: Vec<u64> = statm.split_whitespace().filter_map(|v| v.parse().ok()).collect();
    extern "C" {
        fn sysconf(name: i32) -> i64;
    }
    // SAFETY: `_SC_PAGESIZE` is 30 on Linux.
    let page = unsafe { sysconf(30) } as u64;
    (f.get(1).copied().unwrap_or(0) * page, f.first().copied().unwrap_or(0) * page)
}

#[cfg(windows)]
fn memory() -> (u64, u64) {
    /// MEMORY_BASIC_INFORMATION of a 64-bit process.
    #[repr(C)]
    struct Region {
        base: usize,
        allocation_base: usize,
        allocation_protect: u32,
        partition: u16,
        size: usize,
        state: u32,
        protect: u32,
        kind: u32,
    }
    extern "system" {
        fn VirtualQuery(at: *const c_void, region: *mut Region, len: usize) -> usize;
    }
    let (mut at, mut mapped) = (0usize, 0u64);
    loop {
        // SAFETY: VirtualQuery fills one record for any address.
        let mut r: Region = unsafe { std::mem::zeroed() };
        if unsafe { VirtualQuery(at as *const c_void, &mut r, std::mem::size_of::<Region>()) } == 0 || r.size == 0 {
            break;
        }
        // MEM_FREE
        if r.state != 0x10000 {
            mapped += r.size as u64;
        }
        match r.base.checked_add(r.size) {
            Some(next) if next > at => at = next,
            _ => break,
        }
    }
    (counters().working_set as u64, mapped)
}

#[cfg(target_os = "macos")]
fn memory() -> (u64, u64) {
    /// mach_task_basic_info.
    #[repr(C)]
    struct Info {
        virtual_size: u64,
        resident_size: u64,
        resident_size_max: u64,
        times: [u32; 4],
        policy: i32,
        suspend_count: i32,
    }
    extern "C" {
        static mach_task_self_: u32;
        fn task_info(task: u32, flavor: u32, info: *mut Info, count: *mut u32) -> i32;
    }
    let mut info: Info = unsafe { std::mem::zeroed() };
    let mut count = (std::mem::size_of::<Info>() / 4) as u32;
    // SAFETY: MACH_TASK_BASIC_INFO (20) fills this structure; the count is its size in words.
    unsafe { task_info(mach_task_self_, 20, &mut info, &mut count) };
    (info.resident_size, info.virtual_size)
}

fn mib(bytes: u64) -> u64 {
    bytes >> 20
}

/// What the rows need of a loader, the same for both.
trait Loader {
    fn name(&self) -> &'static str;
    /// The objects of the files (the members of an archive).
    fn read(&self, files: &[PathBuf]) -> Result<Vec<Vec<u8>>, String>;
    /// Open the grant's libraries, when `libs` names some.
    fn libraries(&mut self, libs: &str, files: &[PathBuf]) -> Result<(), String>;
    /// All of a first load, as the host of this loader does it: the times of the files (the
    /// objects, then what more the import records cost), of the libraries, of the load.
    fn first(&mut self, files: &[PathBuf], libs: &str, grant: &str) -> Result<([Duration; 4], Laps), String>;
    /// One load that stays until `forget`: does the image have a place of its own for its
    /// thread-locals, and its entry.
    fn keep(&mut self, objects: &[&[u8]], grant: &str) -> Result<(bool, usize), String>;
    /// Drop the image of the last `keep`.
    fn forget_last(&mut self);
    fn forget(&mut self);
    /// One load: the time of it with the entry lookup, its phases, the entry. The image stays.
    fn load(&mut self, objects: &[&[u8]], grant: &str, phases: bool) -> Result<(Duration, Laps, usize), String>;
    /// r14/A: `loads` edits of a node: each image is loaded, called on this thread and on a
    /// second thread that lives through all of them, and dropped. The line of the row.
    fn reload(&mut self, objects: &[&[u8]], grant: &str, input: &[f32], loads: usize) -> Result<String, String>;
    /// r15/L: images of a node that all stay, until a load is refused, `cap` stay or the process
    /// is resident in more than 4 GiB. The line of the row.
    fn stay(&mut self, objects: &[&[u8]], grant: &str, cap: usize) -> Result<String, String>;
    /// r15/L: the bound of the retired ranges in bytes: the loader's own (None) or this one
    /// (`usize::MAX`: every range is kept, the rule before round 15).
    fn retired_bound(&mut self, bound: Option<usize>) -> Result<(), String>;
    /// r14/A: the first call of the node on a new thread and the second one, in ns. The image
    /// and its node are made at the first use and stay until `forget`.
    fn first_access(&mut self, objects: &[&[u8]], grant: &str, input: &[f32], stretch: f64) -> Result<[f64; 2], String>;
}

/// r16/L: wait about `ns` nanoseconds with no clock read: a count of loop steps, measured once.
/// A clock read costs some tens of nanoseconds, more than 5 % of a first call.
fn spin(ns: f64) {
    static STEP: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    let step = *STEP.get_or_init(|| {
        let n = 10_000_000u64;
        let start = Instant::now();
        for i in 0..n {
            std::hint::black_box(i);
        }
        start.elapsed().as_secs_f64() * 1e9 / n as f64
    });
    for i in 0..(ns / step) as u64 {
        std::hint::black_box(i);
    }
}

/// One call of a node: its status.
///
/// # Safety
///
/// `table` and `node` are a node's table and a node `create` made, of an image that stays.
unsafe fn call_node(table: usize, node: usize, input: &[f32]) -> i32 {
    let table = &*(table as *const VTable);
    let mut said = (0i32, 0usize);
    (table.call)(node as *mut c_void, input.as_ptr(), input.len(), (&mut said as *mut (i32, usize)).cast(), give);
    said.0
}

/// The table of a node's entry and a node of it.
///
/// # Safety
///
/// `entry` is the `probe_node` of an image that stays.
unsafe fn make_node(entry: usize) -> Result<(usize, usize), String> {
    let table = std::mem::transmute::<usize, extern "C" fn() -> *const VTable>(entry)();
    let node = ((*table).create)();
    if node.is_null() {
        return Err("the node's constructor panicked".into());
    }
    Ok((table as usize, node as usize))
}

/// A function of the runtime library that takes nothing, when it has it.
fn rt_fn<R>(symbol: Option<*const u8>) -> Option<extern "C" fn() -> R> {
    // SAFETY: the runtime's functions of these names take nothing.
    symbol.map(|f| unsafe { std::mem::transmute::<*const u8, extern "C" fn() -> R>(f) })
}

/// The files of a load: (the files, read the objects, read the import records) -> the objects,
/// the records, and the time of the objects alone when the records are a second read.
type Files<Import> = fn(&[PathBuf], bool, bool) -> Result<(Vec<Vec<u8>>, Vec<Import>, Option<Duration>), String>;

macro_rules! loader {
    ($name:ident, $krate:ident, $label:literal, $open:expr, $files:expr, $more:expr) => {
        struct $name {
            rt: $krate::Runtime,
            libs: Option<$krate::Libraries>,
            images: Vec<$krate::Image>,
            /// The node of `first_access`: its table and the node, of the last image.
            node: Option<(usize, usize)>,
        }

        impl $name {
            fn new(rt: &str) -> Result<$name, String> {
                let rt = $krate::Runtime::open(&[rt]).map_err(|e| format!("the runtime library: {e}"))?;
                if let Some(f) = rt.symbol("probe_rt_quiet") {
                    // SAFETY: the runtime's hook of this name takes nothing and answers nothing.
                    unsafe { std::mem::transmute::<*const u8, extern "C" fn()>(f)() };
                }
                Ok($name { rt, libs: None, images: Vec::new(), node: None })
            }

            fn load_one(&self, objects: &[&[u8]], grant: $krate::caps::Caps) -> Result<$krate::Image, String> {
                Ok(match &self.libs {
                    Some(libs) => $krate::load_granted(objects, &self.rt, grant, libs),
                    None => $krate::load(objects, &self.rt, grant),
                }?
                .0)
            }
        }

        impl Loader for $name {
            fn name(&self) -> &'static str {
                $label
            }
            fn read(&self, files: &[PathBuf]) -> Result<Vec<Vec<u8>>, String> {
                let read: Files<$krate::archive::Import> = $files;
                Ok(read(files, true, false)?.0)
            }
            fn libraries(&mut self, libs: &str, files: &[PathBuf]) -> Result<(), String> {
                self.libs = None;
                if libs == "-" {
                    return Ok(());
                }
                let names: Vec<&str> = libs.split(',').collect();
                let read: Files<$krate::archive::Import> = $files;
                let records = read(files, false, true)?.1;
                let open: fn(&[&str], &[$krate::archive::Import]) -> Result<$krate::Libraries, String> = $open;
                self.libs = Some(open(&names, &records).map_err(|e| format!("the grant's libraries: {e}"))?);
                Ok(())
            }
            fn first(&mut self, files: &[PathBuf], libs: &str, grant: &str) -> Result<([Duration; 4], Laps), String> {
                let grant = $krate::caps::Caps::parse_grant(grant)?;
                $krate::profile::take();
                let names: Vec<&str> = if libs == "-" { Vec::new() } else { libs.split(',').collect() };
                let read: Files<$krate::archive::Import> = $files;
                let start = Instant::now();
                // The import records as the host reads them: for a grant with libraries, on Windows.
                let (objects, records, alone) = read(files, true, libs != "-" && cfg!(windows))?;
                let read_all = start.elapsed();
                let open: fn(&[&str], &[$krate::archive::Import]) -> Result<$krate::Libraries, String> = $open;
                let granted = if libs == "-" { None } else { Some(open(&names, &records).map_err(|e| format!("the grant's libraries: {e}"))?) };
                let opened = start.elapsed();
                let slices: Vec<&[u8]> = objects.iter().map(|o| &**o).collect();
                // r15/L: the phases of the load, as a load row has them.
                $krate::profile::start();
                let loaded = match &granted {
                    Some(libs) => $krate::load_granted(&slices, &self.rt, grant, libs),
                    None => $krate::load(&slices, &self.rt, grant),
                };
                let (image, _) = loaded?;
                image.symbol("probe_node").ok_or("the object does not define `probe_node`")?;
                let all = start.elapsed();
                let laps = $krate::profile::take();
                drop(image);
                let alone = alone.unwrap_or(read_all);
                Ok(([alone, read_all - alone, opened - read_all, all - opened], laps))
            }
            fn keep(&mut self, objects: &[&[u8]], grant: &str) -> Result<(bool, usize), String> {
                let grant = $krate::caps::Caps::parse_grant(grant)?;
                let (image, _) = match &self.libs {
                    Some(libs) => $krate::load_granted(objects, &self.rt, grant, libs),
                    None => $krate::load(objects, &self.rt, grant),
                }?;
                let entry = image.symbol("probe_node").ok_or("the object does not define `probe_node`")? as usize;
                let own = image.tls_static();
                self.images.push(image);
                Ok((own, entry))
            }
            fn forget_last(&mut self) {
                self.images.pop();
            }
            fn forget(&mut self) {
                if let Some((table, node)) = self.node.take() {
                    // SAFETY: the node `create` made, of the last image, which is still here.
                    unsafe { ((*(table as *const VTable)).destroy)(node as *mut c_void) };
                }
                self.images.clear();
            }
            fn reload(&mut self, objects: &[&[u8]], grant: &str, input: &[f32], loads: usize) -> Result<String, String> {
                let grant = $krate::caps::Caps::parse_grant(grant)?;
                // The runtime library of round 14 holds an image while its code can run, and a
                // thread gives up the values of dropped images when it is told to drain.
                let drain = rt_fn::<()>(self.rt.symbol("goofi_rt_drain"));
                // The loader before round 14 does not tell the runtime library of its images.
                let held = rt_fn::<usize>(self.rt.symbol("goofi_rt_images_held")).filter(|_| $label == "new");
                let (ask, asked) = std::sync::mpsc::channel::<(usize, usize, usize)>();
                let (answer, answers) = std::sync::mpsc::channel::<i32>();
                let (mut loaded, mut failed) = (0, None);
                let more: More<$krate::Image> = $more;
                let mut seen = Seen::new(self.rt.symbol("goofi_rt_build_tag").map_or(0, |a| a as usize));
                let start = Instant::now();
                std::thread::scope(|s| -> Result<(), String> {
                    let second = s.spawn(move || {
                        for (image, table, node) in asked {
                            // SAFETY: the sender keeps the image and its node until it has the answer.
                            let status = unsafe {
                                (*(image as *const $krate::Image)).enter();
                                call_node(table, node, input)
                            };
                            if let Some(drain) = drain {
                                drain();
                            }
                            let _ = answer.send(status);
                        }
                    });
                    for n in 0..loads {
                        let image = match self.load_one(objects, grant) {
                            Ok(image) => image,
                            Err(why) => {
                                failed = Some(format!("load {}: {why}", n + 1));
                                break;
                            }
                        };
                        seen.image(image.range(), (more.data)(&image));
                        let entry = image.symbol("probe_node").ok_or("the object does not define `probe_node`")? as usize;
                        // SAFETY: the entry of this image, which stays until the end of the turn.
                        let (table, node) = unsafe { make_node(entry)? };
                        // No input: the node is made and dropped, and not called (the GPU
                        // bundle: a runner has no GPU).
                        let (mine, theirs) = if input.is_empty() {
                            (0, 0)
                        } else {
                            // SAFETY: the node of this image.
                            let mine = unsafe { call_node(table, node, input) };
                            ask.send((&image as *const $krate::Image as usize, table, node)).map_err(|e| e.to_string())?;
                            (mine, answers.recv().map_err(|e| e.to_string())?)
                        };
                        // SAFETY: the node `create` made; the second thread is done with it.
                        unsafe { ((*(table as *const VTable)).destroy)(node as *mut c_void) };
                        drop(image);
                        if let Some(drain) = drain {
                            drain();
                        }
                        if (mine, theirs) != (0, 0) {
                            failed = Some(format!("load {}: the calls answered the status {mine} and {theirs}", n + 1));
                            break;
                        }
                        loaded += 1;
                        seen.loaded(loaded);
                    }
                    drop(ask);
                    // A join waits for the end of the thread, its destructors included.
                    second.join().map_err(|_| "the second thread panicked".to_string())
                })?;
                let took = start.elapsed().as_secs_f64();
                let held = held.map_or("the loader gives the runtime library no image to hold".to_string(), |h| format!("held {}", h()));
                seen.end();
                Ok(format!(
                    "{loaded} of {loads} loads, {} then dropped; the first that fails: {}; after the second thread ended: images still mapped {}, {held} | {:.3} s | {}; retired ranges {}",
                    if input.is_empty() { "the node made and not called," } else { "each called on this thread and on a second thread," },
                    failed.unwrap_or("none".into()),
                    $krate::trace::images(),
                    took,
                    seen.say(),
                    (more.retired)().map_or("not counted".to_string(), |(n, bytes)| format!("{n}, {} MiB", mib(bytes as u64)))
                ))
            }
            fn stay(&mut self, objects: &[&[u8]], grant: &str, cap: usize) -> Result<String, String> {
                let grant = $krate::caps::Caps::parse_grant(grant)?;
                let more: More<$krate::Image> = $more;
                let mut seen = Seen::new(self.rt.symbol("goofi_rt_build_tag").map_or(0, |a| a as usize));
                let mut why = format!("{cap} stay, the cap of the row");
                let start = Instant::now();
                for n in 0..cap {
                    match self.load_one(objects, grant) {
                        Ok(image) => {
                            seen.image(image.range(), (more.data)(&image));
                            self.images.push(image);
                        }
                        Err(e) => {
                            why = format!("load {} is refused: {e}", n + 1);
                            break;
                        }
                    }
                    seen.loaded(n + 1);
                    if memory().0 > 4 << 30 {
                        why = format!("the process is resident in more than 4 GiB after load {}", n + 1);
                        break;
                    }
                }
                let stayed = self.images.len();
                seen.end();
                let said = format!("{stayed} images stay; the end: {why} | {:.3} s | {}", start.elapsed().as_secs_f64(), seen.say());
                self.forget();
                Ok(said)
            }
            fn retired_bound(&mut self, bound: Option<usize>) -> Result<(), String> {
                (more_bound::<$krate::Image>($more))(bound)
            }
            fn first_access(&mut self, objects: &[&[u8]], grant: &str, input: &[f32], stretch: f64) -> Result<[f64; 2], String> {
                if self.node.is_none() {
                    let grant = $krate::caps::Caps::parse_grant(grant)?;
                    let image = self.load_one(objects, grant)?;
                    let entry = image.symbol("probe_node").ok_or("the object does not define `probe_node`")? as usize;
                    self.images.push(image);
                    // SAFETY: the entry of an image that stays until `forget`.
                    self.node = Some(unsafe { make_node(entry)? });
                }
                let (table, node) = self.node.ok_or("no node")?;
                let image = self.images.last().ok_or("no image")?;
                std::thread::scope(|s| {
                    s.spawn(|| {
                        image.enter();
                        let start = Instant::now();
                        // SAFETY: the node of an image that stays; one thread calls it at a time.
                        let first = unsafe { call_node(table, node, input) };
                        // r16/L: the control arm waits `stretch` of its own time more; every
                        // arm reads the clock here, so the arms differ by the wait alone.
                        spin(start.elapsed().as_secs_f64() * 1e9 * stretch);
                        let middle = Instant::now();
                        // SAFETY: as above.
                        let second = unsafe { call_node(table, node, input) };
                        let end = Instant::now();
                        if (first, second) != (0, 0) {
                            return Err(format!("the calls answered the status {first} and {second}"));
                        }
                        Ok([(middle - start).as_secs_f64() * 1e9, (end - middle).as_secs_f64() * 1e9])
                    })
                    .join()
                    .map_err(|_| "the thread panicked".to_string())?
                })
            }
            fn load(&mut self, objects: &[&[u8]], grant: &str, phases: bool) -> Result<(Duration, Laps, usize), String> {
                let grant = $krate::caps::Caps::parse_grant(grant)?;
                // Forget an earlier clock; start one when the row wants the phases.
                $krate::profile::take();
                if phases {
                    $krate::profile::start();
                }
                let start = Instant::now();
                let loaded = match &self.libs {
                    Some(libs) => $krate::load_granted(objects, &self.rt, grant, libs),
                    None => $krate::load(objects, &self.rt, grant),
                };
                let (image, _) = loaded?;
                let entry = image.symbol("probe_node").ok_or("the object does not define `probe_node`")? as usize;
                let took = start.elapsed();
                let laps = $krate::profile::take();
                self.images.push(image);
                Ok((took, laps, entry))
            }
        }
    };
}

/// r15/L: what one loader has beside the other: the writable data of an image (macOS: a mapping
/// of its own), the retired ranges, and the bound of the retired ranges (true: keep every one).
struct More<I> {
    data: fn(&I) -> Option<(usize, usize)>,
    retired: fn() -> Option<(usize, usize)>,
    /// The bound of the retired ranges in bytes: the loader's own (None) or this one.
    bound: fn(Option<usize>) -> Result<(), String>,
}

fn more_bound<I>(more: More<I>) -> fn(Option<usize>) -> Result<(), String> {
    more.bound
}

/// r15/L: where the images of a row lay, in MiB from a symbol of the runtime library, and the
/// memory of the process at load 100, at each 1000th load and at the end.
struct Seen {
    rt: usize,
    first: Option<(usize, usize)>,
    low: usize,
    high: usize,
    bases: std::collections::HashSet<usize>,
    adjacent: usize,
    farthest: usize,
    last: Option<(usize, usize)>,
    samples: Vec<(usize, u64, u64)>,
    count: usize,
    images: usize,
}

impl Seen {
    fn new(rt: usize) -> Seen {
        Seen { rt, first: None, low: usize::MAX, high: 0, bases: Default::default(), adjacent: 0, farthest: 0, last: None, samples: Vec::new(), count: 0, images: 0 }
    }

    /// The code mapping of an image, and its data mapping when it has one of its own.
    fn image(&mut self, code: (usize, usize), data: Option<(usize, usize)>) {
        let end = data.map_or(code.0 + code.1, |d| (d.0 + d.1).max(code.0 + code.1));
        let start = data.map_or(code.0, |d| d.0.min(code.0));
        self.images += 1;
        self.first.get_or_insert((code.0, end - start));
        self.low = self.low.min(start);
        self.high = self.high.max(end);
        self.bases.insert(code.0);
        if data.is_none_or(|d| d.0 == code.0 + code.1 || d.0 == code.0) {
            self.adjacent += 1;
        }
        self.farthest = self.farthest.max(end - start);
        self.last = Some((code.0, end - start));
    }

    fn loaded(&mut self, n: usize) {
        self.count = n;
        if n == 100 || n % 1000 == 0 {
            let (resident, mapped) = memory();
            self.samples.push((n, resident, mapped));
        }
    }

    fn end(&mut self) {
        if self.samples.last().is_none_or(|s| s.0 != self.count) {
            let (resident, mapped) = memory();
            self.samples.push((self.count, resident, mapped));
        }
    }

    fn say(&self) -> String {
        let at = |a: usize| (a as i64 - self.rt as i64) / (1 << 20);
        let (first, size) = self.first.unwrap_or((self.rt, 0));
        let memory: Vec<String> = self.samples.iter().map(|(n, r, m)| format!("{n}: {}/{}", mib(*r), mib(*m))).collect();
        format!(
            "image {} MiB, the first at {} MiB from the runtime, the last at {} MiB; span {} MiB; {} different code addresses; data after its code {} of {}, the farthest from code to data end {} MiB; memory in MiB resident/mapped at load {}",
            mib(size as u64),
            at(first),
            self.last.map_or(0, |l| at(l.0)),
            mib(self.high.saturating_sub(self.low) as u64),
            self.bases.len(),
            self.adjacent,
            self.images,
            mib(self.farthest as u64),
            memory.join(", ")
        )
    }
}

/// The files of a first load, for a loader that reads an archive's objects and, a second time
/// and whole, its import records (the host of rounds 8 to 12).
#[cfg(not(all(feature = "a_walk", feature = "b_walk")))]
macro_rules! two_reads {
    ($krate:ident) => {
        |files, objects, records| {
            let start = Instant::now();
            let mut all = Vec::new();
            for f in files.iter().filter(|_| objects) {
                if f.extension().is_some_and(|x| x == "rlib") {
                    all.extend($krate::archive::read_objects(f).map_err(|e| format!("{}: {e}", f.display()))?);
                } else {
                    all.push(std::fs::read(f).map_err(|e| format!("{}: {e}", f.display()))?);
                }
            }
            let alone = start.elapsed();
            let mut out = Vec::new();
            for p in files.iter().filter(|p| records && p.extension().is_some_and(|x| x == "rlib")) {
                let bytes = std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?;
                out.extend($krate::archive::imports(&bytes).map_err(|e| format!("{}: {e}", p.display()))?);
            }
            Ok((all, out, Some(alone)))
        }
    };
}

/// The same for a loader with `archive::read_files` (round 13): no walk reads the metadata.
#[cfg(any(feature = "a_walk", feature = "b_walk"))]
macro_rules! one_walk {
    ($krate:ident) => {
        |files, objects, records| {
            // As the study's host: the objects, then the records of the archives in a second walk.
            let start = Instant::now();
            let all = if objects { $krate::archive::read_files(files, true, false)?.objects } else { Vec::new() };
            let alone = start.elapsed();
            let archives: Vec<PathBuf> = files.iter().filter(|p| records && p.extension().is_some_and(|x| x == "rlib" || x == "lib")).cloned().collect();
            Ok((all, $krate::archive::read_files(&archives, false, true)?.imports, Some(alone)))
        }
    };
}

/// r14/A: the host of round 14: the objects and the import records in one call.
#[cfg(feature = "b_call")]
macro_rules! one_call {
    ($krate:ident) => {
        |files, objects, records| {
            let all = $krate::archive::read_files(files, objects, records)?;
            Ok((all.objects, all.imports, None))
        }
    };
}

// r15/L: what a loader tells of its images and its retired ranges. Only a loader with the bound
// of round 15 (the feature `b_bound` for arm `new`) has them.
macro_rules! no_bound {
    ($name:literal) => {
        More { data: |_| None, retired: || None, bound: |bound| if bound == Some(usize::MAX) { Ok(()) } else { Err(concat!("the loader `", $name, "` has no bound of its retired ranges").into()) } }
    };
}
#[cfg(feature = "b_bound")]
macro_rules! new_more {
    () => {
        More { data: |i: &objload::Image| Some(i.data()), retired: || Some(objload::image::retired()), bound: |bound| { objload::image::set_retired_bound(bound.unwrap_or(objload::image::RETIRED)); Ok(()) } }
    };
}
#[cfg(not(feature = "b_bound"))]
macro_rules! new_more {
    () => {
        no_bound!("new")
    };
}

#[cfg(not(feature = "a_walk"))]
loader!(Old, objload_old, "old", |names, records| objload_old::Libraries::open(names, records), two_reads!(objload_old), no_bound!("old"));
#[cfg(feature = "a_walk")]
loader!(Old, objload_old, "old", |names, records| objload_old::Libraries::open(names, records), one_walk!(objload_old), no_bound!("old"));
#[cfg(not(any(feature = "b_walk", feature = "b_call")))]
loader!(New, objload, "new", |names, records| objload::Libraries::open(names, records), two_reads!(objload), new_more!());
#[cfg(all(feature = "b_walk", not(feature = "b_call")))]
loader!(New, objload, "new", |names, records| objload::Libraries::open(names, records), one_walk!(objload), new_more!());
#[cfg(feature = "b_call")]
loader!(New, objload, "new", |names, records| objload::Libraries::open(names, records), one_call!(objload), new_more!());

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    v[v.len() / 2]
}

fn line(row: &str, arm: &str, samples: &[f64], unit: &str, more: &str) {
    let (min, max) = (samples.iter().cloned().fold(f64::INFINITY, f64::min), samples.iter().cloned().fold(0.0, f64::max));
    println!("SPEED {row} | {arm} | median {:.3} | min {min:.3} | max {max:.3} | {unit} | n {}{more}", median(samples.to_vec()), samples.len());
}

fn verdict(row: &str, arms: &[(&str, Vec<f64>)]) {
    let of = |name: &str| arms.iter().find(|a| a.0 == name).map(|a| median(a.1.clone()));
    let (Some(old), Some(new), Some(again)) = (of("old"), of("new"), of("old again")) else { return };
    if old < 0.001 || new < 0.001 {
        // A part that this system does not have, or one of some tens of nanoseconds: two
        // readings of the clock, and no work of a loader between them.
        return;
    }
    let more = of("old, 5 % more calls").map(|m| format!(" | old, 5 % more calls/old {:.3}", m / old)).unwrap_or_default();
    let more = of("old, 5 % longer").map(|m| format!("{more} | old, 5 % longer/old {:.3}", m / old)).unwrap_or(more);
    let more = of("new again").map(|m| format!("{more} | new again/new {:.3}", m / new)).unwrap_or(more);
    println!("SPEED {row} | new/old {:.3} | old again/old {:.3}{more}", new / old, again / old);
}

fn load_row(label: &str, dir: &str, grant: &str, libs: &str, rounds: usize, phases: bool, old: &mut Old, new: &mut New) -> Result<(), String> {
    let row = if phases { format!("load {label}") } else { format!("load {label}, no phases") };
    let files = inputs(Path::new(dir))?;
    let objects = old.read(&files)?;
    let slices: Vec<&[u8]> = objects.iter().map(|o| &**o).collect();
    old.libraries(libs, &files)?;
    new.libraries(libs, &files)?;
    // arm, the samples of the whole, the samples of each phase.
    let mut arms: Vec<(&str, Vec<f64>, Vec<(&'static str, Vec<f64>)>)> = ["old", "new", "old again", "new again"].into_iter().map(|arm| (arm, Vec::new(), Vec::new())).collect();
    // The page faults of each load of an arm.
    let mut touched: Vec<Vec<f64>> = vec![Vec::new(); arms.len()];
    // One load of each first, not counted: the pages of the files and the first use of each path.
    for round in 0..rounds + 1 {
        for k in 0..arms.len() {
            let a = (k + round) % arms.len();
            let before = faults();
            let (took, laps, _) = match arms[a].0 {
                "new" | "new again" => new.load(&slices, grant, phases)?,
                _ => old.load(&slices, grant, phases)?,
            };
            let after = faults();
            if round == 0 {
                continue;
            }
            // The counter of Windows has 32 bits.
            touched[a].push((after.wrapping_sub(before) & 0xffff_ffff) as f64);
            arms[a].1.push(took.as_secs_f64() * 1e3);
            for (phase, d) in laps {
                match arms[a].2.iter_mut().find(|p| p.0 == phase) {
                    Some(p) => p.1.push(d.as_secs_f64() * 1e3),
                    None => arms[a].2.push((phase, vec![d.as_secs_f64() * 1e3])),
                }
            }
        }
        // The images of this round go: a pinned one stays mapped, as in a host.
        old.images.clear();
        new.images.clear();
    }
    for ((arm, samples, phases), touched) in arms.iter().zip(&touched) {
        let split: Vec<String> = phases.iter().map(|(p, s)| format!("{p} {:.3}", median(s.clone()))).collect();
        let (low, high) = (touched.iter().cloned().fold(f64::INFINITY, f64::min), touched.iter().cloned().fold(0.0, f64::max));
        line(&row, arm, samples, "ms", &format!(" | {} objects | phases (medians): {} | page faults of a load: median {}, min {low}, max {high}", objects.len(), split.join(", "), median(touched.clone())));
    }
    verdict(&row, &arms.iter().map(|a| (a.0, a.1.clone())).collect::<Vec<_>>());
    Ok(())
}

/// All of a first load, in rounds, the arms in turn as in a load row.
fn first_row(label: &str, dir: &str, grant: &str, libs: &str, rounds: usize, old: &mut Old, new: &mut New) -> Result<(), String> {
    let row = format!("first {label}");
    let files = inputs(Path::new(dir))?;
    let names = ["old", "new", "old again", "new again"];
    // arm: the whole, the objects, the records, the libraries, the load; then the page faults.
    let mut arms: Vec<[Vec<f64>; 6]> = names.iter().map(|_| Default::default()).collect();
    let mut phases: Vec<Vec<(&'static str, Vec<f64>)>> = names.iter().map(|_| Vec::new()).collect();
    let mut opening = [0.0; 2];
    for round in 0..rounds + 1 {
        for k in 0..names.len() {
            let a = (k + round) % names.len();
            let before = faults();
            let (parts, laps) = match names[a] {
                "new" | "new again" => new.first(&files, libs, grant)?,
                _ => old.first(&files, libs, grant)?,
            };
            let after = faults();
            let ms: Vec<f64> = parts.iter().map(|d| d.as_secs_f64() * 1e3).collect();
            if round == 0 {
                // The first time a loader opens the libraries in this process.
                if a < 2 {
                    opening[a] = ms[2];
                }
                continue;
            }
            arms[a][0].push(ms.iter().sum());
            for (k, part) in ms.iter().enumerate() {
                arms[a][k + 1].push(*part);
            }
            arms[a][5].push((after.wrapping_sub(before) & 0xffff_ffff) as f64);
            for (phase, d) in laps {
                match phases[a].iter_mut().find(|p| p.0 == phase) {
                    Some(p) => p.1.push(d.as_secs_f64() * 1e3),
                    None => phases[a].push((phase, vec![d.as_secs_f64() * 1e3])),
                }
            }
        }
    }
    for ((name, arm), phases) in names.iter().zip(&arms).zip(&phases) {
        let m = |k: usize| median(arm[k].clone());
        let split: Vec<String> = phases.iter().map(|(p, s)| format!("{p} {:.3}", median(s.clone()))).collect();
        line(&row, name, &arm[0], "ms", &format!(" | medians: the objects read {:.3}, the import records more {:.3}, the libraries opened {:.3}, the load {:.3} | page faults {} | phases of the load (medians): {}", m(1), m(2), m(3), m(4), m(5), split.join(", ")));
    }
    // r15/L: each phase of the load, new over old.
    for (phase, _) in &phases[0] {
        let of = |a: usize| phases[a].iter().find(|p| p.0 == *phase).map(|p| p.1.clone()).unwrap_or_default();
        verdict(&format!("{row}, phase {phase}"), &names.iter().enumerate().map(|(a, n)| (*n, of(a))).collect::<Vec<_>>());
    }
    println!("SPEED {row} | the libraries opened for the first time in the process: old {:.3} ms, new {:.3} ms", opening[0], opening[1]);
    verdict(&row, &names.iter().zip(&arms).map(|(n, a)| (*n, a[0].clone())).collect::<Vec<_>>());
    for (k, part) in ["the objects read", "the import records more", "the libraries opened", "the load"].iter().enumerate() {
        verdict(&format!("{row}, {part}"), &names.iter().zip(&arms).map(|(n, a)| (*n, a[k + 1].clone())).collect::<Vec<_>>());
    }
    Ok(())
}

/// The limit of the thread-local place, for one loader. An image's state is `Ok(true)` (its
/// thread-locals are at a fixed offset from the thread pointer), `Ok(false)` (the loader gave it
/// another form: a call for each access on Linux, the runtime library's arena on Windows, a
/// key on macOS) or the refusal of the load.
fn fill_arm(row: &str, call: &Call, loader: &mut dyn Loader, objects: &[&[u8]]) -> Result<(), String> {
    const LOADS: usize = 1500;
    let arm = loader.name();
    let input: Vec<f32> = call.input.split(';').map(|v| v.trim().parse::<f32>().map_err(|_| format!("`{v}` is not a number"))).collect::<Result<_, _>>()?;
    let say = |s: &Result<(bool, usize), String>| match s {
        Ok((true, _)) => "at a fixed offset".to_string(),
        Ok((false, _)) => "not at a fixed offset".to_string(),
        Err(why) => format!("the load fails: {why}"),
    };
    // Image 1 stays. Then loads, each image dropped before the next: the first that is not as
    // image 1.
    let first = match loader.keep(objects, call.grant) {
        Ok(first) => first,
        Err(why) => {
            // The place is full already: the other loader of this process filled it for good.
            println!("SPEED {row} | {arm} | image 1: the load fails: {why}");
            return Ok(());
        }
    };
    let mut entries = vec![first];
    let (mut same, mut other) = (1, None);
    for n in 1..LOADS {
        let state = loader.keep(objects, call.grant);
        if state.is_ok() {
            loader.forget_last();
        }
        if state.as_ref().map(|s| s.0).map_err(|_| ()) != Ok(first.0) {
            other = Some(format!("load {}: {}", n + 1, say(&state)));
            break;
        }
        same += 1;
    }
    println!("SPEED {row} | {arm} | image 1 stays; loads, each image dropped before the next: load 1: {}; {same} of {LOADS} loads are so; the first that is not: {}", say(&Ok(first)), other.unwrap_or("none".into()));
    // Then every image stays: how many more are as image 1, and what the next one gets. A
    // bundle with libraries is large: fewer of them.
    let stay = if call.libs == "-" { LOADS } else { 300 };
    let (mut same, mut other) = (0, None);
    for n in 0..stay {
        let state = loader.keep(objects, call.grant);
        match &state {
            Ok((fixed, _)) if *fixed == first.0 => same += 1,
            Ok(image) => {
                entries.push(*image);
                other = Some(format!("image {}: {}", n + 2, say(&state)));
                break;
            }
            Err(_) => {
                other = Some(format!("image {}: {}", n + 2, say(&state)));
                break;
            }
        }
    }
    println!("SPEED {row} | {arm} | then images that stay: {same} more of {stay} are as image 1; the first that is not: {}", other.unwrap_or("none".into()));
    // The time of a call of the first image and of the one that is not as it, in turn.
    let mut nodes = Vec::new();
    for (_, entry) in &entries {
        // SAFETY: `probe_node` is the entry `probe_sdk::export!` defines; the table has the C layout.
        unsafe {
            let table = &*std::mem::transmute::<usize, extern "C" fn() -> *const VTable>(*entry)();
            let node = (table.create)();
            if node.is_null() {
                return Err("the node's constructor panicked".into());
            }
            nodes.push((table, node));
        }
    }
    let mut samples: Vec<Vec<f64>> = vec![Vec::new(); nodes.len()];
    let mut said = (0i32, 0usize);
    for round in 0..call.rounds + 1 {
        for (k, (table, node)) in nodes.iter().enumerate() {
            let start = Instant::now();
            for _ in 0..call.calls {
                // SAFETY: the node of this table; `give` writes the status and the length.
                unsafe { (table.call)(*node, input.as_ptr(), input.len(), (&mut said as *mut (i32, usize)).cast(), give) };
            }
            if round > 0 {
                samples[k].push(start.elapsed().as_secs_f64() * 1e9 / call.calls as f64);
            }
        }
    }
    for (entry, samples) in entries.iter().zip(&samples) {
        line(row, &format!("{arm}, an image with its thread-locals {}", say(&Ok(*entry))), samples, "ns for each call", &format!(" | status {}", said.0));
    }
    for (table, node) in nodes {
        // SAFETY: the node `create` made.
        unsafe { (table.destroy)(node) };
    }
    loader.forget();
    Ok(())
}

fn fill_row(call: &Call, old_first: bool, old: &mut Old, new: &mut New) -> Result<(), String> {
    let row = format!("fill {}", call.label);
    let files = inputs(Path::new(call.dir))?;
    let objects = old.read(&files)?;
    let slices: Vec<&[u8]> = objects.iter().map(|o| &**o).collect();
    old.libraries(call.libs, &files)?;
    new.libraries(call.libs, &files)?;
    old.forget();
    new.forget();
    // The second arm finds what the first left: places that stay are gone for both where the
    // two loaders share them (the arena of the runtime library on Windows, the keys of macOS).
    if old_first {
        fill_arm(&row, call, old, &slices)?;
        return fill_arm(&row, call, new, &slices);
    }
    fill_arm(&row, call, new, &slices)?;
    fill_arm(&row, call, old, &slices)
}

/// r15/L part 2: images of a node that all stay, with the loader `new` alone. `fillcall`: the
/// host's rule of a full arena (`objload::image::load_or_call_model`): a load the arena has no
/// place for gets the node built again with the call model (`-Z tls-model=emulated`), once for
/// this build of the node, with the command of its first build (`<dir>.rustc`, the parity
/// driver writes it). `fillnorule`: the host without the rule. The line: how many images stay
/// in the arena and with the call model, the first refusal, why the call model, the time of the
/// second build; then the time of a call of an image of each kind, in turn.
#[cfg(not(feature = "b_norule"))]
fn fill_call_row(call: &Call, rule: bool, new: &mut New) -> Result<(), String> {
    let row = format!("fill {}", call.label);
    let arm = if rule { "new, the host's rule of a full arena" } else { "new, a host without the rule" };
    // Input `-`: the node is not called (a bundle whose call needs a device).
    let input: Vec<f32> = call.input.split(';').filter(|v| *v != "-").map(|v| v.trim().parse::<f32>().map_err(|_| format!("`{v}` is not a number"))).collect::<Result<_, _>>()?;
    let files = inputs(Path::new(call.dir))?;
    let objects = new.read(&files)?;
    let slices: Vec<&[u8]> = objects.iter().map(|o| &**o).collect();
    new.libraries(call.libs, &files)?;
    new.forget();
    let grant = call.grant;
    let mut built: Option<Vec<Vec<u8>>> = None;
    let mut build_time = None;
    let command = format!("{}.rustc", call.dir);
    let mut emulated = |_: &objload::image::NoPlace| -> Result<Vec<Vec<u8>>, String> {
        if let Some(objects) = &built {
            return Ok(objects.clone());
        }
        let start = Instant::now();
        let objects = build_call_model(&command)?;
        build_time = Some(start.elapsed());
        built = Some(objects.clone());
        Ok(objects)
    };
    let (mut arena, mut called, mut why, mut end) = (Vec::new(), Vec::new(), None, None);
    let start = Instant::now();
    for n in 0..call.calls {
        let loaded = if rule {
            objload::image::load_or_call_model(&slices, |o| new.keep(o, grant), &mut emulated)
        } else {
            new.keep(&slices, grant).map(|k| (k, None))
        };
        match loaded {
            Ok(((true, entry), _)) => arena.push(entry),
            Ok(((false, entry), said)) => {
                called.push(entry);
                why = why.or(said);
            }
            Err(e) => {
                end = Some(format!("image {} is refused: {e}", n + 1));
                break;
            }
        }
        if (n + 1) % 1000 == 0 && memory().0 > 4 << 30 {
            end = Some(format!("the process is resident in more than 4 GiB after image {}", n + 1));
            break;
        }
    }
    let took = start.elapsed();
    println!(
        "SPEED {row} | {arm} | {} images stay: {} with their thread-locals in the arena, {} with the call model; the end: {} | {:.3} s | why the call model: {} | the second build: {}",
        arena.len() + called.len(),
        arena.len(),
        called.len(),
        end.unwrap_or(format!("none of {}", call.calls)),
        took.as_secs_f64(),
        why.unwrap_or("-".into()),
        build_time.map_or("none".into(), |t| format!("{:.3} s", t.as_secs_f64()))
    );
    let entries: Vec<(&str, usize)> = [("in the arena", arena.first()), ("with the call model", called.first())].into_iter().filter_map(|(k, e)| e.map(|e| (k, *e))).filter(|_| call.input != "-").collect();
    let mut nodes = Vec::new();
    for (_, entry) in &entries {
        // SAFETY: the `probe_node` of an image that stays until `forget`.
        nodes.push(unsafe { make_node(*entry)? });
    }
    let mut samples: Vec<Vec<f64>> = vec![Vec::new(); nodes.len()];
    let mut status = 0;
    for round in 0..call.rounds + 1 {
        for (k, (table, node)) in nodes.iter().enumerate() {
            let start = Instant::now();
            for _ in 0..200_000 {
                // SAFETY: a node of an image that stays.
                status = unsafe { call_node(*table, *node, &input) };
            }
            if round > 0 {
                samples[k].push(start.elapsed().as_secs_f64() * 1e9 / 200_000.0);
            }
        }
    }
    for ((kind, _), samples) in entries.iter().zip(&samples) {
        line(&row, &format!("{arm}, an image {kind}"), samples, "ns for each call", &format!(" | status {status}"));
    }
    for (table, node) in nodes {
        // SAFETY: the node `create` made.
        unsafe { ((*(table as *const VTable)).destroy)(node as *mut c_void) };
    }
    new.forget();
    Ok(())
}

/// The objects of a node built again with the call model of thread-locals: its first build's
/// command (`<dir>.rustc`, one argument a line), into the directory `<dir>-call`.
#[cfg(not(feature = "b_norule"))]
fn build_call_model(command: &str) -> Result<Vec<Vec<u8>>, String> {
    let text = std::fs::read_to_string(command).map_err(|e| format!("{command}: {e}"))?;
    let mut args: Vec<String> = text.lines().map(str::to_string).collect();
    let program = args.remove(0);
    let at = args.iter().position(|a| a == "--out-dir").ok_or("the command has no `--out-dir`")? + 1;
    let out = format!("{}-call", args[at]);
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    args[at] = out.clone();
    args.extend(["-Z".to_string(), "tls-model=emulated".to_string()]);
    let done = std::process::Command::new(program).args(&args).env("RUSTC_BOOTSTRAP", "1").output().map_err(|e| e.to_string())?;
    if !done.status.success() {
        return Err(format!("rustc: {}", String::from_utf8_lossy(&done.stderr).lines().find(|l| l.starts_with("error")).unwrap_or("failed")));
    }
    inputs(Path::new(&out))?.iter().map(|f| std::fs::read(f).map_err(|e| e.to_string())).collect()
}

/// r14/A: a reload row, for one loader: run it in a process of its own (`reload` the loader
/// `new`, `reloadold` the loader `old`), for the loader before round 14 keeps the place of an
/// image that registered a thread-local destructor.
fn reload_row(call: &Call, kind: &str, old: &mut Old, new: &mut New) -> Result<(), String> {
    let old_arm = kind == "reloadold";
    let row = format!("reload {}", call.label);
    let input: Vec<f32> = call.input.split(';').filter(|v| *v != "-").map(|v| v.trim().parse::<f32>().map_err(|_| format!("`{v}` is not a number"))).collect::<Result<_, _>>()?;
    let files = inputs(Path::new(call.dir))?;
    let objects = old.read(&files)?;
    let slices: Vec<&[u8]> = objects.iter().map(|o| &**o).collect();
    let loader: &mut dyn Loader = if old_arm { old } else { new };
    loader.libraries(call.libs, &files)?;
    // r15/L: `reloadkeep` is the loader `new` with every retired range kept, as before round
    // 15: the broken variant of the bound. `stay`: every image stays.
    loader.retired_bound((kind == "reloadkeep" || old_arm).then_some(usize::MAX))?;
    let arm = if kind == "reloadkeep" { "new, every retired range kept" } else { loader.name() };
    let said = match kind {
        "stay" => loader.stay(&slices, call.grant, call.calls)?,
        _ => loader.reload(&slices, call.grant, &input, call.calls)?,
    };
    println!("SPEED {} | {arm} | {said}", if kind == "stay" { format!("stay {}", call.label) } else { row });
    Ok(())
}

/// r14/A: the cost of the first access of a node's thread-locals on a thread: the first call of
/// a node on a new thread, then its second call, the arms in turn as in a call row.
fn first_access_row(call: &Call, rt: &str, old: &mut Old, new: &mut New) -> Result<(), String> {
    let row = format!("first access {}", call.label);
    let input: Vec<f32> = call.input.split(';').map(|v| v.trim().parse::<f32>().map_err(|_| format!("`{v}` is not a number"))).collect::<Result<_, _>>()?;
    let files = inputs(Path::new(call.dir))?;
    let objects = old.read(&files)?;
    let slices: Vec<&[u8]> = objects.iter().map(|o| &**o).collect();
    old.libraries("-", &files)?;
    new.libraries("-", &files)?;
    old.forget();
    new.forget();
    // The arm `old again` is the loader `old` once more, with an image of its own; the arm
    // `old, 5 % longer` too, its first call made 5 % longer.
    let mut again = Old::new(rt)?;
    let mut longer = Old::new(rt)?;
    let names = ["old", "new", "old again", "old, 5 % longer"];
    let mut first: Vec<Vec<f64>> = vec![Vec::new(); names.len()];
    let mut second: Vec<Vec<f64>> = vec![Vec::new(); names.len()];
    for round in 0..call.calls + 1 {
        for k in 0..names.len() {
            let a = (k + round) % names.len();
            let [one, two] = match a {
                0 => old.first_access(&slices, call.grant, &input, 0.0)?,
                1 => new.first_access(&slices, call.grant, &input, 0.0)?,
                2 => again.first_access(&slices, call.grant, &input, 0.0)?,
                _ => longer.first_access(&slices, call.grant, &input, 0.05)?,
            };
            if round > 0 {
                first[a].push(one);
                second[a].push(two);
            }
        }
    }
    for (a, name) in names.iter().enumerate() {
        line(&row, name, &first[a], "ns of the first call on a new thread", &format!(" | the second call: median {:.1} ns", median(second[a].clone())));
    }
    verdict(&row, &names.iter().enumerate().map(|(a, n)| (*n, first[a].clone())).collect::<Vec<_>>());
    verdict(&format!("{row}, the second call"), &names.iter().enumerate().map(|(a, n)| (*n, second[a].clone())).collect::<Vec<_>>());
    old.forget();
    new.forget();
    again.forget();
    longer.forget();
    Ok(())
}

/// r16/L: the parts of a node's thread-local template, by the plan of the loader `new`: the
/// largest first.
#[cfg(feature = "b_parts")]
fn tls_row(label: &str, dir: &str, new: &mut New) -> Result<(), String> {
    let files = inputs(Path::new(dir))?;
    let objects = new.read(&files)?;
    let slices: Vec<&[u8]> = objects.iter().map(|o| &**o).collect();
    let plan = objload::plan::Plan::new(&slices)?;
    let mut parts = plan.tls_parts();
    parts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let template = plan.tls();
    println!("SPEED tls {label} | template {} bytes, alignment {} | {} parts, {} bytes", template.size, template.align, parts.len(), parts.iter().map(|p| p.1).sum::<usize>());
    for (name, size) in parts {
        println!("SPEED tls {label} | {size} | {name}");
    }
    Ok(())
}

/// The fields of a call row.
struct Call<'a> {
    label: &'a str,
    dir: &'a str,
    grant: &'a str,
    /// A fill row: the grant's libraries, `-` for none.
    libs: &'a str,
    input: &'a str,
    calls: usize,
    rounds: usize,
}

fn call_row(row: &Call, old: &mut Old, new: &mut New) -> Result<(), String> {
    let Call { label, dir, grant, input, calls, rounds, .. } = *row;
    let row = format!("call {label}");
    let input: Vec<f32> = input.split(';').map(|v| v.trim().parse::<f32>().map_err(|_| format!("`{v}` is not a number"))).collect::<Result<_, _>>()?;
    let files = inputs(Path::new(dir))?;
    let objects = old.read(&files)?;
    let slices: Vec<&[u8]> = objects.iter().map(|o| &**o).collect();
    old.libraries("-", &files)?;
    new.libraries("-", &files)?;
    let more = calls + calls / 20;
    // arm, the entry of its image, the calls of one round.
    let entries = [("old", old.load(&slices, grant, false)?.2, calls), ("new", new.load(&slices, grant, false)?.2, calls), ("old again", old.load(&slices, grant, false)?.2, calls), ("old, 5 % more calls", old.load(&slices, grant, false)?.2, more)];
    let mut arms: Vec<(&str, Vec<f64>)> = entries.iter().map(|e| (e.0, Vec::new())).collect();
    let mut nodes = Vec::new();
    let mut said = (0i32, 0usize);
    for (_, entry, _) in &entries {
        // SAFETY: `probe_node` is the entry `probe_sdk::export!` defines; the table has the C layout.
        unsafe {
            let table = &*std::mem::transmute::<usize, extern "C" fn() -> *const VTable>(*entry)();
            let node = (table.create)();
            if node.is_null() {
                return Err("the node's constructor panicked".into());
            }
            nodes.push((table, node));
        }
    }
    for round in 0..rounds + 1 {
        for k in 0..arms.len() {
            let a = (k + round) % arms.len();
            let (table, node) = nodes[a];
            let n = entries[a].2;
            let start = Instant::now();
            for _ in 0..n {
                // SAFETY: the node of this table; `give` writes the status and the length.
                unsafe { (table.call)(node, input.as_ptr(), input.len(), (&mut said as *mut (i32, usize)).cast(), give) };
            }
            let took = start.elapsed();
            if said.0 != 0 {
                return Err(format!("the call of arm `{}` answered an error", arms[a].0));
            }
            if round > 0 {
                // The time of one round, as nanoseconds for each of `calls` calls: the arm with
                // more calls shows its 5 %.
                arms[a].1.push(took.as_secs_f64() * 1e9 / calls as f64);
            }
        }
    }
    for (table, node) in nodes {
        // SAFETY: the node `create` made.
        unsafe { (table.destroy)(node) };
    }
    for (arm, samples) in &arms {
        line(&row, arm, samples, "ns for each call", &format!(" | {calls} calls in a round, reply of {} bytes", said.1));
    }
    verdict(&row, &arms);
    Ok(())
}

/// r15/L, Task 2: what a thread that never runs a node costs, with the runtime library loaded (on
/// Windows its TLS block holds the thread-local arena, which the system makes for every thread):
/// `n` threads made and joined one by one, then 200 threads alive at once.
fn threads_row(label: &str, n: usize) -> Result<(), String> {
    let spawn = || std::thread::Builder::new().spawn(|| ()).map_err(|e| format!("a thread: {e}"));
    for _ in 0..20 {
        spawn()?.join().map_err(|_| "a thread panicked")?;
    }
    let mut times = Vec::with_capacity(n);
    for _ in 0..n {
        let t = Instant::now();
        spawn()?.join().map_err(|_| "a thread panicked")?;
        times.push(t.elapsed().as_secs_f64() * 1e6);
    }
    line(&format!("threads {label}"), "made and joined", &times, "us", "");
    const ALIVE: usize = 200;
    let (start, end) = (std::sync::Arc::new(std::sync::Barrier::new(ALIVE + 1)), std::sync::Arc::new(std::sync::Barrier::new(ALIVE + 1)));
    let before = (private(), memory().0);
    let mut all = Vec::with_capacity(ALIVE);
    for _ in 0..ALIVE {
        let (start, end) = (start.clone(), end.clone());
        all.push(std::thread::Builder::new().spawn(move || {
            start.wait();
            end.wait();
        }).map_err(|e| format!("a thread: {e}"))?);
    }
    start.wait();
    let after = (private(), memory().0);
    end.wait();
    for t in all {
        t.join().map_err(|_| "a thread panicked")?;
    }
    let per = |a: u64, b: u64| a.saturating_sub(b) as f64 / ALIVE as f64 / 1024.0;
    println!("SPEED threads {label} | {ALIVE} alive at once | for each: private {:.1} KiB, resident {:.1} KiB", per(after.0, before.0), per(after.1, before.1));
    Ok(())
}

/// The private bytes of this process (Windows: the commit charge; elsewhere 0, not measured).
#[cfg(windows)]
fn private() -> u64 {
    counters().rest[4] as u64
}

#[cfg(not(windows))]
fn private() -> u64 {
    0
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(rt) = args.first() else {
        eprintln!("usage: speed <runtime library> <row>...");
        std::process::exit(2);
    };
    let (mut old, mut new) = match (Old::new(rt), New::new(rt)) {
        (Ok(old), Ok(new)) => (old, new),
        (Err(e), _) | (_, Err(e)) => {
            println!("SPEED setup | FAILED: {e}");
            std::process::exit(1);
        }
    };
    println!("SPEED loaders: {} and {}", old.name(), new.name());
    // r15/L, Task 3: the loader `new` releases each range at once, as the loader of round 13
    // unmapped an image at its drop.
    if std::env::var_os("SPEED_RELEASE_AT_ONCE").is_some() {
        if let Err(e) = new.retired_bound(Some(0)) {
            println!("SPEED setup | FAILED: {e}");
            std::process::exit(1);
        }
        println!("SPEED the loader `new` releases every retired range at once");
    }
    let mut failed = false;
    for row in &args[1..] {
        let parts: Vec<&str> = row.split(',').collect();
        let answer = match parts[..] {
            [kind @ ("load" | "loadq"), label, dir, grant, libs, rounds] => match rounds.parse::<usize>() {
                Ok(rounds) if rounds > 0 => load_row(label, dir, &grant.replace('+', ","), &libs.replace('+', ","), rounds, kind == "load", &mut old, &mut new),
                _ => Err(format!("`{rounds}` is not a count")),
            },
            #[cfg(feature = "b_parts")]
            ["tls", label, dir] => tls_row(label, dir, &mut new),
            ["threads", label, n] => match n.parse::<usize>() {
                Ok(n) if n > 0 => threads_row(label, n),
                _ => Err(format!("`{n}` is not a count")),
            },
            ["first", label, dir, grant, libs, rounds] => match rounds.parse::<usize>() {
                Ok(rounds) if rounds > 0 => first_row(label, dir, &grant.replace('+', ","), &libs.replace('+', ","), rounds, &mut old, &mut new),
                _ => Err(format!("`{rounds}` is not a count")),
            },
            [kind @ ("call" | "fill" | "fillold" | "fillcall" | "fillnorule" | "reload" | "reloadold" | "reloadkeep" | "stay" | "firstaccess"), label, dir, grant, input, calls, rounds] => match (calls.parse::<usize>(), rounds.parse::<usize>()) {
                (Ok(calls), Ok(rounds)) if calls > 0 && rounds > 0 => {
                    // A fill row names the grant's libraries behind `@`.
                    let (grant, libs) = grant.split_once('@').unwrap_or((grant, "-"));
                    let call = Call { label, dir, grant: &grant.replace('+', ","), libs: &libs.replace('+', ","), input, calls, rounds };
                    match kind {
                        "call" => call_row(&call, &mut old, &mut new),
                        "reload" | "reloadold" | "reloadkeep" | "stay" => reload_row(&call, kind, &mut old, &mut new),
                        "firstaccess" => first_access_row(&call, rt, &mut old, &mut new),
                        #[cfg(not(feature = "b_norule"))]
                        "fillcall" | "fillnorule" => fill_call_row(&call, kind == "fillcall", &mut new),
                        _ => fill_row(&call, kind == "fillold", &mut old, &mut new),
                    }
                }
                _ => Err(format!("`{calls}` and `{rounds}` are not two counts")),
            },
            _ => Err("a row is load,<label>,<dir>,<grant>,<libraries>,<rounds> or call,<label>,<dir>,<grant>,<input>,<calls>,<rounds>".to_string()),
        };
        if let Err(e) = answer {
            println!("SPEED {row} | FAILED: {e}");
            failed = true;
        }
    }
    std::process::exit(failed as i32);
}
