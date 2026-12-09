//! loadtime (r8/L): the time of one node's load through the gate (`objload::load_granted`), for
//! passes that alternate with another build of this tool (the loader before and after a change).
//! usage: loadtime <runtime> <libraries,...|-> <grant> <dir of .o and .rlib> <rounds> [why]
//! The files are read once. Each round links the node (or is refused) and drops the image. The
//! line: the rounds' minimum, median and maximum in ms, and the answer of the last round.
//! `why`: the BROKEN variant, which also builds the reach explanation (`caps::why`) each round,
//! as a loader that made it on every load would.
#[cfg(target_os = "linux")]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rt = objload::Runtime::open(&[&args[0]]).expect("the runtime");
    let names: Vec<&str> = if args[1] == "-" { Vec::new() } else { args[1].split(',').collect() };
    let libs = objload::Libraries::open(&names).expect("the libraries");
    let grant = objload::caps::Caps::parse_grant(&args[2]).expect("a grant");
    let mut paths: Vec<_> = std::fs::read_dir(&args[3]).expect("a directory").filter_map(|e| Some(e.ok()?.path())).filter(|p| p.extension().is_some_and(|x| x == "o" || x == "rlib")).collect();
    paths.sort();
    let mut files = Vec::new();
    for p in &paths {
        let bytes = std::fs::read(p).expect("an object");
        if p.extension().is_some_and(|x| x == "rlib") {
            files.extend(objload::archive::objects(&bytes).expect("an rlib").into_iter().map(|(_, d)| d.to_vec()));
        } else {
            files.push(bytes);
        }
    }
    let slices: Vec<&[u8]> = files.iter().map(|f| &**f).collect();
    let rounds: usize = args[4].parse().expect("a count");
    let why = args.get(5).is_some_and(|a| a == "why");
    let mut times = Vec::with_capacity(rounds);
    let mut answer = String::new();
    for _ in 0..rounds {
        let start = std::time::Instant::now();
        let loaded = objload::load_granted(&slices, &rt, grant, &libs);
        if why {
            std::hint::black_box(objload::caps::why(&slices).map(|w| w.names().count()).unwrap_or(0)); // r8/L why
        }
        times.push(start.elapsed().as_secs_f64() * 1e3);
        answer = match loaded {
            Ok((_image, report)) => format!("LOADED asks `{}`", report.caps()),
            Err(e) => format!("REFUSED ({} bytes of text)", e.len()),
        };
    }
    times.sort_by(f64::total_cmp);
    println!("{} objects :: min {:.2} median {:.2} max {:.2} ms :: {answer}", files.len(), times[0], times[rounds / 2], times[rounds - 1]);
}

#[cfg(not(target_os = "linux"))]
fn main() {
    println!("loadtime: Linux only");
}
