//! cargo's `RUSTC_WRAPPER`, as a mode of the signed program: cargo stays the build driver of a
//! bundle with dependencies, and no linker runs. cargo calls `objhost <rustc> <args...>`
//! (`objhost wrap <rustc> <args...>` is the same call by name).
//!
//!   a probe (`-vV`, `--print`, no crate name,    passed to rustc unchanged
//!   no code emitted: a build script's check)
//!   a library crate (`lib`, `rlib`)              passed through: rustc writes the rlib itself;
//!                                                its `--extern` rlibs are kept beside it
//!   a build script (`build_script_<stem>`, bin)  objects, and at the path cargo runs a launcher:
//!                                                this program, which finds its objects by its own
//!                                                directory (`goofi-script`) and runs `main` in memory
//!   a proc macro                                 the prebuilt, signed library of the lock goofi owns
//!   the bundle's node crate (primary package)    objects and the list of its rlibs, for `objhost obj`
//!   anything else (a binary, a test)             refused: it would need a linker
//!
//! Environment: `OBJHOST_WRAP_RT` the runtime library; `OBJHOST_WRAP_PM` the directory of the
//! prebuilt proc macros and their `proc-macros.lock`; `OBJHOST_WRAP_SDK` the runtime's SDK rlib,
//! which the node crate gets in place of cargo's crate of that name; `OBJHOST_WRAP_NODE` where the node's objects go;
//! `OBJHOST_WRAP_LAUNCHER` `link` (default: a hard link, else a copy), `copy` or `symlink`;
//! `OBJHOST_WRAP_RECORD` set on the release machine: proc macros compile for real and are added
//! to the lock; `OBJHOST_WRAP_LOG` a file that gets one line for each call.

use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

const SCRIPT: &str = "goofi-script";
const LOCK: &str = "proc-macros.lock";

/// Whether cargo called this program as its wrapper: the first argument is a rustc program.
pub fn called_as_wrapper(args: &[String]) -> bool {
    args.first().and_then(|a| Path::new(a).file_stem()).is_some_and(|s| s.eq_ignore_ascii_case("rustc"))
}

/// The objects and the runtime of a build script launcher: this program, started by cargo at a
/// path whose directory holds `goofi-script`. None when this program was started as itself.
pub fn launcher() -> Option<(String, String)> {
    let first = PathBuf::from(std::env::args_os().next()?);
    let mut dirs: Vec<PathBuf> = first.is_absolute().then(|| first.parent().map(Path::to_path_buf)).flatten().into_iter().collect();
    dirs.extend(std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)));
    let text = dirs.iter().find_map(|d| fs::read_to_string(d.join(SCRIPT)).ok())?;
    let mut lines = text.lines();
    Some((lines.next()?.to_string(), lines.next()?.to_string()))
}

/// One call of cargo: rustc as asked, or the action that replaces it. Ends the process with
/// rustc's exit code; a refusal goes to stderr, where cargo shows it.
pub fn run(args: &[String]) -> ! {
    let code = match wrap(args) {
        Ok(code) => code,
        Err(text) => {
            eprintln!("{text}");
            1
        }
    };
    std::process::exit(code);
}

fn wrap(args: &[String]) -> Result<i32, String> {
    let (rustc, args) = args.split_first().ok_or("usage: objhost wrap <rustc> <args...>")?;
    let call = Call::parse(args);
    let action = call.action();
    log(&format!("{action} | {} {} | {}", env("CARGO_PKG_NAME").unwrap_or_default(), env("CARGO_PKG_VERSION").unwrap_or_default(), args.join(" ")));
    match action {
        Action::Pass => rustc_run(rustc, args),
        Action::Library => {
            let out = call.out()?;
            let externs: String = call.externs().iter().map(|e| format!("{e}\n")).collect();
            fs::write(out.join(format!("lib{}{}.externs", call.name, call.extra)), externs).map_err(|e| e.to_string())?;
            rustc_run(rustc, args)
        }
        Action::Script => script(rustc, &call),
        Action::ProcMacro => proc_macro(rustc, &call),
        Action::Node => node(rustc, &call),
        Action::Refuse => Err(format!("objhost wrap: refused: crate `{}` of type {} needs a linker", call.name, call.types.join(","))),
    }
}

#[derive(Clone, Copy, Debug)]
enum Action {
    Pass,
    Library,
    Script,
    ProcMacro,
    Node,
    Refuse,
}

impl std::fmt::Display for Action {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Action::Pass => "pass",
            Action::Library => "library",
            Action::Script => "script",
            Action::ProcMacro => "proc-macro",
            Action::Node => "node",
            Action::Refuse => "refuse",
        })
    }
}

/// The arguments of one rustc call, as cargo sends them.
struct Call {
    args: Vec<String>,
    name: String,
    types: Vec<String>,
    out: Option<PathBuf>,
    extra: String,
    probe: bool,
}

impl Call {
    fn parse(args: &[String]) -> Call {
        let mut call = Call { args: args.to_vec(), name: String::new(), types: Vec::new(), out: None, extra: String::new(), probe: false };
        let mut it = args.iter().peekable();
        while let Some(a) = it.next() {
            match a.as_str() {
                "--crate-name" => call.name = it.next().cloned().unwrap_or_default(),
                "--crate-type" => call.types.extend(it.next().cloned()),
                "--out-dir" => call.out = it.next().map(PathBuf::from),
                "-C" => {
                    if let Some(v) = it.peek().and_then(|v| v.strip_prefix("extra-filename=")) {
                        call.extra = v.to_string();
                    }
                }
                "-vV" | "-V" | "--version" | "-" => call.probe = true,
                _ if a.starts_with("--print") => call.probe = true,
                _ => {
                    if let Some(v) = a.strip_prefix("--crate-name=") {
                        call.name = v.to_string();
                    } else if let Some(v) = a.strip_prefix("--crate-type=") {
                        call.types.push(v.to_string());
                    } else if let Some(v) = a.strip_prefix("--out-dir=") {
                        call.out = Some(PathBuf::from(v));
                    } else if let Some(v) = a.strip_prefix("--emit=") {
                        call.probe |= !v.split(',').any(|e| e.starts_with("link") || e.starts_with("obj"));
                    } else if let Some(v) = a.strip_prefix("-Cextra-filename=") {
                        call.extra = v.to_string();
                    }
                }
            }
        }
        call
    }

    fn action(&self) -> Action {
        let primary = env("CARGO_PRIMARY_PACKAGE").is_some();
        let types: Vec<&str> = self.types.iter().map(String::as_str).collect();
        if self.probe || self.name.is_empty() {
            Action::Pass
        } else if self.name.starts_with("build_script_") && types == ["bin"] {
            Action::Script
        } else if types == ["proc-macro"] {
            Action::ProcMacro
        } else if primary && !types.is_empty() && types.iter().all(|t| matches!(*t, "lib" | "rlib" | "cdylib" | "dylib" | "staticlib")) {
            Action::Node
        } else if types.is_empty() || types.iter().all(|t| matches!(*t, "lib" | "rlib")) {
            Action::Library
        } else {
            Action::Refuse
        }
    }

    fn out(&self) -> Result<&Path, String> {
        self.out.as_deref().ok_or_else(|| format!("objhost wrap: cargo gave no --out-dir for `{}`", self.name))
    }

    /// The paths of the `--extern name=path` arguments (a sysroot crate has no path).
    fn externs(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut it = self.args.iter();
        while let Some(a) = it.next() {
            let value = if a == "--extern" { it.next().map(String::as_str) } else { a.strip_prefix("--extern=") };
            if let Some((_, path)) = value.and_then(|v| v.split_once('=')) {
                out.push(path.to_string());
            }
        }
        out
    }

    /// The arguments with `--emit` set to `emit` and every `--crate-type` replaced by `kind`.
    fn rewritten(&self, emit: &str, kind: Option<&str>) -> Vec<String> {
        let mut out = Vec::new();
        let mut it = self.args.iter();
        let mut typed = false;
        while let Some(a) = it.next() {
            if a.starts_with("--emit") {
                if a == "--emit" {
                    it.next();
                }
                out.push(format!("--emit={emit}"));
            } else if a == "--crate-type" && kind.is_some() {
                it.next();
                if !typed {
                    out.extend(["--crate-type".to_string(), kind.unwrap_or_default().to_string()]);
                    typed = true;
                }
            } else {
                out.push(a.clone());
            }
        }
        out
    }

    /// The `feature` cfgs cargo set, sorted, joined by commas; `-` for none.
    fn features(&self) -> String {
        let mut features: Vec<&str> = self.args.iter().filter_map(|a| a.strip_prefix("feature=\"")?.strip_suffix('"')).collect();
        features.sort_unstable();
        if features.is_empty() {
            "-".into()
        } else {
            features.join(",")
        }
    }

    /// The `--target` cargo passed, for the tag object of the same target.
    fn target(&self) -> Vec<String> {
        self.args.iter().position(|a| a == "--target").and_then(|i| self.args.get(i + 1)).map(|t| vec!["--target".to_string(), t.clone()]).unwrap_or_default()
    }
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn need(name: &str) -> Result<String, String> {
    env(name).ok_or_else(|| format!("objhost wrap: {name} is not set"))
}

fn log(line: &str) {
    if let Some(path) = env("OBJHOST_WRAP_LOG") {
        if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = f.write_all(format!("{line}\n").as_bytes());
        }
    }
}

fn rustc_run(rustc: &str, args: &[String]) -> Result<i32, String> {
    let status = Command::new(rustc).args(args).status().map_err(|e| format!("objhost wrap: {rustc} did not start: {e}"))?;
    Ok(status.code().unwrap_or(1))
}

/// The objects rustc wrote for `<name><extra>` in `out`, moved into `dir`.
fn take_objects(call: &Call, out: &Path, dir: &Path) -> Result<usize, String> {
    let stem = format!("{}{}", call.name, call.extra);
    let mut count = 0;
    for entry in fs::read_dir(out).map_err(|e| e.to_string())? {
        let path = entry.map_err(|e| e.to_string())?.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        if name.starts_with(&stem) && name.ends_with(".o") {
            fs::rename(&path, dir.join(name)).map_err(|e| format!("{}: {e}", path.display()))?;
            count += 1;
        }
    }
    Ok(count)
}

/// Every rlib that `externs` reach, through the `.externs` file the wrapper wrote beside each.
/// cargo names a dependency's `.rmeta` where the metadata is enough; the rlib is beside it.
fn closure(externs: &[String]) -> Vec<PathBuf> {
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut todo: Vec<PathBuf> = externs.iter().map(PathBuf::from).collect();
    while let Some(path) = todo.pop() {
        let rlib = match path.extension().and_then(|e| e.to_str()) {
            Some("rmeta") | Some("rlib") => path.with_extension("rlib"),
            _ => continue,
        };
        if seen.contains(&rlib) {
            continue;
        }
        if let Ok(text) = fs::read_to_string(rlib.with_extension("externs")) {
            todo.extend(text.lines().map(PathBuf::from));
        }
        seen.push(rlib);
    }
    seen.sort();
    seen
}

/// The objects directory of a program or a node: its objects, the tag object, and `deps.list`
/// with the rlibs it links (read when the objects load, after cargo has written every rlib).
fn objects_dir(rustc: &str, call: &Call, out: &Path, dir: &Path, runtime_has: Option<&Path>) -> Result<String, String> {
    let _ = fs::remove_dir_all(dir);
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let count = take_objects(call, out, dir)?;
    let rlibs: Vec<PathBuf> = closure(&call.externs()).into_iter().filter(|p| Some(p.as_path()) != runtime_has).collect();
    let list: String = rlibs.iter().map(|p| format!("{}\n", p.display())).collect();
    fs::write(dir.join("deps.list"), list).map_err(|e| e.to_string())?;
    tag_object(rustc, call, dir)?;
    Ok(format!("{count} objects, {} rlibs", rlibs.len()))
}

/// The runtime build tag as an object of its own: the objects of a program or of a dependency
/// have no goofi wrapper to name it.
fn tag_object(rustc: &str, call: &Call, dir: &Path) -> Result<(), String> {
    let rt = need("OBJHOST_WRAP_RT")?;
    let tag = crate::gate::run(&["tag", &rt])?;
    let src = dir.join("tag.rs");
    fs::write(&src, format!("extern \"C\" {{\n    #[link_name = \"{tag}\"]\n    static RT_TAG: u8;\n}}\n#[used]\nstatic RT_TAG_REF: &u8 = unsafe {{ &RT_TAG }};\n")).map_err(|e| e.to_string())?;
    // A `cdylib` unit, as a node's own: for a `lib` unit an MSVC target writes `/INCLUDE:` of the
    // `#[used]` static into `.drectve`, a linker directive the gate refuses.
    let mut args: Vec<OsString> = ["--edition", "2021", "--crate-name", "goofi_tag", "--crate-type", "cdylib", "--emit=obj", "-C", "opt-level=3", "-C", "panic=unwind"].map(OsString::from).to_vec();
    args.extend(call.target().into_iter().map(OsString::from));
    args.extend([OsString::from("-o"), dir.join("zz-tag.o").into_os_string(), src.into_os_string()]);
    let status = Command::new(rustc).args(&args).status().map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!("objhost wrap: the tag object did not compile ({status})"));
    }
    Ok(())
}

/// A build script: objects in `<out>/<name><extra>.objs`, `goofi-script` beside them, and at the
/// program's path (where cargo looks, and from where it links `build-script-build`) this program.
fn script(rustc: &str, call: &Call) -> Result<i32, String> {
    let out = call.out()?;
    let code = rustc_run(rustc, &call.rewritten("dep-info,obj", None))?;
    if code != 0 {
        return Ok(code);
    }
    let dir = out.join(format!("{}{}.objs", call.name, call.extra));
    let made = objects_dir(rustc, call, out, &dir, None)?;
    fs::write(out.join(SCRIPT), format!("{}\n{}\n", need("OBJHOST_WRAP_RT")?, dir.display())).map_err(|e| e.to_string())?;
    let program = out.join(format!("{}{}{}", call.name, call.extra, std::env::consts::EXE_SUFFIX));
    let how = launcher_at(&program)?;
    log(&format!("script made | {} | {made} | launcher {how}", program.display()));
    Ok(0)
}

/// This program at `path`: a hard link, a copy or a symbolic link, as `OBJHOST_WRAP_LAUNCHER` says.
fn launcher_at(path: &Path) -> Result<String, String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let _ = fs::remove_file(path);
    let copy = |why: String| fs::copy(&me, path).map(|_| why).map_err(|e| format!("objhost wrap: the launcher {}: {e}", path.display()));
    match env("OBJHOST_WRAP_LAUNCHER").as_deref().unwrap_or("link") {
        "copy" => copy("copy".into()),
        "symlink" => symlink(&me, path),
        "link" => match fs::hard_link(&me, path) {
            Ok(()) => Ok("hard link".into()),
            Err(e) => copy(format!("copy (the hard link failed: {e})")),
        },
        other => Err(format!("objhost wrap: OBJHOST_WRAP_LAUNCHER `{other}` is not link, copy or symlink")),
    }
}

#[cfg(unix)]
fn symlink(me: &Path, path: &Path) -> Result<String, String> {
    std::os::unix::fs::symlink(me, path).map(|_| "symbolic link".into()).map_err(|e| e.to_string())
}

#[cfg(not(unix))]
fn symlink(_me: &Path, _path: &Path) -> Result<String, String> {
    Err("objhost wrap: a symbolic launcher is for Linux and macOS".into())
}

/// A proc macro: the prebuilt library the lock names for this crate, version and features,
/// copied to the path cargo gives downstream crates (`--extern <name>=<out>/<file>`).
fn proc_macro(rustc: &str, call: &Call) -> Result<i32, String> {
    let out = call.out()?;
    let pm = PathBuf::from(need("OBJHOST_WRAP_PM")?);
    let version = env("CARGO_PKG_VERSION").unwrap_or_default();
    let features = call.features();
    let (prefix, suffix) = (std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
    let file = format!("{prefix}{}{}{suffix}", call.name, call.extra);
    if env("OBJHOST_WRAP_RECORD").is_some() {
        let code = rustc_run(rustc, &call.args)?;
        if code == 0 {
            fs::create_dir_all(&pm).map_err(|e| e.to_string())?;
            let kept = format!("{prefix}{}-{version}{suffix}", call.name);
            fs::copy(out.join(&file), pm.join(&kept)).map_err(|e| format!("{file}: {e}"))?;
            let mut lock = fs::OpenOptions::new().create(true).append(true).open(pm.join(LOCK)).map_err(|e| e.to_string())?;
            lock.write_all(format!("{} {version} {features} {kept}\n", call.name).as_bytes()).map_err(|e| e.to_string())?;
        }
        return Ok(code);
    }
    let lock = fs::read_to_string(pm.join(LOCK)).unwrap_or_default();
    let found = lock.lines().find_map(|l| match l.split_whitespace().collect::<Vec<_>>()[..] {
        [n, v, f, kept] if n == call.name && v == version && f == features => Some(kept.to_string()),
        _ => None,
    });
    let Some(kept) = found else {
        return Err(format!("objhost wrap: refused: proc macro `{} {version}` with features `{features}` is not in goofi's prebuilt set ({})", call.name, pm.join(LOCK).display()));
    };
    fs::copy(pm.join(&kept), out.join(&file)).map_err(|e| format!("{kept}: {e}"))?;
    fs::write(out.join(format!("{}{}.d", call.name, call.extra)), "").map_err(|e| e.to_string())?;
    log(&format!("proc-macro prebuilt | {kept} -> {}", out.join(&file).display()));
    Ok(0)
}

/// The bundle's node crate: objects (a `cdylib` emits its exports) and the rlibs it links, in
/// `OBJHOST_WRAP_NODE` or `<out>/<name><extra>.objs`. The SDK is the runtime's copy: cargo's
/// `--extern` of a crate by the SDK's name is replaced by `OBJHOST_WRAP_SDK`.
fn node(rustc: &str, call: &Call) -> Result<i32, String> {
    let out = call.out()?;
    let mut call = Call { args: call.rewritten("dep-info,obj", Some("cdylib")), ..Call::parse(&call.args) };
    if let Some(sdk) = env("OBJHOST_WRAP_SDK") {
        let sdk = PathBuf::from(sdk);
        let name = sdk.file_stem().and_then(|s| s.to_str()).and_then(|s| s.strip_prefix("lib")).and_then(|s| s.split('-').next()).unwrap_or_default().to_string();
        let mut args = Vec::new();
        let mut it = call.args.iter();
        while let Some(a) = it.next() {
            match it.as_slice().first() {
                Some(v) if a == "--extern" && v.split_once('=').is_some_and(|(n, _)| n == name) => {
                    it.next();
                }
                _ => args.push(a.clone()),
            }
        }
        args.extend(["--extern".to_string(), format!("{name}={}", sdk.display()), "-L".to_string(), format!("dependency={}", sdk.parent().unwrap_or(Path::new(".")).display())]);
        call.args = args;
    }
    let code = rustc_run(rustc, &call.args)?;
    if code != 0 {
        return Ok(code);
    }
    let sdk = env("OBJHOST_WRAP_SDK").map(PathBuf::from);
    let dir = env("OBJHOST_WRAP_NODE").map(PathBuf::from).unwrap_or_else(|| out.join(format!("{}{}.objs", call.name, call.extra)));
    let made = objects_dir(rustc, &call, out, &dir, sdk.as_deref())?;
    log(&format!("node made | {} | {made}", dir.display()));
    Ok(0)
}
