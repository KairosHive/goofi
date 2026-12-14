//! parity: the node cases of the object loader, the same list on Linux, Windows and macOS.
//!
//!   parity <objnode tree> <work dir> [only <text>]
//!   parity <objnode tree> <work dir> bundles
//!   parity <objnode tree> <work dir> built [only <text>]
//!
//! The program stands beside `objhost` and the runtime library (one cargo build makes the
//! three). It builds every node of the list with the `rustc` and `cargo` of PATH, runs each case
//! five times as a process of `objhost`, and prints one line for each case:
//!
//!   PARITY <case> | x<runs with this answer> | exit=<code> | <answer>
//!   FACTS  <case> | <the numbers of the link: sizes and counts, which belong to one target>
//!   BUILD  <step> | ok, or the error
//!
//! A `PARITY` answer holds no address, no size, no time and no path of the machine, so the logs
//! of two systems compare line by line. A case whose five runs differ prints one line for each
//! answer. The last line is `PARITY-END cases=<n> five-of-five=<n> other=<n> build-errors=<n>`;
//! the exit code is 1 when `other` or `build-errors` is not 0.
//!
//! What differs between the systems here is build input alone: the file names of the runtime
//! library and of a library of the system, and the compiler flags that the target needs.
//!
//! The two other forms part the work in two, for the stages of `.github/sac-probe`. `bundles`
//! is the release machine's part: `cargo` builds every crate bundle of the list (cargo runs the
//! build scripts and loads the proc macros that the machine's linker made) and the program
//! ends. `built` is the user's machine: the same cases and the same lines, with that bundle as
//! it stands; the program starts `rustc` once for each node and `objhost` for each case, and
//! nothing else.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

const RUNS: usize = 5;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (tree, work, part, only) = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [tree, work] => (tree, work, "", None),
        [tree, work, "only", text] => (tree, work, "", Some(text.to_string())),
        [tree, work, part @ ("bundles" | "built")] => (tree, work, part, None),
        [tree, work, part @ "built", "only", text] => (tree, work, part, Some(text.to_string())),
        _ => {
            eprintln!("usage: parity <objnode tree> <work dir> [bundles | built] [only <text>]");
            std::process::exit(2);
        }
    };
    let mut p = match Parity::new(Path::new(tree), Path::new(work), only, part == "built") {
        Ok(p) => p,
        Err(e) => {
            println!("BUILD setup | {e}");
            println!("PARITY-END cases=0 five-of-five=0 other=0 build-errors=1");
            std::process::exit(1);
        }
    };
    if part == "bundles" {
        // Every crate bundle of the list: a bundle that `built` reads and this part does not make
        // is a build error under the stages.
        let reach = p.reach_bundle();
        let reach = p.built("reach bundle", reach.map(|e| format!("{} direct crates", e.len())));
        let pool = p.pool_bundle();
        let pool = p.built("pool bundle", pool.map(|e| format!("{} direct crates", e.len())));
        std::process::exit(if reach && pool { 0 } else { 1 });
    }
    p.all();
    if p.only.as_deref() == Some("loadtime.gpu") {
        p.gpu();
    }
    println!("PARITY-END cases={} five-of-five={} other={} build-errors={}", p.cases, p.steady, p.cases - p.steady, p.build_errors);
    std::process::exit(if p.cases == p.steady && p.build_errors == 0 { 0 } else { 1 });
}

/// How the answer of a case is made comparable.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// `objhost obj`: the numbers of the link go to `FACTS`.
    Obj,
    /// `objhost sys`: the same for its head.
    Sys,
    /// The answer as it is.
    Plain,
    /// `LOADTIME` lines: every time is masked.
    Time,
    /// `objhost rss`: the resident sizes are masked.
    Rss,
    /// `objhost names`: the verdict; the counts go to `FACTS`.
    Names,
    /// The first line of the standard error that starts with `goofi:`.
    Reason,
    /// `objhost trace`: the reply, and whether the backtrace names the node's function.
    Trace,
    /// `objhost binds`: for each name whether it binds; the file it binds from is a path.
    Binds,
}

struct Parity {
    tree: PathBuf,
    work: PathBuf,
    objhost: PathBuf,
    rt: String,
    sdk: PathBuf,
    triple: String,
    tag: String,
    only: Option<String>,
    /// The crate bundles stand in the work directory: no `cargo` runs.
    bundles_built: bool,
    cases: usize,
    steady: usize,
    build_errors: usize,
}

/// The file name of a dynamic library `name` on this system.
fn library(name: &str) -> String {
    format!("{}{name}{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX)
}

/// A library of the system for a grant that holds `system`: build input, as the bundle names it.
fn system_library() -> &'static str {
    if cfg!(windows) {
        "kernel32.dll"
    } else if cfg!(target_os = "macos") {
        "/usr/lib/libSystem.B.dylib"
    } else {
        "libc.so.6"
    }
}

/// The compiler flags that the target needs for an object the loader takes.
/// The libraries of the system that the GPU bundle's grant names.
fn gpu_libraries() -> &'static str {
    if cfg!(windows) {
        "kernel32.dll,user32.dll,dxgi.dll,d3d12.dll,d3dcompiler_47.dll,setupapi.dll,oleaut32.dll,combase.dll,rpcrt4.dll,d2d1.dll,ucrtbase.dll,api-ms-win-core-winrt-error-l1-1-0.dll"
    } else if cfg!(target_os = "macos") {
        "/usr/lib/libSystem.B.dylib,/usr/lib/libobjc.A.dylib,/System/Library/Frameworks/Metal.framework/Metal,/System/Library/Frameworks/Foundation.framework/Foundation,/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation,/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics,/System/Library/Frameworks/QuartzCore.framework/QuartzCore"
    } else {
        "libc.so.6"
    }
}

/// Two libraries of the system, a name of the first, and a name that the second has and the
/// first has not.
fn bind_names() -> (&'static str, &'static str, &'static str, &'static str) {
    if cfg!(windows) {
        ("kernel32.dll", "ws2_32.dll", "CreateFileW", "socket")
    } else if cfg!(target_os = "macos") {
        ("/usr/lib/libSystem.B.dylib", "/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation", "malloc", "CFRelease")
    } else {
        ("libc.so.6", "libm.so.6", "malloc", "cos")
    }
}

fn target_flags() -> &'static [&'static str] {
    if cfg!(windows) {
        // A static C runtime: Windows does not ship VCRUNTIME140.dll.
        &["-C", "target-feature=+crt-static"]
    } else if cfg!(target_os = "macos") {
        // A frame entry for most functions: Apple's default is compact unwind alone.
        &["-C", "llvm-args=--emit-dwarf-unwind=always"]
    } else {
        &[]
    }
}

fn text(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else {
            out.push(p);
        }
    }
}

fn run(cmd: &mut Command) -> Result<(String, String, String), String> {
    let out = cmd.output().map_err(|e| format!("{:?}: {e}", cmd.get_program()))?;
    let code = match out.status.code() {
        Some(c) if !(0..=255).contains(&c) => format!("{:#x}", c as u32),
        Some(c) => c.to_string(),
        None => ended_by(&out.status),
    };
    Ok((code, String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned()))
}

#[cfg(unix)]
fn ended_by(status: &std::process::ExitStatus) -> String {
    use std::os::unix::process::ExitStatusExt;
    format!("signal {}", status.signal().unwrap_or(0))
}

#[cfg(not(unix))]
fn ended_by(_status: &std::process::ExitStatus) -> String {
    "none".into()
}

/// Every run of digits (with the points inside it) becomes `#`.
fn mask_numbers(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_digit() {
            while chars.peek().is_some_and(|n| n.is_ascii_digit() || *n == '.') {
                chars.next();
            }
            out.push('#');
        } else {
            out.push(c);
        }
    }
    out
}

/// A build tag's hash becomes `<build>`: it names one build of one runtime.
fn mask_tag(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("_rt_tag_") {
        let (head, tail) = rest.split_at(at + 8);
        out.push_str(head);
        let hex = tail.chars().take_while(char::is_ascii_hexdigit).count();
        if hex == 32 {
            out.push_str("<build>");
            rest = &tail[32..];
        } else {
            rest = tail;
        }
    }
    out + rest
}

impl Parity {
    fn new(tree: &Path, work: &Path, only: Option<String>, bundles_built: bool) -> Result<Parity, String> {
        let tree = std::path::absolute(tree).map_err(|e| e.to_string())?;
        let work = std::path::absolute(work).map_err(|e| e.to_string())?;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let dir = exe.parent().ok_or("no directory of this program")?;
        let objhost = dir.join(format!("objhost{}", std::env::consts::EXE_SUFFIX));
        let rt = dir.join(library("probe_rt"));
        for f in [&objhost, &rt] {
            if !f.is_file() {
                return Err(format!("{} is not beside this program", f.display()));
            }
        }
        std::fs::create_dir_all(work.join("sdk")).map_err(|e| e.to_string())?;
        // The SDK rlib wherever cargo keeps it: a newer cargo has no fixed `release/deps`.
        let mut files = Vec::new();
        walk(dir, &mut files);
        let mut sdks: Vec<PathBuf> = files.into_iter().filter(|f| f.file_name().is_some_and(|n| n.to_string_lossy().starts_with("libprobe_sdk-") && n.to_string_lossy().ends_with(".rlib"))).collect();
        sdks.sort_by_key(|f| std::fs::metadata(f).and_then(|m| m.modified()).ok());
        let found = sdks.pop().ok_or_else(|| format!("no libprobe_sdk-*.rlib under {}", dir.display()))?;
        let sdk = work.join("sdk").join(found.file_name().unwrap());
        std::fs::copy(&found, &sdk).map_err(|e| e.to_string())?;
        let (_, version, _) = run(Command::new("rustc").arg("-vV"))?;
        let triple = version.lines().find_map(|l| l.strip_prefix("host: ")).ok_or("rustc names no host")?.trim().to_string();
        let (_, tag, _) = run(Command::new(&objhost).arg("tag").arg(&rt))?;
        let tag = tag.trim().to_string();
        if !tag.contains("_rt_tag_") {
            return Err(format!("objhost tag answered `{tag}`"));
        }
        // The directory every case runs in: three files, for the control that counts them.
        let cwd = work.join("cwd");
        std::fs::create_dir_all(&cwd).map_err(|e| e.to_string())?;
        for f in ["one", "two", "three"] {
            std::fs::write(cwd.join(f), f).map_err(|e| e.to_string())?;
        }
        println!("PARITY-TARGET {triple} | {} | {}", version.lines().next().unwrap_or("?"), std::env::consts::OS);
        Ok(Parity { rt: text(&rt), tree, work, objhost, sdk, triple, tag, only, bundles_built, cases: 0, steady: 0, build_errors: 0 })
    }

    fn dir(&self, name: &str) -> String {
        text(&self.work.join(name))
    }

    fn built(&mut self, step: &str, answer: Result<String, String>) -> bool {
        match answer {
            Ok(said) => {
                println!("BUILD {step} | ok | {said}");
                true
            }
            Err(e) => {
                self.build_errors += 1;
                println!("BUILD {step} | FAILED | {}", e.replace('\n', " // "));
                false
            }
        }
    }

    /// One rustc call: `wrapper` to objects in the directory `name` of the work directory. The
    /// wrapper's `probe_rt_tag_BUILD` becomes the runtime's tag and its relative `#[path]`
    /// absolute, as goofi's build step writes them.
    fn node(&mut self, name: &str, wrapper: &str, krate: &str, more: &[&str]) -> bool {
        let answer = self.rustc_obj(name, &self.tree.join(wrapper), krate, more);
        self.built(name, answer)
    }

    fn rustc_obj(&self, name: &str, wrapper: &Path, krate: &str, more: &[&str]) -> Result<String, String> {
        let out = self.work.join(name);
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
        let source = std::fs::read_to_string(wrapper).map_err(|e| format!("{}: {e}", wrapper.display()))?;
        let home = text(wrapper.parent().unwrap());
        let source = source.replace("probe_rt_tag_BUILD", &self.tag).replace("#[path = \"", &format!("#[path = \"{home}/"));
        let wrap = self.work.join(format!("{name}.wrap.rs"));
        std::fs::write(&wrap, source).map_err(|e| e.to_string())?;
        let mut cmd = Command::new("rustc");
        cmd.args(["--edition", "2021", "--crate-name", krate, "--crate-type", "cdylib", "--emit=obj", "-C", "opt-level=3", "-C", "codegen-units=16", "-C", "panic=unwind", "-C", "debuginfo=0"]);
        cmd.args(target_flags()).args(more);
        cmd.arg("--extern").arg(format!("probe_sdk={}", text(&self.sdk))).arg("-L").arg(format!("dependency={}", text(self.sdk.parent().unwrap())));
        cmd.arg("--out-dir").arg(&out).arg(&wrap).env("RUSTC_BOOTSTRAP", "1");
        // r15/L: the command of this build, one argument a line, for a host that builds the
        // node again with the call model of thread-locals (`objload::image::load_or_call_model`).
        let line = |a: &std::ffi::OsStr| a.to_string_lossy().into_owned();
        let command: Vec<String> = std::iter::once(line(cmd.get_program())).chain(cmd.get_args().map(line)).collect();
        std::fs::write(self.work.join(format!("{name}.rustc")), command.join("\n")).map_err(|e| e.to_string())?;
        let (code, _, err) = run(&mut cmd)?;
        if code != "0" {
            return Err(format!("rustc exit={code}: {}", err.lines().filter(|l| l.starts_with("error")).take(3).collect::<Vec<_>>().join(" // ")));
        }
        let objects = std::fs::read_dir(&out).map_err(|e| e.to_string())?.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "o")).count();
        let others = std::fs::read_dir(&out).map_err(|e| e.to_string())?.flatten().filter(|e| e.path().extension().is_none_or(|x| x != "o")).count();
        if objects == 0 || others != 0 {
            return Err(format!("{objects} object files, {others} other files"));
        }
        Ok(format!("{objects} object files, 0 other files"))
    }

    /// Run `objhost` with `args` five times in the case directory and print the case's lines.
    fn case(&mut self, id: &str, kind: Kind, args: &[&str]) -> Option<String> {
        if self.only.as_ref().is_some_and(|o| !id.contains(o.as_str())) {
            return None;
        }
        let mut answers: Vec<(String, String, usize)> = Vec::new();
        let mut facts: Vec<String> = Vec::new();
        for _ in 0..RUNS {
            let mut cmd = Command::new(&self.objhost);
            cmd.args(args).current_dir(self.work.join("cwd"));
            let (code, said, fact) = match run(&mut cmd) {
                Ok((code, out, err)) => {
                    let (said, fact) = self.normal(kind, out.trim(), &err);
                    (code, said, fact)
                }
                Err(e) => ("not started".to_string(), e, None),
            };
            match answers.iter_mut().find(|a| a.0 == code && a.1 == said) {
                Some(a) => a.2 += 1,
                None => answers.push((code, said, 1)),
            }
            if let Some(f) = fact {
                if !facts.contains(&f) {
                    facts.push(f);
                }
            }
        }
        self.cases += 1;
        if answers.len() == 1 {
            self.steady += 1;
        }
        answers.sort_by_key(|a| std::cmp::Reverse(a.2));
        for (code, said, n) in &answers {
            println!("PARITY {id} | x{n} | exit={code} | {said}");
        }
        for f in facts {
            println!("FACTS  {id} | {f}");
        }
        answers.first().map(|a| a.1.clone())
    }

    /// A case of two answers of earlier cases, which must be one text. A filter that left a
    /// case out leaves this one out.
    fn same(&mut self, id: &str, a: Option<&str>, b: Option<&str>) {
        let (Some(a), Some(b)) = (a, b) else { return };
        self.cases += 1;
        if a == b {
            self.steady += 1;
            println!("PARITY {id} | x{RUNS} | exit=0 | one text");
        } else {
            println!("PARITY {id} | x0 | exit=0 | two texts: {a} // {b}");
        }
    }

    /// The comparable answer of one run, and the numbers taken out of it.
    fn normal(&self, kind: Kind, out: &str, err: &str) -> (String, Option<String>) {
        let clean = |t: &str| {
            let t = t.replace('\\', "/").replace("//", "/");
            let t = t.replace(&text(&self.work), "<work>").replace(&text(&self.tree), "<tree>");
            mask_tag(&t.replace('\n', " // ").replace('\r', ""))
        };
        let split = |mark: &str| -> (String, Option<String>) {
            match out.split_once(mark) {
                Some((head, rest)) => (clean(&format!("{}{mark}{rest}", mask_numbers(head))), Some(clean(head))),
                None => (clean(out), None),
            }
        };
        match kind {
            Kind::Obj if out.starts_with("linked ") => split(" :: "),
            Kind::Sys if out.starts_with("LOADED ") => split(" :: call"),
            Kind::Names => match out.split_once(" :: ") {
                Some((verdict, rest)) => (clean(verdict), Some(clean(rest.lines().next().unwrap_or("")))),
                None => (clean(out), None),
            },
            Kind::Time => {
                // The times of a `LOADTIME` line end where its memo word, its classes or its call begin.
                let line = |l: &str| match l.starts_with("LOADTIME ") {
                    true => {
                        let cut = [" :: memo ", " :: asks ", " :: call"].iter().filter_map(|m| l.find(m)).min().unwrap_or(l.len());
                        // The processor time is a reading of the host tool on Unix alone.
                        format!("{}{}", mask_numbers(&l[..cut]).replace(" (cpu # ms)", ""), &l[cut..])
                    }
                    false => l.to_string(),
                };
                (clean(&out.lines().map(line).collect::<Vec<_>>().join("\n")), None)
            }
            // The resident size is a reading of the host tool on Linux alone.
            Kind::Rss => (clean(out.split(", resident").next().unwrap_or(out)), None),
            Kind::Reason => (clean(err.lines().find(|l| l.starts_with("goofi:")).unwrap_or("(no line of the loader on the standard error)")), None),
            Kind::Binds => {
                let verdict = |part: &str| format!("`{}` {}", part.split('`').nth(1).unwrap_or("?"), if part.starts_with("REFUSED") { "REFUSED" } else if part.contains(" binds ") { "binds" } else { part });
                (clean(&out.split(" :: ").map(verdict).collect::<Vec<_>>().join(" :: ")), None)
            }
            Kind::Trace => {
                let named = err.lines().any(|l| l.contains("<probe::node::Probe as probe_sdk::Node>::process+"));
                (format!("{} | the backtrace names `<probe::node::Probe as probe_sdk::Node>::process`: {named}", clean(out)), None)
            }
            _ => (clean(out), None),
        }
    }

    /// `cargo build` of `packages` of the bundle at `manifest`: the rlibs of the target go to
    /// `<work>/<name>/rlibs`, the proc macros to `pm`; the `--extern` of each package of `direct`.
    fn bundle(&self, name: &str, manifest: &Path, calls: &[&[&str]], direct: &[&str]) -> Result<Vec<String>, String> {
        let dir = self.work.join(name);
        let (rlibs, pm) = (dir.join("rlibs"), dir.join("pm"));
        // The direct crates of a bundle that stands: `<crate>=<file name of its rlib>` each.
        let list = dir.join("externs.txt");
        if self.bundles_built {
            let said = std::fs::read_to_string(&list).map_err(|e| format!("{}: {e} (`parity <tree> <work> bundles` makes the bundle)", list.display()))?;
            let externs: Vec<String> = said.lines().filter_map(|l| l.split_once('=')).map(|(krate, leaf)| format!("{krate}={}", text(&rlibs.join(leaf)))).collect();
            if externs.len() != direct.len() {
                return Err(format!("{} names {} of {} direct crates", list.display(), externs.len(), direct.len()));
            }
            return Ok(externs);
        }
        for d in [&rlibs, &pm] {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let mut externs = Vec::new();
        let mut leaves = Vec::new();
        for packages in calls {
            let mut cmd = Command::new("cargo");
            cmd.args(["build", "--release", "--target", &self.triple, "--message-format=json", "--manifest-path"]).arg(manifest);
            for p in *packages {
                cmd.args(["-p", p]);
            }
            cmd.env("CARGO_TARGET_DIR", dir.join("t")).env("RUSTFLAGS", target_flags().join(" "));
            let (code, out, err) = run(&mut cmd)?;
            if code != "0" {
                return Err(format!("cargo exit={code}: {}", err.lines().rev().take(4).collect::<Vec<_>>().join(" // ")));
            }
            for line in out.lines().filter(|l| l.starts_with('{')) {
                let Some(m) = json::parse(line) else { continue };
                if m.get("reason").and_then(json::Value::str) != Some("compiler-artifact") {
                    continue;
                }
                let target = m.get("target");
                let kinds: Vec<&str> = target.and_then(|t| t.get("kind")).map(|k| k.list().iter().filter_map(json::Value::str).collect()).unwrap_or_default();
                let krate = target.and_then(|t| t.get("name")).and_then(json::Value::str).unwrap_or("");
                for f in m.get("filenames").map(|f| f.list()).unwrap_or_default().iter().filter_map(json::Value::str) {
                    let file = Path::new(f);
                    let leaf = file.file_name().ok_or("a file with no name")?;
                    let of_target = text(file).contains(&format!("/{}/", self.triple));
                    if kinds.contains(&"proc-macro") && f.ends_with(std::env::consts::DLL_SUFFIX) {
                        std::fs::copy(file, pm.join(leaf)).map_err(|e| e.to_string())?;
                    } else if f.ends_with(".rlib") && of_target {
                        std::fs::copy(file, rlibs.join(leaf)).map_err(|e| e.to_string())?;
                        if direct.contains(&krate) {
                            externs.push(format!("{krate}={}", text(&rlibs.join(leaf))));
                            leaves.push(format!("{krate}={}\n", leaf.to_string_lossy()));
                        }
                    }
                }
            }
        }
        if externs.len() != direct.len() {
            return Err(format!("{} of {} direct crates have an rlib: {externs:?}", externs.len(), direct.len()));
        }
        std::fs::write(&list, leaves.concat()).map_err(|e| format!("{}: {e}", list.display()))?;
        Ok(externs)
    }

    /// The crate bundle of the list: `deps/reach`, the `--extern` of each of its direct crates.
    fn reach_bundle(&self) -> Result<Vec<String>, String> {
        // Two calls: cargo matches no registry package in a call that also names a path package.
        self.bundle("reach", &self.tree.join("deps/reach/Cargo.toml"), &[&["parking_lot", "dashmap", "rand", "tokio"], &["reachdep"]], &["parking_lot", "dashmap", "rand", "tokio", "reachdep"])
    }

    /// The crate bundle of the pool nodes: `deps/pool`, the `--extern` of tokio.
    fn pool_bundle(&self) -> Result<Vec<String>, String> {
        self.bundle("pool-bundle", &self.tree.join("deps/pool/Cargo.toml"), &[&["tokio"]], &["tokio"])
    }

    /// Copy every rlib of the bundle `name` beside the objects of the node `node`.
    fn with_rlibs(&self, name: &str, node: &str) -> Result<usize, String> {
        let mut n = 0;
        for e in std::fs::read_dir(self.work.join(name).join("rlibs")).map_err(|e| e.to_string())?.flatten() {
            std::fs::copy(e.path(), self.work.join(node).join(e.file_name())).map_err(|e| e.to_string())?;
            n += 1;
        }
        Ok(n)
    }

    fn copy_dir(&self, from: &str, to: &str) -> Result<(), String> {
        let to = self.work.join(to);
        let _ = std::fs::remove_dir_all(&to);
        std::fs::create_dir_all(&to).map_err(|e| e.to_string())?;
        for e in std::fs::read_dir(self.work.join(from)).map_err(|e| e.to_string())?.flatten() {
            std::fs::copy(e.path(), to.join(e.file_name())).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn all(&mut self) {
        let rt = self.rt.clone();
        let rt = rt.as_str();
        let libs = system_library();

        // ---- The nodes with no crate of their own ----
        let plain: [(&str, &str, &str, &[&str]); 13] = [
            ("probe", "win/node/probe_wrap.rs", "probe", &[]),
            ("probestale", "win/node/probestale_wrap.rs", "probestale", &[]),
            ("probestatic", "win/node/probestatic_wrap.rs", "probestatic", &[]),
            ("probeguard", "win/node/probeguard_wrap.rs", "probe", &[]),
            ("probetls", "win/node/probetls_wrap.rs", "probetls", &[]),
            ("probetls-emu", "win/node/probetls_wrap.rs", "probetls", &["-Z", "tls-model=emulated"]),
            ("probetls-drop", "win/node/probetls_wrap.rs", "probetls", &["--cfg", "probetls_drop"]),
            ("tls", "win/node/probetlsnative_wrap.rs", "probetlsnative", &[]),
            ("tls-emu", "win/node/probetlsnative_wrap.rs", "probetlsnative", &["-Z", "tls-model=emulated"]),
            ("edit-a", "win/node/edit_wrap.rs", "edit", &[]),
            ("hold", "win/node/hold_wrap.rs", "hold", &[]),
            ("hold-emu", "win/node/hold_wrap.rs", "hold", &["-Z", "tls-model=emulated"]),
            ("edge", "win/node/edge_wrap.rs", "edge", &[]),
        ];
        for (name, wrapper, krate, more) in plain {
            self.node(name, wrapper, krate, more);
        }
        self.node("edit-b", "win/node/edit_wrap.rs", "edit", &["--cfg", "edit_b"]);

        // A panic that the SDK entry catches, a thread of std (its start holds a `catch` of the
        // node's object), the heap, statics, two instances, the unload.
        self.case("probe.obj", Kind::Obj, &["obj", rt, &self.dir("probe")]);
        self.case("probe.no-unwind BROKEN", Kind::Obj, &["obj-no-unwind", rt, &self.dir("probe")]);
        self.case("probe.grant-none", Kind::Plain, &["grant", "none", rt, &self.dir("probe")]);
        self.case("probe.trace", Kind::Trace, &["trace", rt, &self.dir("probe")]);
        self.case("probestatic.obj", Kind::Obj, &["obj", rt, &self.dir("probestatic")]);
        self.case("probeguard.obj", Kind::Obj, &["obj", rt, &self.dir("probeguard")]);
        // A node's own thread_local: two instances and a new thread, the native and the emulated model.
        self.case("tls.obj", Kind::Obj, &["obj", rt, &self.dir("tls")]);
        self.case("tls-emu.obj", Kind::Obj, &["obj", rt, &self.dir("tls-emu")]);
        self.case("probetls.obj", Kind::Obj, &["obj", rt, &self.dir("probetls")]);
        self.case("probetls-emu.obj", Kind::Obj, &["obj", rt, &self.dir("probetls-emu")]);
        // Reload: a build is unmapped and the next build of the same node file is loaded.
        // A thread-local without a destructor, and one with (and no thread of the node's own):
        // that image is held until the exit of a thread that used it.
        self.case("again.plain an image dropped under a thread that used its thread-local", Kind::Plain, &["again", rt, &self.dir("probetls")]);
        self.case("again.destructor an image with a thread-local destructor stays", Kind::Plain, &["again", rt, &self.dir("probetls-drop")]);
        // r14/A: the holds of the runtime. An image goes when no code of it can run: 1500 edits of
        // a node with a thread-local destructor, called on this thread and on a thread that lives
        // through them, leave no image; each destructor ran once, on its own thread, and a value
        // made in a destructor was destroyed too. A thread of the node keeps its image mapped.
        for (name, node) in [("tls", "tls"), ("tls-emu", "tls-emu"), ("hold", "hold"), ("hold-emu", "hold-emu")] {
            self.case(&format!("holds.reloads.{name} 1500 edits"), Kind::Plain, &["reloads", rt, &self.dir(node), "1500"]);
        }
        self.case("holds.thread an image stays while a thread it started runs", Kind::Plain, &["held", rt, &self.dir("hold")]);
        self.case("holds.thread-emu", Kind::Plain, &["held", rt, &self.dir("hold-emu")]);
        // r15/L: a thread start that the system refuses gives back the hold its start took, also
        // while another thread of the image runs; a thread-local destructor that panics ends the
        // process as std ends it, at a thread's exit and at a drain.
        self.case("holds.start-fails 1000 thread starts the system refuses", Kind::Plain, &["edge", rt, &self.dir("edge"), "start", "1000"]);
        self.case("holds.start-fails-running a thread start the system refuses while a thread of the image runs", Kind::Plain, &["edge", rt, &self.dir("edge"), "start", "running"]);
        self.case("holds.panic-exit a thread-local destructor that panics at the thread's exit", Kind::Plain, &["edge", rt, &self.dir("edge"), "exit"]);
        self.case("holds.panic-drain a thread-local destructor that panics at a drain", Kind::Plain, &["edge", rt, &self.dir("edge"), "drain"]);
        self.case("reload.edit", Kind::Plain, &["reload", rt, &self.dir("edit-a"), &self.dir("edit-b")]);
        self.case("reload.same-12", Kind::Rss, &["rss", rt, &self.dir("edit-a"), "12"]);
        self.case("reload.thread-12", Kind::Rss, &["rss", rt, &self.dir("probe"), "12"]);
        self.case("names", Kind::Names, &["names", rt]);
        // r13/W: a grant binds from the libraries it names alone, also when another grant of
        // the process opened more (the process keeps each library it opened in one table).
        let (one, other, name, name_other) = bind_names();
        let both = format!("{one},{other}");
        let names = format!("{name},{name_other}");
        self.case("binds.named a name of each library the grant names", Kind::Binds, &["binds", &both, &names]);
        self.case("binds.not-named BROKEN a name of a library the grant does not name", Kind::Binds, &["binds", one, name_other]);
        self.case("binds.after BROKEN the same name after another grant of the process opened its library", Kind::Binds, &["binds-after", &both, one, &names]);

        // ---- A dependency as an rlib; the node's own catch_unwind (Local.rs) ----
        let zdep = self.zdep();
        if self.built("zdep", zdep) {
            let rlib = format!("zdep={}/libzdep-local.rlib", self.dir("zdep"));
            let l = format!("dependency={}", self.dir("zdep"));
            if self.node("dep-norlib", "deps/local/local_wrap.rs", "local", &["--extern", &rlib, "-L", &l]) {
                let made = self.copy_dir("dep-norlib", "dep").and_then(|_| std::fs::copy(self.work.join("zdep/libzdep-local.rlib"), self.work.join("dep/libzdep-local.rlib")).map_err(|e| e.to_string()));
                let made = made.and_then(|_| self.copy_dir("dep", "dep-twice")).and_then(|_| std::fs::copy(self.work.join("zdep/libzdep-local.rlib"), self.work.join("dep-twice/libzdep-again.rlib")).map_err(|e| e.to_string()));
                if self.built("dep", made.map(|_| "the node with the rlib, without it, with it twice".into())) {
                    self.case("dep.obj", Kind::Obj, &["obj", rt, &self.dir("dep")]);
                    self.case("dep.grant-none", Kind::Plain, &["grant", "none", rt, &self.dir("dep")]);
                    self.case("dep.no-rlib BROKEN an unknown name", Kind::Obj, &["obj", rt, &self.dir("dep-norlib")]);
                    self.case("dep.rlib-twice BROKEN", Kind::Obj, &["obj", rt, &self.dir("dep-twice")]);
                }
            }
        }

        // ---- The capability controls: refused without the class, loaded with it ----
        let mut refused: Option<String> = None;
        for (class, own) in [("files", "files"), ("network", "network"), ("processes", "processes"), ("environment", "environment"), ("threads", "threads,environment,stdio"), ("time", "time"), ("stdio", "stdio"), ("hooks", "all"), ("global", "all"), ("exit", "all")] {
            let name = format!("uses-{class}");
            if self.node(&name, "win/node/uses_wrap.rs", "uses", &["--cfg", &format!("uses_{class}")]) {
                let answer = self.case(&format!("uses.{class}.grant-none"), Kind::Plain, &["grant", "none", rt, &self.dir(&name)]);
                if class == "time" {
                    refused = answer;
                }
                self.case(&format!("uses.{class}.grant-{own}"), Kind::Plain, &["grant", own, rt, &self.dir(&name)]);
            }
        }

        // ---- The broken controls ----
        self.case("broken.stale BROKEN an object of another runtime build", Kind::Obj, &["obj", rt, &self.dir("probestale")]);
        let directive = self.directive();
        if self.built("directive", directive) {
            self.case("broken.directive BROKEN a linker directive", Kind::Obj, &["obj", rt, &self.dir("directive")]);
        }
        let ctor = self.fixture("ctor", CTOR);
        if self.built("ctor", ctor) {
            self.case("broken.constructor BROKEN a constructor", Kind::Obj, &["obj", rt, &self.dir("ctor")]);
        }
        let cname = self.fixture("cname", CNAME);
        if self.built("cname", cname) {
            self.case("broken.c-name.grant-all BROKEN a C name that no list holds", Kind::Plain, &["grant", "all", rt, &self.dir("cname")]);
            self.case("broken.c-name.grant-system BROKEN a C name that no library has", Kind::Sys, &["sys", libs, "files,network,processes,threads,environment,time,stdio,system", rt, &self.dir("cname"), "1"]);
        }

        // ---- The crates: a node that uses one function of one crate ----
        let externs = self.reach_bundle();
        let mut more: Vec<String> = Vec::new();
        if let Ok(externs) = &externs {
            for e in externs {
                more.push("--extern".into());
                more.push(e.clone());
            }
            for d in ["rlibs", "pm"] {
                more.push("-L".into());
                more.push(format!("dependency={}/{d}", self.dir("reach")));
            }
        }
        if self.built("reach bundle", externs.map(|e| format!("{} direct crates", e.len()))) {
            for case in ["none", "parking_lot", "dashmap", "rand", "tokio", "bounded"] {
                let name = format!("reach-{case}");
                let cfg = format!("reach_{case}");
                let mut args: Vec<&str> = more.iter().map(String::as_str).collect();
                args.extend(["--cfg", &cfg]);
                let answer = self.rustc_obj(&name, &self.tree.join("deps/reach/reach_wrap.rs"), "reach", &args).and_then(|said| self.with_rlibs("reach", &name).map(|n| format!("{said}, {n} rlibs beside them")));
                if !self.built(&name, answer.map(|_| "objects and the rlibs of the bundle".into())) {
                    continue;
                }
                let node = self.dir(&name);
                if case == "bounded" {
                    // The checked versions of the names that reach everything by their signature.
                    for input in ["1", "2", "3", "4", "5", "6"] {
                        self.case(&format!("crate.bounded.{input}.grant-none"), Kind::Sys, &["sys", libs, "none", rt, &node, input]);
                        self.case(&format!("crate.bounded.{input}.reason"), Kind::Reason, &["sys", libs, "none", rt, &node, input]);
                    }
                    self.case("crate.bounded.2.grant-system", Kind::Sys, &["sys", libs, "system", rt, &node, "2"]);
                    continue;
                }
                if case == "tokio" {
                    // r13/W: a bundle is read on more than one thread; its image and its refusal
                    // do not depend on the threads.
                    self.case("twice.crate the image and the refusal of one bundle, read on one thread and on four", Kind::Plain, &["twice", &node]);
                }
                let all = self.case(&format!("crate.{case}.grant-all"), Kind::Sys, &["sys", libs, "all", rt, &node, "1"]);
                self.case(&format!("crate.{case}.grant-none"), Kind::Sys, &["sys", libs, "none", rt, &node, "1"]);
                // The classes the node asks for, as the first line named them: the grant of exactly
                // those, and the grant without the last of them.
                let Some(asked) = all.as_deref().and_then(|a| a.split('`').nth(1)).map(str::to_string) else { continue };
                if asked != "none" {
                    self.case(&format!("crate.{case}.grant-asked"), Kind::Sys, &["sys", libs, &asked, rt, &node, "1"]);
                    let short = match asked.rsplit_once(',') {
                        Some((head, _)) => head.to_string(),
                        None => "none".to_string(),
                    };
                    self.case(&format!("crate.{case}.grant-less BROKEN"), Kind::Sys, &["sys", libs, &short, rt, &node, "1"]);
                }
            }
        }

        // r15/L: a node whose `Drop` shuts down a multi-thread runtime of tokio (`deps/pool`):
        // no image is held after a drop. In the background: the image is held until the workers
        // end.
        let externs = self.pool_bundle();
        let mut more: Vec<String> = Vec::new();
        if let Ok(externs) = &externs {
            for e in externs {
                more.extend(["--extern".into(), e.clone()]);
            }
            more.extend(["-L".into(), format!("dependency={}/rlibs", self.dir("pool-bundle"))]);
        }
        if self.built("pool bundle", externs.map(|e| format!("{} direct crates", e.len()))) {
            for (name, cfg) in [("pool", "pool_wait"), ("pool-background", "pool_background")] {
                let mut args: Vec<&str> = more.iter().map(String::as_str).collect();
                args.extend(["--cfg", cfg]);
                let answer = self.rustc_obj(name, &self.tree.join("deps/pool/pool_wrap.rs"), "pool", &args).and_then(|said| self.with_rlibs("pool-bundle", name).map(|n| format!("{said}, {n} rlibs beside them")));
                if self.built(name, answer.map(|_| "objects and the rlibs of the bundle".into())) {
                    self.case(&format!("holds.{name} a multi-thread runtime of tokio shut down in the node's Drop, 50 edits"), Kind::Plain, &["pool", rt, &self.dir(name), "50"]);
                }
            }
        }

        // ---- The memo: a second use of an image in one process ----
        // A file is kept only when its last change is two seconds old.
        std::thread::sleep(std::time::Duration::from_millis(2500));
        self.case("loadtime.small", Kind::Time, &["loadtime", "-", "none", rt, &self.dir("edit-a"), "1"]);
        self.case("memo.twice", Kind::Time, &["loadtwice", "-", "none", rt, &self.dir("edit-a"), "1", "-", "-"]);
        let twice = self.case("memo.grant BROKEN the second load holds no class", Kind::Time, &["loadtwice", "-", "time", rt, &self.dir("uses-time"), "1", "-", "grant=none"]);
        // A refusal has one text: the second load's, and the load of `uses.time.grant-none`.
        let second = twice.as_deref().and_then(|t| t.split_once(" // ")).map(|(_, second)| second.trim_end_matches(" :: memo not used"));
        self.same("memo.grant.text the refusal with a memo reads as the refusal without", second, refused.as_deref());
        // A changed byte misses: each run edits its own copy of the objects.
        for run in 0..RUNS {
            let copy = format!("edit-change-{run}");
            if let Err(e) = self.copy_dir("edit-a", &copy) {
                self.built(&copy, Err(e));
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(2500));
        self.changed();
    }

    /// The GPU bundle (`deps/gpu`: wgpu and its closure, about 2 minutes of cargo) and its load
    /// time, with no device: input 4 without `OBJGPU_LIB` answers at once. Built and run only
    /// for `only loadtime.gpu`.
    fn gpu(&mut self) {
        let rt = self.rt.clone();
        let direct = ["wgpu", "pollster", "gpudep"];
        let externs = self.bundle("gpu", &self.tree.join("deps/gpu/Cargo.toml"), &[&[]], &direct);
        let mut more: Vec<String> = Vec::new();
        if let Ok(externs) = &externs {
            for e in externs {
                more.push("--extern".into());
                more.push(e.clone());
            }
            for d in ["rlibs", "pm"] {
                more.push("-L".into());
                more.push(format!("dependency={}/{d}", self.dir("gpu")));
            }
        }
        if !self.built("gpu bundle", externs.map(|e| format!("{} direct crates", e.len()))) {
            return;
        }
        let args: Vec<&str> = more.iter().map(String::as_str).collect();
        let answer = self.rustc_obj("gpu-node", &self.tree.join("deps/gpu/gpu_wrap.rs"), "gpu", &args).and_then(|said| self.with_rlibs("gpu", "gpu-node").map(|n| format!("{said}, {n} rlibs beside them")));
        if !self.built("gpu-node", answer.map(|_| "objects and the rlibs of the bundle".into())) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(2500));
        std::env::remove_var("OBJGPU_LIB");
        let grant = "files,network,processes,threads,environment,time,stdio,system";
        println!("NOTE gpu libraries {}", gpu_libraries());
        println!("NOTE gpu grant {grant}");
        self.case("loadtime.gpu", Kind::Time, &["loadtime", gpu_libraries(), grant, &rt, &self.dir("gpu-node"), "4"]);
    }

    /// `zdep` as an rlib: one rustc call, no linker.
    fn zdep(&self) -> Result<String, String> {
        let out = self.work.join("zdep");
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
        let mut cmd = Command::new("rustc");
        cmd.args(["--edition", "2021", "--crate-name", "zdep", "--crate-type", "rlib", "--emit=link", "-C", "opt-level=3", "-C", "codegen-units=16", "-C", "panic=unwind", "-C", "debuginfo=0", "-C", "embed-bitcode=no", "-C", "extra-filename=-local"]);
        cmd.args(target_flags()).arg("--out-dir").arg(&out).arg(self.tree.join("deps/zdep/src/lib.rs")).env("RUSTC_BOOTSTRAP", "1");
        let (code, _, err) = run(&mut cmd)?;
        match code.as_str() {
            "0" => Ok("1 rlib".into()),
            _ => Err(format!("rustc exit={code}: {}", err.lines().filter(|l| l.starts_with("error")).take(3).collect::<Vec<_>>().join(" // "))),
        }
    }

    /// The probe node's objects and one object that a C compiler made from
    /// `#pragma comment(lib, "m")`: the loader's own fixture of this system's format.
    fn directive(&self) -> Result<String, String> {
        let format = if cfg!(windows) {
            "coff"
        } else if cfg!(target_os = "macos") {
            "macho"
        } else {
            "elf"
        };
        let hex = std::fs::read_to_string(self.tree.join(format!("objload/tests/directives/pragma-{format}.o.hex"))).map_err(|e| e.to_string())?;
        let digits: Vec<u8> = hex.bytes().filter(u8::is_ascii_hexdigit).collect();
        let bytes: Vec<u8> = digits.chunks(2).map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap(), 16).unwrap()).collect();
        self.copy_dir("probe", "directive")?;
        std::fs::write(self.work.join("directive/zz-pragma.o"), bytes).map_err(|e| e.to_string())?;
        Ok(format!("the probe objects and pragma-{format}.o"))
    }

    /// The probe node's objects and one object of `source`, a Rust file that is not a node file.
    fn fixture(&self, name: &str, source: &str) -> Result<String, String> {
        let file = self.work.join(format!("{name}.rs"));
        std::fs::write(&file, source).map_err(|e| e.to_string())?;
        let out = self.work.join(format!("{name}-o"));
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
        let mut cmd = Command::new("rustc");
        cmd.args(["--edition", "2021", "--crate-name", name, "--crate-type", "cdylib", "--emit=obj", "-C", "opt-level=3", "-C", "codegen-units=1", "-C", "panic=unwind", "-C", "debuginfo=0"]);
        cmd.args(target_flags()).arg("--out-dir").arg(&out).arg(&file);
        let (code, _, err) = run(&mut cmd)?;
        if code != "0" {
            return Err(format!("rustc exit={code}: {}", err.lines().filter(|l| l.starts_with("error")).take(3).collect::<Vec<_>>().join(" // ")));
        }
        self.copy_dir("probe", name)?;
        let mut n = 0;
        for e in std::fs::read_dir(&out).map_err(|e| e.to_string())?.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "o")) {
            std::fs::copy(e.path(), self.work.join(name).join(format!("zz-{name}-{n}.o"))).map_err(|e| e.to_string())?;
            n += 1;
        }
        match n {
            0 => Err("rustc made no object".into()),
            _ => Ok(format!("the probe objects and {n} object(s) of {name}.rs")),
        }
    }

    /// The memo's fixture: between the two loads the text `PARITY_MARK_A` of the object becomes
    /// `PARITY_MARK_C` and the modification time is set back. Each run has its own copy.
    fn changed(&mut self) {
        let id = "memo.change a changed byte misses";
        if self.only.as_ref().is_some_and(|o| !id.contains(o.as_str())) {
            return;
        }
        let mut answers: BTreeMap<(String, String), usize> = BTreeMap::new();
        for run_n in 0..RUNS {
            let dir = self.work.join(format!("edit-change-{run_n}"));
            let holder = std::fs::read_dir(&dir).ok().and_then(|d| d.flatten().map(|e| e.path()).find(|p| std::fs::read(p).is_ok_and(|b| b.windows(13).any(|w| w == b"PARITY_MARK_A"))));
            let Some(holder) = holder else {
                *answers.entry(("not started".into(), "no object holds the text PARITY_MARK_A".into())).or_default() += 1;
                continue;
            };
            // The host parts the argument at its first colon: a path relative to the directory
            // the host runs in has none (a drive letter of Windows has one).
            let change = format!("../edit-change-{run_n}/{}:PARITY_MARK_A:PARITY_MARK_C", holder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            let mut cmd = Command::new(&self.objhost);
            cmd.args(["loadtwice", "-", "none", &self.rt, &text(&dir), "1", "-", &change]).current_dir(self.work.join("cwd"));
            let (code, said) = match run(&mut cmd) {
                Ok((code, out, err)) => (code, self.normal(Kind::Time, out.trim(), &err).0.replace(&format!("edit-change-{run_n}"), "edit-change")),
                Err(e) => ("not started".to_string(), e),
            };
            *answers.entry((code, said)).or_default() += 1;
        }
        self.cases += 1;
        if answers.len() == 1 {
            self.steady += 1;
        }
        for ((code, said), n) in answers {
            println!("PARITY {id} | x{n} | exit={code} | {said}");
        }
    }
}

/// An object with a function that the system would run at load.
const CTOR: &str = r#"
extern "C" fn at_load() {}
#[used]
#[cfg_attr(target_os = "linux", link_section = ".init_array")]
#[cfg_attr(windows, link_section = ".CRT$XCU")]
#[cfg_attr(target_os = "macos", link_section = "__DATA,__mod_init_func")]
static AT_LOAD: extern "C" fn() = at_load;
"#;

/// An object that names a C function no list of the loader holds and no library has.
const CNAME: &str = r#"
extern "C" {
    fn goofi_parity_no_such_name() -> u32;
}
#[no_mangle]
pub extern "C" fn probe_parity_calls() -> u32 {
    unsafe { goofi_parity_no_such_name() }
}
"#;

/// The few forms of JSON that cargo's messages use.
mod json {
    pub enum Value {
        Null,
        Bool,
        Number,
        Str(String),
        List(Vec<Value>),
        Map(Vec<(String, Value)>),
    }

    impl Value {
        pub fn get(&self, key: &str) -> Option<&Value> {
            match self {
                Value::Map(m) => m.iter().find(|(k, _)| k == key).map(|(_, v)| v),
                _ => None,
            }
        }
        pub fn str(&self) -> Option<&str> {
            match self {
                Value::Str(s) => Some(s),
                _ => None,
            }
        }
        pub fn list(&self) -> &[Value] {
            match self {
                Value::List(l) => l,
                _ => &[],
            }
        }
    }

    pub fn parse(text: &str) -> Option<Value> {
        let chars: Vec<char> = text.chars().collect();
        let mut at = 0;
        value(&chars, &mut at)
    }

    fn space(c: &[char], at: &mut usize) {
        while c.get(*at).is_some_and(|x| x.is_whitespace()) {
            *at += 1;
        }
    }

    fn value(c: &[char], at: &mut usize) -> Option<Value> {
        space(c, at);
        match *c.get(*at)? {
            '{' => {
                *at += 1;
                let mut map = Vec::new();
                loop {
                    space(c, at);
                    if *c.get(*at)? == '}' {
                        *at += 1;
                        return Some(Value::Map(map));
                    }
                    let Value::Str(key) = value(c, at)? else { return None };
                    space(c, at);
                    if *c.get(*at)? != ':' {
                        return None;
                    }
                    *at += 1;
                    map.push((key, value(c, at)?));
                    space(c, at);
                    if *c.get(*at)? == ',' {
                        *at += 1;
                    }
                }
            }
            '[' => {
                *at += 1;
                let mut list = Vec::new();
                loop {
                    space(c, at);
                    if *c.get(*at)? == ']' {
                        *at += 1;
                        return Some(Value::List(list));
                    }
                    list.push(value(c, at)?);
                    space(c, at);
                    if *c.get(*at)? == ',' {
                        *at += 1;
                    }
                }
            }
            '"' => {
                *at += 1;
                let mut s = String::new();
                loop {
                    let ch = *c.get(*at)?;
                    *at += 1;
                    match ch {
                        '"' => return Some(Value::Str(s)),
                        '\\' => {
                            let e = *c.get(*at)?;
                            *at += 1;
                            match e {
                                'n' => s.push('\n'),
                                't' => s.push('\t'),
                                'r' => s.push('\r'),
                                'u' => {
                                    let hex: String = c.get(*at..*at + 4)?.iter().collect();
                                    *at += 4;
                                    s.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?).unwrap_or('?'));
                                }
                                other => s.push(other),
                            }
                        }
                        other => s.push(other),
                    }
                }
            }
            't' | 'f' | 'n' => {
                let word: String = c[*at..].iter().take_while(|x| x.is_ascii_alphabetic()).collect();
                *at += word.len();
                Some(if word == "null" { Value::Null } else { Value::Bool })
            }
            _ => {
                let n = c[*at..].iter().take_while(|x| x.is_ascii_digit() || matches!(x, '-' | '+' | '.' | 'e' | 'E')).count();
                if n == 0 {
                    return None;
                }
                *at += n;
                Some(Value::Number)
            }
        }
    }
}
