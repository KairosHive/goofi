//! The kill-point matrix of the update prototype. One program, the same on every OS.
//!
//! A case makes an install root, drives the real launcher and the real stand-in version (both
//! built with the `faults` feature), kills a process at one named point, starts goofi again and
//! reads the settled state. The rule that every case holds:
//!
//! - the old version is current and its tree is whole, or the new version is current and both
//!   trees are whole; `current` never names a missing tree;
//! - a version that answered a request is the current version after the next start;
//! - nothing waits: no pending record, no ready mark, nothing in staging.
//!
//! A BROKEN case switches one defect on (`GOOFI_UPDATE_BREAK`) and must fail: it shows that the
//! case can see the loss. A case that needs no hook of round 12 also runs against the build of
//! the protocol before it (`--base`), where it must fail.

pub mod os;

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use goofi_update::layout::{exe, ROOT_ENV};
use goofi_update::update::{faults, PORT_WAIT, PROGRAM, URL_ENV};
use goofi_update::{Root, REFUSED};
use serde_json::Value;

use os::Stop;

/// How long a case waits for a state before it fails.
const WAIT: Duration = Duration::from_secs(60);
const KILL: &str = "GOOFI_UPDATE_KILL_AT";
const FAIL: &str = "GOOFI_UPDATE_FAIL_AT";
const BREAK: &str = "GOOFI_UPDATE_BREAK";
const HOLD: &str = "GOOFI_UPDATE_HOLD_AT";
const HOLD_FILE: &str = "GOOFI_UPDATE_HOLD_FILE";
const TRACE: &str = "GOOFI_UPDATE_TRACE";
const PORT_WAIT_MS: &str = "GOOFI_PORT_WAIT_MS";
const TRIAL_SECONDS: &str = "GOOFI_TRIAL_SECONDS";
/// How long the cleanup after a commit may take, once the wanted version serves and nothing
/// waits, before a case says that the root is wrong.
const CLEANUP: Duration = Duration::from_secs(10);
/// The files of the release that the cost of a flush is measured with.
const BIG_FILES: usize = 2000;
const V1: &str = "1.0.0";
const V2: &str = "2.0.0";
const V3: &str = "3.0.0";

/// The three programs of one build.
#[derive(Clone)]
pub struct Bins {
    pub launcher: PathBuf,
    pub app: PathBuf,
    pub mkrelease: PathBuf,
}

impl Bins {
    /// The programs in a cargo output directory.
    pub fn in_dir(dir: &Path) -> Result<Bins, String> {
        let bins = Bins { launcher: dir.join(exe("goofi")), app: dir.join(exe(PROGRAM)), mkrelease: dir.join(exe("mkrelease")) };
        if let Some(missing) = [&bins.launcher, &bins.app, &bins.mkrelease].into_iter().find(|p| !p.is_file()) {
            return Err(format!("{} is missing; build the launcher, the app and mkrelease with the `faults` feature", missing.display()));
        }
        Ok(bins)
    }
}

/// The releases that the cases install, published as `file://` manifests.
pub struct World {
    dir: PathBuf,
    bins: Bins,
    cases: AtomicU32,
    /// The port of every case that ended, held, and when the last one was taken.
    plugs: Mutex<(Vec<TcpListener>, Option<Instant>)>,
}

impl Drop for World {
    fn drop(&mut self) {
        self.rest();
    }
}

fn file_url(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    format!("file://{}{text}", if text.starts_with('/') { "" } else { "/" })
}

impl World {
    /// Make the releases under `dir` with the release key `key`: `v1`, `v2`, `v3`, and `v2bad`,
    /// a 2.0.0 that ends at its start. With `big`, also `v2big`: a 2.0.0 of `BIG_FILES` files.
    pub fn new(dir: &Path, bins: &Bins, key: &Path, big: bool) -> Result<World, String> {
        let _ = fs::remove_dir_all(dir);
        fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        let dir = fs::canonicalize(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        // Windows: the long form `\\?\C:\x` is no path for a `file://` URL.
        let dir = PathBuf::from(dir.to_string_lossy().trim_start_matches(r"\\?\"));
        let world = World { dir, bins: bins.clone(), cases: AtomicU32::new(0), plugs: Mutex::new((Vec::new(), None)) };
        let big = big.then_some(("v2big", V2, None));
        for (name, version, behaviour) in [("v1", V1, None), ("v2", V2, None), ("v3", V3, None), ("v2bad", V2, Some(r#"{"exit_at_start": 3}"#))].into_iter().chain(big) {
            let tree = world.dir.join(format!("tree-{name}"));
            let io = |e: std::io::Error| format!("make the tree of {name}: {e}");
            fs::create_dir_all(&tree).map_err(io)?;
            if name == "v2big" {
                fs::create_dir_all(tree.join("data")).map_err(io)?;
                for n in 0..BIG_FILES {
                    fs::write(tree.join("data").join(format!("{n:04}.bin")), format!("{n:04096}")).map_err(io)?;
                }
            }
            fs::copy(&bins.app, tree.join(exe(PROGRAM))).map_err(io)?;
            fs::write(tree.join("asset.txt"), format!("asset of {version}\n")).map_err(io)?;
            if let Some(behaviour) = behaviour {
                fs::write(tree.join("behaviour.json"), behaviour).map_err(io)?;
            }
            let mut release = Command::new(&bins.mkrelease);
            release.arg("release").arg("--key").arg(key).arg("--dist").arg(world.dir.join(format!("dist-{name}")));
            let done = release.args(["--version", version]).arg("--tree").arg(&tree).output().map_err(|e| format!("mkrelease: {e}"))?;
            if !done.status.success() {
                return Err(format!("mkrelease {name}: {}", String::from_utf8_lossy(&done.stderr)));
            }
        }
        Ok(world)
    }

    fn url(&self, release: &str) -> String {
        file_url(&self.dir.join(format!("dist-{release}")).join("manifest.json"))
    }

    /// A case can end while a version waits for its port: that process has no record yet, so
    /// the case cannot name it. The port of an ended case stays held, so that process never
    /// serves: it ends when its wait ends. This waits that long, once.
    fn rest(&self) {
        let last = self.plugs.lock().ok().and_then(|mut plugs| plugs.1.take());
        if let Some(left) = last.and_then(|at| (at + PORT_WAIT + Duration::from_secs(1)).checked_duration_since(Instant::now())) {
            std::thread::sleep(left);
        }
    }

    /// The processes on this machine whose program is one of this world: a launcher of the
    /// build, a version in an install root of a case. After the cases there must be none.
    pub fn left(&self) -> Vec<String> {
        self.rest();
        let mine = [self.dir.as_path(), self.bins.launcher.as_path()];
        mine.into_iter().flat_map(running_from).map(|(pid, program)| format!("{pid} {program}")).collect()
    }
}

/// The processes whose program file, or command line, has `path` in it.
fn running_from(path: &Path) -> Vec<(u32, String)> {
    // One spelling for a path: Windows names a file with either slash and in either case.
    let spell = |path: &str| path.replace('\\', "/").to_lowercase();
    let path = spell(&path.to_string_lossy());
    os::programs().into_iter().filter(|(_, program)| spell(program).contains(&path)).collect()
}

/// One case: its install root, its port, and the processes it started.
struct Run<'a> {
    world: &'a World,
    dir: PathBuf,
    root: Root,
    port: u16,
    /// The defect that is switched on for every process of the case.
    breaks: Option<&'static str>,
    launchers: Vec<Child>,
    /// Every version that answered a request.
    served: BTreeSet<String>,
}

impl Drop for Run<'_> {
    fn drop(&mut self) {
        if let (Some(port), Ok(mut plugs)) = (self.halt(), self.world.plugs.lock()) {
            plugs.0.push(port);
            plugs.1 = Some(Instant::now());
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl<'a> Run<'a> {
    fn new(world: &'a World, breaks: Option<&'static str>) -> Result<Run<'a>, String> {
        let dir = world.dir.join(format!("case-{}", world.cases.fetch_add(1, Ordering::Relaxed)));
        let root = Root::at(dir.join("root"));
        fs::create_dir_all(root.dir()).map_err(|e| format!("create {}: {e}", root.dir().display()))?;
        fs::write(root.dir().join("install.json"), r#"{"manager": "self", "channel": "stable"}"#).map_err(|e| format!("write the receipt: {e}"))?;
        let port = TcpListener::bind(("127.0.0.1", 0)).and_then(|l| l.local_addr()).map_err(|e| format!("find a free port: {e}"))?.port();
        Ok(Run { world, dir, root, port, breaks, launchers: Vec::new(), served: BTreeSet::new() })
    }

    /// A command of this install that reads its updates from `release`, with no fault but the
    /// case's defect.
    fn command(&self, program: &Path, release: &str) -> Command {
        let mut command = Command::new(program);
        command.stdin(Stdio::null());
        self.dressed(command, release)
    }

    /// `command` with the install root and the release of this case, and with no fault of the
    /// environment of this program.
    fn dressed(&self, mut command: Command, release: &str) -> Command {
        command.env(ROOT_ENV, self.root.dir()).env(URL_ENV, self.world.url(release));
        for name in [KILL, FAIL, BREAK, HOLD, HOLD_FILE, TRACE, PORT_WAIT_MS, TRIAL_SECONDS, "GOOFI_UPDATE_SLOW_AT", "GOOFI_UPDATE_READY_OWNER"] {
            command.env_remove(name);
        }
        if let Some(breaks) = self.breaks {
            command.env(BREAK, breaks);
        }
        command
    }

    /// The first install: 1.0.0 is current.
    fn install(&self) -> Result<(), String> {
        let done = self.command(&self.world.bins.launcher, "v1").args(["--install", "--version", V1]).output().map_err(|e| format!("start the launcher: {e}"))?;
        match done.status.success() {
            true => Ok(()),
            false => Err(format!("install: {}", String::from_utf8_lossy(&done.stderr))),
        }
    }

    /// `goofi update apply` by the installed version `running`: stage `release` and name it.
    fn apply(&self, running: &str, release: &str) -> Result<(), String> {
        self.apply_with(running, release, &[])
    }

    fn apply_with(&self, running: &str, release: &str, faults: &[(&str, &OsStr)]) -> Result<(), String> {
        let done = self.command(&self.root.version(running).join(exe(PROGRAM)), release).args(["update", "apply"]).envs(faults.iter().copied()).output().map_err(|e| format!("start version {running}: {e}"))?;
        let said = String::from_utf8_lossy(&done.stdout).trim().to_string();
        match serde_json::from_str::<Value>(&said).is_ok_and(|v| v["ok"] == Value::Bool(true)) {
            true => Ok(()),
            false => Err(format!("apply {release}: `{said}` {}", String::from_utf8_lossy(&done.stderr))),
        }
    }

    fn log_path(&self, launcher: usize) -> PathBuf {
        self.dir.join(format!("launcher-{launcher}.log"))
    }

    fn log(&self, launcher: usize) -> String {
        fs::read(self.log_path(launcher)).map(|b| String::from_utf8_lossy(&b).trim().replace('\n', " / ")).unwrap_or_default()
    }

    /// A serve start of the launcher, with `faults` in its environment and in that of every
    /// version it starts. Answers its number.
    fn serve(&mut self, release: &str, faults: &[(&str, &str)]) -> Result<usize, String> {
        let port = self.port.to_string();
        self.launch(release, &["--port", &port], faults, None)
    }

    /// The same in a terminal session of its own, so that the case can give it `stop`.
    fn serve_apart(&mut self, release: &str, faults: &[(&str, &str)], stop: Stop) -> Result<usize, String> {
        let port = self.port.to_string();
        self.launch(release, &["--port", &port], faults, Some(stop))
    }

    /// Start the launcher with `words`, in a terminal session of its own when the case gives it
    /// a stop request (`apart`). Its output goes to the log of its number.
    fn launch(&mut self, release: &str, words: &[&str], faults: &[(&str, &str)], apart: Option<Stop>) -> Result<usize, String> {
        let number = self.launchers.len();
        let log = File::create(self.log_path(number)).map_err(|e| format!("create the log: {e}"))?;
        let launcher = &self.world.bins.launcher;
        let mut command = match apart {
            Some(stop) => self.dressed(os::terminal(launcher, stop), release),
            None => self.command(launcher, release),
        };
        command.args(words).envs(faults.iter().copied());
        command.stdout(log.try_clone().map_err(|e| format!("the log: {e}"))?).stderr(log);
        self.launchers.push(command.spawn().map_err(|e| format!("start the launcher: {e}"))?);
        Ok(number)
    }

    /// Run the launcher with `words` to its end, as a user types a command. Answers its exit
    /// code and what it said.
    fn command_line(&mut self, release: &str, words: &[&str]) -> Result<(i32, String), String> {
        let launcher = self.launch(release, words, &[], None)?;
        self.exited(launcher)?;
        Ok((self.code(launcher).unwrap_or(-1), self.log(launcher)))
    }

    fn http(&self, method: &str, path: &str) -> Option<String> {
        self.http_within(method, path, WAIT)
    }

    fn http_within(&self, method: &str, path: &str, wait: Duration) -> Option<String> {
        let mut stream = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], self.port)), Duration::from_millis(500)).ok()?;
        stream.set_read_timeout(Some(wait)).ok()?;
        write!(stream, "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").ok()?;
        let mut answer = String::new();
        stream.read_to_string(&mut answer).ok()?;
        answer.split_once("\r\n\r\n").map(|(_, body)| body.to_string())
    }

    fn json(&self, method: &str, path: &str) -> Value {
        self.http(method, path).and_then(|body| serde_json::from_str(&body).ok()).unwrap_or(Value::Null)
    }

    /// The version that answers on the port now.
    fn serves(&mut self) -> Option<String> {
        let version = self.json("GET", "/api/version")["version"].as_str()?.to_string();
        self.served.insert(version.clone());
        Some(version)
    }

    /// Wait until `done` answers true; else fail with `what`, the records and the logs.
    fn wait(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) -> Result<(), String> {
        let deadline = Instant::now() + WAIT;
        while !done(self) {
            if Instant::now() > deadline {
                return Err(format!("{what}: not in {} s; {}", WAIT.as_secs(), self.evidence()));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    }

    fn wait_serves(&mut self, version: &str) -> Result<(), String> {
        self.wait(&format!("version {version} serves"), |run| run.serves().as_deref() == Some(version))
    }

    /// The process that the fault names died at `point`: its line is in the launcher's output.
    fn killed(&mut self, launcher: usize, point: &str) -> Result<(), String> {
        self.wait(&format!("a process dies at {point}"), |run| run.log(launcher).contains(&format!("fault: killed at {point}")))
    }

    fn exited(&mut self, launcher: usize) -> Result<(), String> {
        self.wait(&format!("launcher {launcher} ends"), |run| run.ended(launcher))
    }

    fn ended(&mut self, launcher: usize) -> bool {
        !matches!(self.launchers[launcher].try_wait(), Ok(None))
    }

    /// The exit code of a launcher that ended; none for one that a signal ended.
    fn code(&mut self, launcher: usize) -> Option<i32> {
        self.launchers[launcher].try_wait().ok().flatten().and_then(|status| status.code())
    }

    /// The launcher ended with `code` and said `text`.
    fn ended_with(&mut self, launcher: usize, code: i32, text: &str) -> Result<(), String> {
        self.exited(launcher)?;
        match (self.code(launcher), self.log(launcher).contains(text)) {
            (Some(with), true) if with == code => Ok(()),
            (with, _) => Err(format!("the launcher must end with {code} and say `{text}`; it ended with {with:?}; {}", self.evidence())),
        }
    }

    fn current(&self) -> Option<String> {
        self.root.current().ok().flatten()
    }

    /// Whether the records say that `version` waits for its trial.
    fn waits(&self, version: &str) -> bool {
        self.root.pending().is_ok_and(|p| p.is_some_and(|p| p.version == version))
    }

    /// Whether a record says that a version waits, or the record cannot be read.
    fn something_waits(&self) -> bool {
        !matches!(self.root.pending(), Ok(None))
    }

    /// Nothing was decided about `version`: it waits for its trial, its tree is there, the old
    /// version is current and no failure is written.
    fn on_trial(&self, version: &str, old: &str) -> Result<(), String> {
        let mut wrong = Vec::new();
        if !self.waits(version) {
            wrong.push(format!("version {version} does not wait for its trial any more"));
        }
        if !self.root.version(version).join(exe(PROGRAM)).is_file() {
            wrong.push(format!("the tree of {version} is gone"));
        }
        if self.current().as_deref() != Some(old) {
            wrong.push(format!("`current` is not {old}"));
        }
        if !matches!(self.root.failure(), Ok(None)) {
            wrong.push("a failure is written".into());
        }
        match wrong.is_empty() {
            true => Ok(()),
            false => Err(format!("JUDGED: {}; {}", wrong.join(", "), self.evidence())),
        }
    }

    /// Stop every process of this install, by pid: the launchers this case started, then the
    /// versions that outlived them.
    fn stop(&mut self) {
        self.halt();
    }

    /// The same, and answer the port, held: no process of this install can take it after.
    fn halt(&mut self) -> Option<TcpListener> {
        for launcher in &mut self.launchers {
            let _ = launcher.kill();
            let _ = launcher.wait();
        }
        let (begun, mut by_path) = (Instant::now(), false);
        while begun.elapsed() < WAIT {
            let sessions = self.root.sessions().unwrap_or_default();
            if let (true, Ok(port)) = (sessions.is_empty(), TcpListener::bind(("127.0.0.1", self.port))) {
                return Some(port);
            }
            sessions.iter().for_each(|s| os::kill(s.pid));
            // A version that serves with no record says its process itself.
            let said = self.http_within("GET", "/api/version", Duration::from_secs(1)).and_then(|body| serde_json::from_str::<Value>(&body).ok());
            if let Some(pid) = said.and_then(|said| said["pid"].as_u64()) {
                os::kill(pid as u32);
            }
            // A process that holds the port with no record and no answer: the system names
            // every process that runs from this install root. The case says that it was so.
            if begun.elapsed() > Duration::from_secs(5) && !by_path {
                by_path = true;
                let found = running_from(self.root.dir());
                println!("    [matrix] a process held port {} with no record and no answer; by its path: {found:?}; {}", self.port, self.evidence());
                found.iter().for_each(|(pid, _)| os::kill(*pid));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    }

    fn port_is_free(&self) -> bool {
        TcpListener::bind(("127.0.0.1", self.port)).is_ok()
    }

    fn line(&self, name: &str) -> String {
        fs::read_to_string(self.root.dir().join(name)).map(|t| t.split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_else(|_| "absent".into())
    }

    fn trees(&self) -> Vec<String> {
        let mut trees: Vec<String> = fs::read_dir(self.root.versions()).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        trees.sort();
        trees
    }

    /// The records of the root, in one line.
    fn state(&self) -> String {
        let records = ["current", "previous", "next.json", "ready", "update-error.json"].map(|name| format!("{name}={}", self.line(name)));
        format!("{} trees={}", records.join(" "), self.trees().join(","))
    }

    fn evidence(&self) -> String {
        let logs: Vec<String> = (0..self.launchers.len()).map(|n| format!("launcher {n} said: {}", self.log(n))).collect();
        let log = fs::read_to_string(self.root.dir().join("log").join("update.log")).unwrap_or_default().trim().replace('\n', " / ");
        format!("{}; {}; update.log: {log}", self.state(), logs.join("; "))
    }

    /// What is wrong with the records when `want` must be the current version over `old`.
    fn wrong(&self, want: &str, old: &str) -> Vec<String> {
        let mut wrong = Vec::new();
        let program = |v: &str| self.root.version(v).join(exe(PROGRAM)).is_file();
        if self.current().as_deref() != Some(want) {
            wrong.push(format!("`current` is not {want}"));
        }
        if !program(want) {
            wrong.push(format!("the tree of the current version {want} is missing"));
        }
        if want != old && (self.root.previous().ok().flatten().as_deref() != Some(old) || !program(old)) {
            wrong.push(format!("the version before, {old}, is not kept"));
        }
        if self.something_waits() {
            wrong.push("a pending record is left".into());
        }
        if self.root.dir().join("ready").exists() {
            wrong.push("a ready mark is left".into());
        }
        if fs::read_dir(self.root.staging()).is_ok_and(|mut d| d.next().is_some()) {
            wrong.push("staging is not empty".into());
        }
        if fs::read_dir(self.root.dir()).into_iter().flatten().flatten().any(|e| e.path().extension().is_some_and(|x| x == "part")) {
            wrong.push("a part of a pointer is left".into());
        }
        wrong
    }

    /// A version that answered a request must be the current one.
    fn lost(&self, new: &str) -> Result<(), String> {
        match self.served.contains(new) && self.current().as_deref() != Some(new) {
            true => Err(format!("LOST: version {new} served, and it is not the current version; {}", self.evidence())),
            false => Ok(()),
        }
    }

    /// Stop everything, start goofi again with no fault, and hold the rule: `want` serves, it is
    /// the current version over `old`, its trees are whole and nothing waits. Answers the state.
    fn settled(&mut self, want: &str, old: &str, new: &str) -> Result<String, String> {
        self.stop();
        let launcher = self.serve("v2", &[])?;
        let deadline = Instant::now() + WAIT;
        let mut quiet: Option<Instant> = None;
        loop {
            let serves = self.serves();
            let wrong = self.wrong(want, old);
            if serves.as_deref() == Some(want) && wrong.is_empty() {
                break;
            }
            let waits = self.something_waits();
            // Another version serves and nothing waits, or the launcher ended and nothing
            // serves: this root does not change any more.
            let other = serves.as_deref().is_some_and(|v| v != want) && !waits;
            let ended = serves.is_none() && self.ended(launcher) && self.serves().is_none();
            // The wanted version serves and nothing waits: only the cleanup is still at work.
            if serves.is_some() && !waits {
                quiet.get_or_insert_with(Instant::now);
            }
            if other || ended || Instant::now() > deadline || quiet.is_some_and(|since| since.elapsed() > CLEANUP) {
                return Err(format!("after the restart: serves {serves:?}, wanted {want}; wrong: {}; {}", wrong.join(", "), self.evidence()));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        self.lost(new)?;
        // Every file of every tree against its description: once, on the settled root.
        match faults(&self.root) {
            wrong if wrong.is_empty() => Ok(format!("serves {want}; {}", self.state())),
            wrong => Err(format!("after the restart: {}; {}", wrong.join(", "), self.evidence())),
        }
    }

    /// The failure record names `version` with `kind`, and the page has a sentence for it.
    fn failure(&mut self, version: &str, kind: &str) -> Result<(), String> {
        let status = self.json("GET", "/api/update/status");
        let failure = &status["last_failure"];
        match failure["version"] == version && failure["kind"] == kind && status["failure_message"].as_str().is_some_and(|m| m.contains(version)) {
            true => Ok(()),
            false => Err(format!("the page does not say that {version} has the failure `{kind}`: {status}; {}", self.evidence())),
        }
    }
}

/// A kill of the version in `apply`, by the button. `lands`: the pending record was written, so
/// the next start tries the version. Else the old version stays, and the next click updates.
fn apply_kill(run: &mut Run, point: &str, lands: bool) -> Result<String, String> {
    run.install()?;
    let launcher = run.serve("v2", &[(KILL, point)])?;
    run.wait_serves(V1)?;
    let _ = run.http("POST", "/api/update/apply");
    run.killed(launcher, point)?;
    run.exited(launcher)?;
    if lands {
        return run.settled(V2, V1, V2);
    }
    run.settled(V1, V1, V2)?;
    // No trial began: a kill in `apply` is no failure of the version.
    if !matches!(run.root.failure(), Ok(None)) {
        return Err(format!("a failure is written after a kill in apply; {}", run.evidence()));
    }
    let answer = run.json("POST", "/api/update/apply");
    if answer["ok"] != Value::Bool(true) {
        return Err(format!("the click after the kill did not update: {answer}; {}", run.evidence()));
    }
    run.wait_serves(V2)?;
    run.settled(V2, V1, V2)
}

/// A kill of the version in `apply`, by the button, and `apply` again with no start between:
/// the second one must not take what the first one left for a whole tree.
fn apply_twice(run: &mut Run, point: &str) -> Result<String, String> {
    run.install()?;
    let launcher = run.serve("v2", &[(KILL, point)])?;
    run.wait_serves(V1)?;
    let _ = run.http("POST", "/api/update/apply");
    run.killed(launcher, point)?;
    run.exited(launcher)?;
    run.apply(V1, "v2")?;
    run.settled(V2, V1, V2)
}

/// A kill in the trial of a staged 2.0.0, at a serve start. `answers`: the version that must
/// answer before the restart: 2.0.0 when the version outlives its launcher, 1.0.0 when the
/// launcher lives and goes back. `want`: the version that is current after the restart.
fn trial_kill(run: &mut Run, point: &str, answers: Option<&str>, want: &str) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let launcher = run.serve("v2", &[(KILL, point)])?;
    run.killed(launcher, point)?;
    if let Some(version) = answers {
        run.wait_serves(version)?;
    }
    let state = run.settled(want, V1, V2)?;
    if want == V1 {
        run.failure(V2, "abandoned")?;
    }
    Ok(state)
}

/// The launcher is killed twice before the version could answer; the third start tries it.
fn killed_twice(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    for _ in 0..2 {
        let launcher = run.serve("v2", &[(KILL, "trial-begun")])?;
        run.killed(launcher, "trial-begun")?;
        run.exited(launcher)?;
    }
    run.settled(V2, V1, V2)
}

/// The measured defect. The button applies 2.0.0; the launcher dies right after it started the
/// version, which lives on, serves and holds the port. A second launcher starts on that port.
fn second_start(run: &mut Run) -> Result<String, String> {
    run.install()?;
    let first = run.serve("v2", &[(KILL, "trial-spawned")])?;
    run.wait_serves(V1)?;
    let _ = run.http("POST", "/api/update/apply");
    run.killed(first, "trial-spawned")?;
    run.wait_serves(V2)?;
    // The process that the second launcher starts dies at its start: a launcher that takes it
    // for the version on trial sees that version fail.
    let second = run.serve("v2", &[(KILL, "serve-begun")])?;
    run.exited(second)?;
    let serves = run.serves();
    run.lost(V2)?;
    if serves.as_deref() != Some(V2) || !run.root.version(V2).is_dir() {
        return Err(format!("the version that outlived its launcher serves {serves:?}; {}", run.evidence()));
    }
    run.settled(V2, V1, V2)
}

/// The same without a kill point, for a build that has none there: the case holds the port, so
/// the version on trial waits for it; the case kills the launcher, then gives the port away.
fn second_start_from_outside(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let held = TcpListener::bind(("127.0.0.1", run.port)).map_err(|e| format!("hold the port: {e}"))?;
    let first = run.serve("v2", &[])?;
    // No record says that the launcher started its version. Four seconds, of the ten that the
    // version waits for the port.
    std::thread::sleep(Duration::from_secs(4));
    let _ = run.launchers[first].kill();
    let _ = run.launchers[first].wait();
    drop(held);
    run.wait_serves(V2)?;
    let second = run.serve("v2", &[])?;
    run.exited(second)?;
    let serves = run.serves();
    run.lost(V2)?;
    if serves.as_deref() != Some(V2) || !run.root.version(V2).is_dir() {
        return Err(format!("the version that outlived its launcher serves {serves:?}; {}", run.evidence()));
    }
    Ok(format!("serves {V2}; {}", run.state()))
}

/// A process waits at a hold point until the case lets it go.
struct Hold(PathBuf);

impl Hold {
    fn new(run: &Run, name: &str) -> Hold {
        Hold(run.dir.join(name))
    }

    fn faults<'a>(&'a self, point: &'a str) -> [(&'a str, &'a str); 2] {
        [(HOLD, point), (HOLD_FILE, self.0.to_str().expect("a path of the case"))]
    }

    fn reached(&self, run: &mut Run, point: &str) -> Result<(), String> {
        let mut at = self.0.clone().into_os_string();
        at.push(".at");
        run.wait(&format!("a process waits at {point}"), |_| Path::new(&at).exists())
    }

    fn release(&self) -> Result<(), String> {
        fs::write(&self.0, "go").map_err(|e| format!("let the process go: {e}"))
    }
}

/// The version reports ready in the instant in which a launcher goes back from it. A version
/// outlived its launcher and holds the port; it waits before its ready report. The process that
/// a second launcher starts dies at its start, and that launcher waits after it decided to go
/// back. Then the version reports ready, then the launcher goes on. The version that answers a
/// request after this must be the current one.
fn ready_while_going_back(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let (version, launcher) = (Hold::new(run, "hold-version"), Hold::new(run, "hold-launcher"));
    let first = run.serve("v2", &version.faults("ready-bound"))?;
    version.reached(run, "ready-bound")?;
    let _ = run.launchers[first].kill();
    let _ = run.launchers[first].wait();
    let [hold, file] = launcher.faults("abandon-decided");
    run.serve("v2", &[hold, file, (KILL, "serve-begun")])?;
    launcher.reached(run, "abandon-decided")?;
    version.release()?;
    run.wait("the version that was held serves or ends", |run| run.serves().is_some() || run.port_is_free())?;
    launcher.release()?;
    run.wait("the launcher decides", |run| !run.something_waits())?;
    run.lost(V2)?;
    run.settled(V2, V1, V2)
}

/// The write of `current` is refused. The version serves and the page says why; a start under
/// the same refusal serves the version again; a start without it ends the commit.
fn commit_refused(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    for _ in 0..2 {
        run.serve("v2", &[(FAIL, "write-current")])?;
        run.wait_serves(V2)?;
        run.wait("the page says that the commit failed, or the records changed", |run| run.failure(V2, "commit").is_ok() || !run.waits(V2))?;
        if run.current().as_deref() != Some(V1) || !run.waits(V2) {
            return Err(format!("the refused commit changed the records; {}", run.evidence()));
        }
        run.stop();
    }
    let state = run.settled(V2, V1, V2)?;
    match run.root.failure() {
        Ok(None) => Ok(state),
        failure => Err(format!("the failure record is left after the commit: {failure:?}")),
    }
}

/// The install folder refuses a write that the version needs before it serves (`point`): its
/// ready mark, the record of its session. The version must not serve, and it must say that the
/// folder is the cause. That is no verdict about the version: it stays on trial, and the next
/// start, with the folder as it must be, makes it current.
fn write_refused(run: &mut Run, point: &str) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let launcher = run.serve("v2", &[(FAIL, point)])?;
    run.wait("the launcher ends or decides, or a version serves", |run| run.ended(launcher) || !run.waits(V2) || run.serves().is_some())?;
    if run.served.contains(V2) {
        return Err(format!("version {V2} answered with no record of it; {}", run.evidence()));
    }
    run.on_trial(V2, V1)?;
    run.ended_with(launcher, REFUSED, "cannot write to its install folder")?;
    run.settled(V2, V1, V2)
}

/// A kill while the trial of a 2.0.0 that ends at its start is abandoned.
fn abandon_kill(run: &mut Run, point: &str) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2bad")?;
    let launcher = run.serve("v2bad", &[(KILL, point)])?;
    run.killed(launcher, point)?;
    let state = run.settled(V1, V1, V2)?;
    run.failure(V2, "abandoned")?;
    Ok(state)
}

/// The pending record of a 2.0.0 that ends at its start cannot be removed. The launcher must
/// end and say why, not start the version again and again; the next start ends the work.
fn abandon_refused(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2bad")?;
    let launcher = run.serve("v2bad", &[(FAIL, "remove-next.json")])?;
    run.wait("the launcher ends, or a version serves", |run| run.ended(launcher) || run.serves().is_some())?;
    let said = run.log(launcher);
    if !run.ended(launcher) || said.matches("ends at start").count() != 1 || !said.contains("cannot write to its install folder") {
        return Err(format!("the launcher did not end after one trial with the reason; {}", run.evidence()));
    }
    let state = run.settled(V1, V1, V2)?;
    run.failure(V2, "abandoned")?;
    Ok(state)
}

/// A kill in the cleanup after the commit of 3.0.0, while the tree of 1.0.0 leaves.
fn sweep_kill(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    run.serve("v2", &[])?;
    run.wait_serves(V2)?;
    run.wait("2.0.0 is current", |run| !run.something_waits())?;
    run.stop();
    run.apply(V2, "v3")?;
    let launcher = run.serve("v3", &[(KILL, "sweep-moved")])?;
    run.killed(launcher, "sweep-moved")?;
    run.wait_serves(V3)?;
    run.settled(V3, V2, V3)
}

/// A stop request reaches goofi while the version on trial is not ready yet: the version waits
/// before its ready report. The launcher that got the request must not judge the version: it
/// stays on trial, and the next start makes it current.
fn stop_before_ready(run: &mut Run, stop: Stop) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let hold = Hold::new(run, "hold-version");
    let launcher = run.serve_apart("v2", &hold.faults("ready-bound"), stop)?;
    hold.reached(run, "ready-bound")?;
    os::ask(&run.launchers[launcher], stop)?;
    run.wait("the launcher ends or decides", |run| run.ended(launcher) || !run.waits(V2))?;
    run.on_trial(V2, V1)?;
    run.exited(launcher)?;
    run.settled(V2, V1, V2)
}

/// The stop request comes in the instant in which goofi starts again for an update: the old
/// version ended and the new one is not started yet, so no version takes the request. The
/// launcher must not start one: the user ended goofi. The new version stays on trial.
fn stop_while_restarting(run: &mut Run) -> Result<String, String> {
    run.install()?;
    let hold = Hold::new(run, "hold-launcher");
    let launcher = run.serve_apart("v2", &hold.faults("start-again"), Stop::Interrupt)?;
    run.wait_serves(V1)?;
    let _ = run.http("POST", "/api/update/apply");
    hold.reached(run, "start-again")?;
    os::ask(&run.launchers[launcher], Stop::Interrupt)?;
    hold.release()?;
    run.wait("the launcher ends, or a version serves", |run| run.ended(launcher) || run.serves().is_some())?;
    if !run.ended(launcher) || run.serves().is_some() {
        return Err(format!("goofi started again after the stop request; {}", run.evidence()));
    }
    run.on_trial(V2, V1)?;
    run.settled(V2, V1, V2)
}

/// `goofi --version` is the first start after an update: the version prints and ends with
/// success, before any ready report. That says nothing about whether the version serves.
fn prints_and_ends(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let (code, said) = run.command_line("v2", &["--version"])?;
    if code != 0 || !said.contains("goofi-app") {
        return Err(format!("`goofi --version` ended with {code}; {}", run.evidence()));
    }
    run.on_trial(V2, V1)?;
    run.settled(V2, V1, V2)
}

/// The user stops goofi from the page right after the new version came up: the launcher sees
/// the end of the version before it saw the ready mark. It must end with the version, not start
/// goofi again, and the version that served is the current one.
fn stop_from_the_page(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let hold = Hold::new(run, "hold-launcher");
    let launcher = run.serve("v2", &hold.faults("trial-waits"))?;
    hold.reached(run, "trial-waits")?;
    run.wait_serves(V2)?;
    let _ = run.http("POST", "/api/quit");
    run.wait("the version ends", |run| run.serves().is_none() && run.port_is_free())?;
    hold.release()?;
    run.wait("the launcher ends, or a version serves again", |run| run.ended(launcher) || run.serves().is_some())?;
    if !run.ended(launcher) || run.code(launcher) != Some(0) {
        return Err(format!("the launcher did not end with the version that the user stopped (exit {:?}); {}", run.code(launcher), run.evidence()));
    }
    run.lost(V2)?;
    run.settled(V2, V1, V2)
}

/// Another program holds the port at the first start of the new version. The version must say
/// so and end with the code of a refused start; the launcher must not go back from it.
fn port_taken(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let held = TcpListener::bind(("127.0.0.1", run.port)).map_err(|e| format!("hold the port: {e}"))?;
    let launcher = run.serve("v2", &[(PORT_WAIT_MS, "300")])?;
    run.wait("the launcher ends or decides", |run| run.ended(launcher) || !run.waits(V2))?;
    run.on_trial(V2, V1)?;
    run.ended_with(launcher, REFUSED, "is not free")?;
    drop(held);
    run.settled(V2, V1, V2)
}

/// A goofi serves; an update is staged; the user starts goofi a second time on the same port.
/// The second start cannot serve. It must say that goofi already runs, and decide nothing.
fn second_goofi(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.serve("v2", &[])?;
    run.wait_serves(V1)?;
    run.apply(V1, "v2")?;
    let second = run.serve("v2", &[(PORT_WAIT_MS, "300")])?;
    run.wait("the second launcher ends or decides", |run| run.ended(second) || !run.waits(V2))?;
    run.on_trial(V2, V1)?;
    run.ended_with(second, REFUSED, "already runs there")?;
    if run.serves().as_deref() != Some(V1) {
        return Err(format!("the first goofi does not serve any more; {}", run.evidence()));
    }
    run.settled(V2, V1, V2)
}

/// A 2.0.0 that never becomes ready, and takes the launcher with it at each start (the kill
/// stands for a machine that goes down). No launcher lives to judge it, so no start decides
/// anything, three times. `goofi update cancel` is the way out, and a trial start says so.
fn cancel_after_dead_starts(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2bad")?;
    let mut said = String::new();
    for _ in 0..3 {
        let launcher = run.serve("v2bad", &[(KILL, "trial-spawned")])?;
        run.killed(launcher, "trial-spawned")?;
        run.exited(launcher)?;
        said = run.log(launcher);
    }
    run.on_trial(V2, V1)?;
    let (code, answer) = run.command_line("v2bad", &["update", "cancel"])?;
    if code != 0 || run.something_waits() || run.root.version(V2).exists() {
        return Err(format!("`goofi update cancel` ended with {code} and said `{answer}`; {}", run.evidence()));
    }
    let (code, answer) = run.command_line("v2bad", &["update", "cancel"])?;
    if code == 0 || !answer.contains("nothing_waits") {
        return Err(format!("a second `goofi update cancel` ended with {code} and said `{answer}`; {}", run.evidence()));
    }
    let state = run.settled(V1, V1, V2)?;
    run.failure(V2, "cancelled")?;
    match said.contains("goofi update cancel") {
        true => Ok(state),
        false => Err(format!("a trial start does not name `goofi update cancel`: `{said}`")),
    }
}

/// The user cancels while a process of the version still runs: it outlived its launcher and
/// waits before its ready report. When it goes on, it must not serve: its version is forgotten.
fn cancel_under_a_version(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let hold = Hold::new(run, "hold-version");
    let first = run.serve("v2", &hold.faults("ready-bound"))?;
    hold.reached(run, "ready-bound")?;
    let _ = run.launchers[first].kill();
    let _ = run.launchers[first].wait();
    let (code, answer) = run.command_line("v2", &["update", "cancel"])?;
    if code != 0 || run.something_waits() {
        return Err(format!("`goofi update cancel` ended with {code} and said `{answer}`; {}", run.evidence()));
    }
    hold.release()?;
    run.wait("the version that was held serves or ends", |run| run.serves().is_some() || run.port_is_free())?;
    if run.served.contains(V2) {
        return Err(format!("LOST: version {V2} serves after the user cancelled it; {}", run.evidence()));
    }
    let state = run.settled(V1, V1, V2)?;
    run.failure(V2, "cancelled")?;
    Ok(state)
}

/// The page stages an update and the user cancels it there, before any restart.
fn cancel_from_the_page(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.serve("v2", &[])?;
    run.wait_serves(V1)?;
    let staged = run.json("POST", "/api/update/download");
    if staged["ok"] != Value::Bool(true) {
        return Err(format!("the page did not stage the update: {staged}; {}", run.evidence()));
    }
    run.on_trial(V2, V1)?;
    let answer = run.json("POST", "/api/update/cancel");
    if answer["ok"] != Value::Bool(true) || answer["version"] != V2 || run.something_waits() {
        return Err(format!("the page did not cancel the update: {answer}; {}", run.evidence()));
    }
    run.failure(V2, "cancelled")?;
    run.settled(V1, V1, V2)
}

/// How a record cannot be read.
#[derive(Clone, Copy, PartialEq)]
enum Unread {
    /// The system refuses the read: a directory has the name of the file.
    Refused,
    /// The file holds zeros, as a file that was not flushed can after a power loss.
    Damaged,
}

/// The record `file` cannot be read at a start. goofi must not start from it as from an absent
/// record: it ends, names the file, and removes nothing. With the record readable again, or
/// repaired by the action that the message names, the next start goes on.
fn unreadable_record(run: &mut Run, file: &str, how: Unread) -> Result<String, String> {
    run.install()?;
    let staged = file == "next.json";
    if staged {
        run.apply(V1, "v2")?;
    }
    let (path, kept) = (run.root.dir().join(file), run.dir.join("kept"));
    let io = |e: std::io::Error| format!("make {file} unreadable: {e}");
    match how {
        Unread::Refused => fs::rename(&path, &kept).and_then(|()| fs::create_dir(&path)).map_err(io)?,
        Unread::Damaged => fs::write(&path, [0u8; 64]).map_err(io)?,
    }
    let trees = run.trees();
    let launcher = run.serve("v2", &[])?;
    run.wait("the launcher ends, or a version serves", |run| run.ended(launcher) || run.serves().is_some())?;
    if let Some(version) = run.serves() {
        return Err(format!("goofi serves {version} from a record that it could not read; {}", run.evidence()));
    }
    let said = run.log(launcher);
    let named = said.contains(&*path.to_string_lossy()) && said.contains(if how == Unread::Refused { "cannot read" } else { "is damaged" });
    if run.code(launcher) == Some(0) || !named || run.trees() != trees {
        return Err(format!("goofi must end, name {file} and remove nothing (trees before: {}); {}", trees.join(","), run.evidence()));
    }
    match (how, staged) {
        (Unread::Refused, _) => fs::remove_dir(&path).and_then(|()| fs::rename(&kept, &path)).map_err(|e| format!("give {file} back: {e}"))?,
        // The messages name these two repairs.
        (Unread::Damaged, true) => {
            let (code, answer) = run.command_line("v2", &["update", "cancel"])?;
            if code != 0 || !said.contains("goofi update cancel") {
                return Err(format!("`goofi update cancel` ended with {code} and said `{answer}`; {}", run.evidence()));
            }
        }
        (Unread::Damaged, false) => {
            let (code, answer) = run.command_line("v2", &["--adopt", V1])?;
            if code != 0 || !said.contains("Install goofi again") {
                return Err(format!("`goofi --adopt` ended with {code} and said `{answer}`; {}", run.evidence()));
            }
        }
    }
    match (how, staged) {
        (Unread::Refused, true) => run.settled(V2, V1, V2),
        _ => run.settled(V1, V1, V2),
    }
}

/// The ready mark cannot be read when the trial's time is over, and the version serves. The
/// launcher does not know that the version is silent: it must not stop it and must not go back.
fn mark_unreadable(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let hold = Hold::new(run, "hold-launcher");
    let [point, file] = hold.faults("trial-waits");
    let launcher = run.serve("v2", &[point, file, (TRIAL_SECONDS, "2")])?;
    hold.reached(run, "trial-waits")?;
    run.wait_serves(V2)?;
    let (mark, kept) = (run.root.dir().join("ready"), run.dir.join("kept"));
    fs::rename(&mark, &kept).and_then(|()| fs::create_dir(&mark)).map_err(|e| format!("make the mark unreadable: {e}"))?;
    hold.release()?;
    run.wait("the launcher passes its deadline", |run| run.log(launcher).contains("does not know whether") || run.ended(launcher) || !run.waits(V2))?;
    if !run.log(launcher).contains("does not know whether") || run.serves().as_deref() != Some(V2) {
        return Err(format!("LOST: the launcher judged a version whose mark it could not read; {}", run.evidence()));
    }
    run.on_trial(V2, V1)?;
    fs::remove_dir(&mark).and_then(|()| fs::rename(&kept, &mark)).map_err(|e| format!("give the mark back: {e}"))?;
    run.settled(V2, V1, V2)
}

/// The events of a trace file, in the order in which they were written, with their times in
/// microseconds.
fn events(trace: &Path) -> Vec<(u128, String)> {
    let text = fs::read_to_string(trace).unwrap_or_default();
    text.lines().filter_map(|line| {
        let mut words = line.splitn(3, ' ');
        let at = words.next()?.parse().ok()?;
        Some((at, words.nth(1)?.to_string()))
    }).collect()
}

/// `wanted` is in `events`, in this order. Answers the first event that is not.
fn in_order(events: &[(u128, String)], wanted: &[&str]) -> Result<(), String> {
    let mut rest = events.iter();
    for name in wanted {
        if !rest.any(|(_, event)| event == name) {
            let all: Vec<&str> = events.iter().map(|(_, event)| event.as_str()).collect();
            return Err(format!("`{name}` is not in its place in the order {wanted:?}; the trace: {}", all.join(", ")));
        }
    }
    Ok(())
}

/// One update with a trace of every flush, every durable rename and every removal.
fn traced(run: &mut Run, release: &str) -> Result<Vec<(u128, String)>, String> {
    run.install()?;
    let trace = run.dir.join("trace");
    run.apply_with(V1, release, &[(TRACE, trace.as_os_str())])?;
    run.serve(release, &[(TRACE, trace.to_str().expect("a path of the case"))])?;
    run.wait_serves(V2)?;
    run.wait("2.0.0 is current", |run| !run.something_waits())?;
    Ok(events(&trace))
}

/// The order in which an update reaches the disk. This reads the calls, not the disk: it shows
/// that each step is flushed before the step that relies on it, not that a flush holds.
fn flush_order(run: &mut Run) -> Result<String, String> {
    let events = traced(run, "v2")?;
    // The tree is whole on the disk before it has its name; it has its name before the record
    // that names it is written.
    in_order(&events, &["apply-begin", "flush-file asset.txt", "durable 2.0.0", "flush next.json", "durable next.json", "apply-end"])?;
    // The mark is on the disk before the version answers.
    in_order(&events, &["flush ready", "durable ready", "serves"])?;
    // `previous` before `current`, `current` before the removal of the mark and of the pending
    // record: every prefix of this is a state that the next start ends.
    in_order(&events, &["durable ready", "commit-begin", "flush previous", "durable previous", "flush current", "durable current", "remove ready", "remove next.json", "commit-end"])?;
    run.settled(V2, V1, V2)
}

type Body = Box<dyn Fn(&mut Run) -> Result<String, String>>;

/// What a case does against the build of the protocol before round 12.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Base {
    /// It needs a hook that the build does not have: it does not run there.
    No,
    /// It shows a defect of that build: it must fail there.
    Fails,
    /// That build holds the case on this system, for the reason given: the row is printed.
    Holds(&'static str),
}

/// One row of the matrix.
pub struct Case {
    pub group: &'static str,
    pub name: String,
    /// The defect that is on. The case must then fail.
    pub breaks: Option<&'static str>,
    pub base: Base,
    /// The stop request that the case gives: the machine must have the means for it.
    pub needs: Option<Stop>,
    body: Body,
}

/// Every case, in the order of an update: apply and staging, trial, commit, cleanup, the
/// refused writes, the stop requests, the refused starts, the cancel, the unreadable records
/// and the flush order. A case runs with no defect and then with each defect of `breaks`: those
/// BROKEN rows must fail.
pub fn cases() -> Vec<Case> {
    let mut all: Vec<Case> = Vec::new();
    let mut add = |group: &'static str, name: &str, base: Base, breaks: &[&'static str], body: fn(&mut Run) -> Result<String, String>| {
        for breaks in [None].into_iter().chain(breaks.iter().copied().map(Some)) {
            // The one request that a machine with no desktop may have no means for.
            let needs = name.starts_with("the close of the terminal").then_some(Stop::Close);
            all.push(Case { group, name: name.to_string(), breaks, base: if breaks.is_none() { base } else { Base::No }, needs, body: Box::new(body) });
        }
    };
    add("apply", "kill the version at download-mid", Base::No, &[], |run| apply_kill(run, "download-mid", false));
    add("apply", "kill the version at download-done", Base::No, &["early-pending"], |run| apply_kill(run, "download-done", false));
    add("staging", "kill the version at unpack-mid", Base::No, &[], |run| apply_kill(run, "unpack-mid", false));
    add("staging", "kill the version at unpack-mid, apply again with no start between", Base::No, &["inplace"], |run| apply_twice(run, "unpack-mid"));
    add("staging", "kill the version at staged", Base::No, &[], |run| apply_kill(run, "staged", false));
    add("staging", "kill the version at renamed", Base::No, &[], |run| apply_kill(run, "renamed", false));
    add("apply", "kill the version at part-next.json", Base::No, &["inplace"], |run| apply_kill(run, "part-next.json", false));
    add("apply", "kill the version at pending-written", Base::No, &[], |run| apply_kill(run, "pending-written", true));
    add("trial", "kill the launcher at trial-begun", Base::No, &[], |run| trial_kill(run, "trial-begun", None, V2));
    add("trial", "kill the launcher at trial-begun, twice", Base::No, &["count-starts"], killed_twice);
    add("trial", "kill the launcher at trial-spawned", Base::No, &[], |run| trial_kill(run, "trial-spawned", Some(V2), V2));
    add("trial", "kill the launcher at trial-spawned, start a second one on the port", Base::No, &["private-ready"], second_start);
    add("trial", "kill the version at part-ready", Base::No, &[], |run| trial_kill(run, "part-ready", Some(V1), V1));
    add("trial", "kill the version at ready-written", Base::No, &[], |run| trial_kill(run, "ready-written", None, V2));
    add("commit", "kill the launcher at ready-seen", Base::No, &[], |run| trial_kill(run, "ready-seen", Some(V2), V2));
    add("commit", "kill the launcher at part-previous", Base::No, &[], |run| trial_kill(run, "part-previous", Some(V2), V2));
    add("commit", "kill the launcher at commit-previous", Base::No, &["pending-first"], |run| trial_kill(run, "commit-previous", Some(V2), V2));
    add("commit", "kill the launcher at part-current", Base::No, &[], |run| trial_kill(run, "part-current", Some(V2), V2));
    add("commit", "kill the launcher at commit-current", Base::No, &[], |run| trial_kill(run, "commit-current", Some(V2), V2));
    add("commit", "kill the launcher at commit-logged", Base::No, &[], |run| trial_kill(run, "commit-logged", Some(V2), V2));
    add("commit", "refuse the write of current", Base::No, &["commit-unchecked"], commit_refused);
    add("trial", "the version reports ready while the launcher goes back", Base::No, &["one-read"], ready_while_going_back);
    add("cleanup", "kill the launcher at part-update-error.json", Base::No, &[], |run| abandon_kill(run, "part-update-error.json"));
    add("cleanup", "kill the launcher at abandon-decided", Base::No, &[], |run| abandon_kill(run, "abandon-decided"));
    add("cleanup", "kill the launcher at abandon-noted", Base::No, &["reason-last"], |run| abandon_kill(run, "abandon-noted"));
    add("cleanup", "kill the launcher at abandon-moved", Base::No, &[], |run| abandon_kill(run, "abandon-moved"));
    add("cleanup", "refuse the removal of the pending record", Base::No, &["abandon-unchecked"], abandon_refused);
    add("cleanup", "kill the launcher at sweep-moved", Base::No, &["gc-inuse"], sweep_kill);
    // A stop request before ready. A launcher of the build before takes no stop request: where
    // the system's own answer ends it, it cannot judge, and the case holds there by that.
    let plain = |stop: Stop| if stop.ends_a_plain_launcher() { Base::Holds("the request ends the launcher of that build with its version") } else { Base::Fails };
    add("stop", "the interrupt key before the version is ready", plain(Stop::Interrupt), &["judge-stopped"], |run| stop_before_ready(run, Stop::Interrupt));
    add("stop", "the quit key before the version is ready", plain(Stop::Quit), &["judge-stopped"], |run| stop_before_ready(run, Stop::Quit));
    add("stop", "the close of the terminal before the version is ready", plain(Stop::Close), &["judge-stopped"], |run| stop_before_ready(run, Stop::Close));
    add("stop", "the interrupt key while goofi starts again for the update", Base::No, &["start-stopped"], stop_while_restarting);
    add("stop", "`goofi --version` is the first start after the update", Base::Fails, &["judge-stopped"], prints_and_ends);
    add("stop", "a stop from the page before the launcher saw the ready mark", Base::No, &["judge-stopped"], stop_from_the_page);
    // A start that the environment refuses.
    add("refused", "another program holds the port", Base::Fails, &["refusal-is-verdict"], port_taken);
    add("refused", "a second goofi on the port of one that serves", Base::Fails, &["refusal-is-verdict"], second_goofi);
    add("refused", "refuse the write of the ready mark", Base::Fails, &["refusal-is-verdict", "serve-unmarked"], |run| write_refused(run, "write-ready"));
    add("refused", "refuse the write of the session record", Base::No, &["refusal-is-verdict", "serve-unmarked"], |run| write_refused(run, "write-session"));
    // A version that never becomes ready and takes the launcher with it.
    add("cancel", "three starts that die with the launcher, then `goofi update cancel`", Base::Fails, &["no-cancel"], cancel_after_dead_starts);
    add("cancel", "cancel while a process of the version waits before its ready report", Base::No, &["serve-forgotten"], cancel_under_a_version);
    add("cancel", "cancel from the page before the restart", Base::No, &[], cancel_from_the_page);
    // A record that cannot be read.
    add("record", "the system refuses the read of current", Base::Fails, &["absent-unreadable"], |run| unreadable_record(run, "current", Unread::Refused));
    add("record", "the system refuses the read of next.json", Base::Fails, &["absent-unreadable"], |run| unreadable_record(run, "next.json", Unread::Refused));
    add("record", "current is damaged, the installer repairs it", Base::Fails, &["absent-unreadable"], |run| unreadable_record(run, "current", Unread::Damaged));
    add("record", "next.json is damaged, `goofi update cancel` removes it", Base::Fails, &["absent-unreadable"], |run| unreadable_record(run, "next.json", Unread::Damaged));
    add("record", "the ready mark cannot be read when the time of the trial is over", Base::No, &["absent-unreadable"], mark_unreadable);
    // Durability: the order of the calls.
    add("durable", "the order of the flushes of an update", Base::No, &["lazy-rename", "no-sync"], flush_order);
    all
}

/// The case for a build that has no kill point after the start of the version.
pub fn outside_case() -> Case {
    Case { group: "trial", name: "kill the launcher from outside after it started the version, start a second one on the port".into(), breaks: None, base: Base::No, needs: None, body: Box::new(second_start_from_outside) }
}

/// How one row must end.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Must {
    /// Hold in every run.
    Hold,
    /// Fail in every run: a BROKEN row, or a row against a build with the defect.
    Fail,
    /// Nothing: the row is printed for the record.
    Tell,
}

/// Run `case` `runs` times. Answers whether it did what it `must`, and the lines to print. A
/// case whose stop request this machine cannot give does not run: its line says why.
pub fn run(world: &World, case: &Case, runs: u32, must: Must) -> (bool, Vec<String>) {
    let label = format!("{}{}: {}", case.group, case.breaks.map(|b| format!(" BROKEN({b})")).unwrap_or_default(), case.name);
    if let Some(Err(why)) = case.needs.map(os::can) {
        return (true, vec![format!("[matrix] {label}: NOT RUN: {why}")]);
    }
    let begun = Instant::now();
    let results: Vec<Result<String, String>> = (0..runs).map(|_| Run::new(world, case.breaks).and_then(|mut run| (case.body)(&mut run))).collect();
    let took = begun.elapsed().as_secs();
    let good = results.iter().filter(|r| r.is_ok()).count() as u32;
    let mut lines = Vec::new();
    let ok = match must {
        Must::Hold => {
            lines.push(format!("[matrix] {label}: held {good} of {runs} ({took} s)"));
            good == runs
        }
        Must::Fail => {
            lines.push(format!("[matrix] {label}: failed {} of {runs} ({took} s)", runs - good));
            good == 0
        }
        Must::Tell => {
            lines.push(format!("[matrix] {label}: observed, held {good} of {runs} ({took} s)"));
            true
        }
    };
    let mut seen = BTreeSet::new();
    for result in &results {
        let text = match result {
            Ok(state) => format!("    held: {state}"),
            Err(why) => format!("    failed: {why}"),
        };
        // Process ids and times differ from run to run: one line for each kind of result.
        let kind: String = text.chars().filter(|c| !c.is_ascii_digit()).collect();
        if seen.insert(kind) {
            lines.push(text);
        }
    }
    (ok, lines)
}

/// What the flushes of an update cost: the time of `apply` and of the commit of a version of
/// `BIG_FILES` files, `runs` times, as it is, with a rename that is not written through, and
/// with no flush at all. Answers the lines to print.
pub fn cost(world: &World, runs: u32) -> Result<Vec<String>, String> {
    let span = |events: &[(u128, String)], from: &str, to: &str| -> Result<u128, String> {
        let at = |name: &str| events.iter().find(|(_, event)| event == name).map(|(at, _)| *at).ok_or_else(|| format!("the trace has no `{name}`"));
        Ok(at(to)?.saturating_sub(at(from)?))
    };
    let mut lines = Vec::new();
    for (name, breaks) in [("as it is: every file, every tree and every record flushed, every rename durable", None), ("BROKEN(lazy-rename): files flushed, renames not written through", Some("lazy-rename")), ("BROKEN(no-sync): nothing flushed", Some("no-sync"))] {
        let (mut applies, mut commits, mut flushes) = (Vec::new(), Vec::new(), 0);
        for _ in 0..runs {
            let mut run = Run::new(world, breaks)?;
            let events = traced(&mut run, "v2big")?;
            applies.push(span(&events, "apply-begin", "apply-end")?);
            commits.push(span(&events, "commit-begin", "commit-end")?);
            flushes = events.iter().filter(|(_, event)| event.starts_with("flush") || event.starts_with("durable")).count();
        }
        let ms = |micros: Option<&u128>| micros.copied().unwrap_or(0) as f64 / 1000.0;
        let range = |times: &[u128]| format!("{:.1} to {:.1} ms", ms(times.iter().min()), ms(times.iter().max()));
        lines.push(format!("[cost] {name}: apply {}, commit {} ({runs} runs, {flushes} flushes and durable renames in one update of {BIG_FILES} files)", range(&applies), range(&commits)));
    }
    Ok(lines)
}
