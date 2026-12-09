//! r11/U, r12/V: the speed of two loaders in one process, against one runtime library.
//!
//! `speed <runtime library> <row>...` where a row is
//!   `load,<label>,<node directory>,<grant>,<libraries or ->,<rounds>`
//!   `loadq,...` the same load with the phase clock off, as a host that prints no phases loads
//!   `call,<label>,<node directory>,<grant>,<input>,<calls in one round>,<rounds>`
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
#[cfg(windows)]
fn faults() -> u64 {
    /// PROCESS_MEMORY_COUNTERS.
    #[repr(C)]
    struct Counters {
        cb: u32,
        faults: u32,
        rest: [usize; 8],
    }
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(process: isize, counters: *mut Counters, cb: u32) -> i32;
    }
    let mut c = Counters { cb: std::mem::size_of::<Counters>() as u32, faults: 0, rest: [0; 8] };
    // SAFETY: the structure has the layout and the size the call is told.
    if unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) } == 0 {
        return 0;
    }
    c.faults as u64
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

/// What the rows need of a loader, the same for both.
trait Loader {
    fn name(&self) -> &'static str;
    /// The objects of the files (the members of an archive).
    fn read(&self, files: &[PathBuf]) -> Result<Vec<Vec<u8>>, String>;
    /// Open the grant's libraries, when `libs` names some.
    fn libraries(&mut self, libs: &str, files: &[PathBuf]) -> Result<(), String>;
    /// One load: the time of it with the entry lookup, its phases, the entry. The image stays.
    fn load(&mut self, objects: &[&[u8]], grant: &str, phases: bool) -> Result<(Duration, Laps, usize), String>;
}

macro_rules! loader {
    ($name:ident, $krate:ident, $label:literal, $open:expr) => {
        struct $name {
            rt: $krate::Runtime,
            libs: Option<$krate::Libraries>,
            images: Vec<$krate::Image>,
        }

        impl $name {
            fn new(rt: &str) -> Result<$name, String> {
                let rt = $krate::Runtime::open(&[rt]).map_err(|e| format!("the runtime library: {e}"))?;
                if let Some(f) = rt.symbol("probe_rt_quiet") {
                    // SAFETY: the runtime's hook of this name takes nothing and answers nothing.
                    unsafe { std::mem::transmute::<*const u8, extern "C" fn()>(f)() };
                }
                Ok($name { rt, libs: None, images: Vec::new() })
            }
        }

        impl Loader for $name {
            fn name(&self) -> &'static str {
                $label
            }
            fn read(&self, files: &[PathBuf]) -> Result<Vec<Vec<u8>>, String> {
                let mut out = Vec::new();
                for f in files {
                    if f.extension().is_some_and(|x| x == "rlib") {
                        out.extend($krate::archive::read_objects(f).map_err(|e| format!("{}: {e}", f.display()))?);
                    } else {
                        out.push(std::fs::read(f).map_err(|e| format!("{}: {e}", f.display()))?);
                    }
                }
                Ok(out)
            }
            fn libraries(&mut self, libs: &str, files: &[PathBuf]) -> Result<(), String> {
                self.libs = None;
                if libs == "-" {
                    return Ok(());
                }
                let names: Vec<&str> = libs.split(',').collect();
                let mut records = Vec::new();
                for p in files.iter().filter(|p| p.extension().is_some_and(|x| x == "rlib")) {
                    let bytes = std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?;
                    records.extend($krate::archive::imports(&bytes).map_err(|e| format!("{}: {e}", p.display()))?);
                }
                let open: fn(&[&str], &[$krate::archive::Import]) -> Result<$krate::Libraries, String> = $open;
                self.libs = Some(open(&names, &records).map_err(|e| format!("the grant's libraries: {e}"))?);
                Ok(())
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

loader!(Old, objload_old, "old", |names, records| objload_old::Libraries::open(names, records));
loader!(New, objload, "new", |names, records| objload::Libraries::open(names, records));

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
    let more = of("old, 5 % more calls").map(|m| format!(" | old, 5 % more calls/old {:.3}", m / old)).unwrap_or_default();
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

/// The fields of a call row.
struct Call<'a> {
    label: &'a str,
    dir: &'a str,
    grant: &'a str,
    input: &'a str,
    calls: usize,
    rounds: usize,
}

fn call_row(row: &Call, old: &mut Old, new: &mut New) -> Result<(), String> {
    let Call { label, dir, grant, input, calls, rounds } = *row;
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
    let mut failed = false;
    for row in &args[1..] {
        let parts: Vec<&str> = row.split(',').collect();
        let answer = match parts[..] {
            [kind @ ("load" | "loadq"), label, dir, grant, libs, rounds] => match rounds.parse::<usize>() {
                Ok(rounds) if rounds > 0 => load_row(label, dir, &grant.replace('+', ","), &libs.replace('+', ","), rounds, kind == "load", &mut old, &mut new),
                _ => Err(format!("`{rounds}` is not a count")),
            },
            ["call", label, dir, grant, input, calls, rounds] => match (calls.parse::<usize>(), rounds.parse::<usize>()) {
                (Ok(calls), Ok(rounds)) if calls > 0 && rounds > 0 => call_row(&Call { label, dir, grant: &grant.replace('+', ","), input, calls, rounds }, &mut old, &mut new),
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
