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
//! case can see the loss.

use std::collections::BTreeSet;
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
use goofi_update::Root;
use serde_json::Value;

/// How long a case waits for a state before it fails.
const WAIT: Duration = Duration::from_secs(60);
const KILL: &str = "GOOFI_UPDATE_KILL_AT";
const FAIL: &str = "GOOFI_UPDATE_FAIL_AT";
const BREAK: &str = "GOOFI_UPDATE_BREAK";
const HOLD: &str = "GOOFI_UPDATE_HOLD_AT";
const HOLD_FILE: &str = "GOOFI_UPDATE_HOLD_FILE";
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
    /// A case can end while a version waits for its port: that process has no record yet, so
    /// the case cannot name it. The port of an ended case stays held, so that process never
    /// serves: it ends when its wait ends. This waits that long, then gives the ports away.
    fn drop(&mut self) {
        let last = self.plugs.lock().ok().and_then(|plugs| plugs.1);
        if let Some(left) = last.and_then(|at| (at + PORT_WAIT + Duration::from_secs(1)).checked_duration_since(Instant::now())) {
            std::thread::sleep(left);
        }
    }
}

fn file_url(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    format!("file://{}{text}", if text.starts_with('/') { "" } else { "/" })
}

fn kill_pid(pid: u32) {
    let pid = pid.to_string();
    // The one step that differs by OS: there is no portable call that ends another process.
    let _ = if cfg!(windows) { Command::new("taskkill").args(["/F", "/PID", &pid]).output() } else { Command::new("kill").args(["-9", &pid]).output() };
}

impl World {
    /// Make the releases under `dir` with the release key `key`: `v1`, `v2`, `v3`, and `v2bad`,
    /// a 2.0.0 that ends at its start.
    pub fn new(dir: &Path, bins: &Bins, key: &Path) -> Result<World, String> {
        let _ = fs::remove_dir_all(dir);
        fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        let dir = fs::canonicalize(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        // Windows: the long form `\\?\C:\x` is no path for a `file://` URL.
        let dir = PathBuf::from(dir.to_string_lossy().trim_start_matches(r"\\?\"));
        let world = World { dir, bins: bins.clone(), cases: AtomicU32::new(0), plugs: Mutex::new((Vec::new(), None)) };
        for (name, version, behaviour) in [("v1", V1, None), ("v2", V2, None), ("v3", V3, None), ("v2bad", V2, Some(r#"{"exit_at_start": 3}"#))] {
            let tree = world.dir.join(format!("tree-{name}"));
            let io = |e: std::io::Error| format!("make the tree of {name}: {e}");
            fs::create_dir_all(&tree).map_err(io)?;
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
        command.env(ROOT_ENV, self.root.dir()).env(URL_ENV, self.world.url(release)).stdin(Stdio::null());
        for name in [KILL, FAIL, BREAK, HOLD, HOLD_FILE, "GOOFI_UPDATE_SLOW_AT", "GOOFI_UPDATE_READY_OWNER", "GOOFI_TRIAL_SECONDS"] {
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
        let done = self.command(&self.root.version(running).join(exe(PROGRAM)), release).args(["update", "apply"]).output().map_err(|e| format!("start version {running}: {e}"))?;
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
        let number = self.launchers.len();
        let log = File::create(self.log_path(number)).map_err(|e| format!("create the log: {e}"))?;
        let mut command = self.command(&self.world.bins.launcher, release);
        command.args(["--port", &self.port.to_string()]).envs(faults.iter().copied());
        command.stdout(log.try_clone().map_err(|e| format!("the log: {e}"))?).stderr(log);
        self.launchers.push(command.spawn().map_err(|e| format!("start the launcher: {e}"))?);
        Ok(number)
    }

    fn http(&self, method: &str, path: &str) -> Option<String> {
        let mut stream = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], self.port)), Duration::from_millis(500)).ok()?;
        stream.set_read_timeout(Some(WAIT)).ok()?;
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
        self.wait(&format!("launcher {launcher} ends"), |run| !matches!(run.launchers[launcher].try_wait(), Ok(None)))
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
        let deadline = Instant::now() + WAIT;
        while Instant::now() < deadline {
            let sessions = self.root.sessions();
            if let (true, Ok(port)) = (sessions.is_empty(), TcpListener::bind(("127.0.0.1", self.port))) {
                return Some(port);
            }
            sessions.iter().for_each(|s| kill_pid(s.pid));
            std::thread::sleep(Duration::from_millis(20));
        }
        None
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
        if self.root.current().as_deref() != Some(want) {
            wrong.push(format!("`current` is not {want}"));
        }
        if !program(want) {
            wrong.push(format!("the tree of the current version {want} is missing"));
        }
        if want != old && (self.root.previous().as_deref() != Some(old) || !program(old)) {
            wrong.push(format!("the version before, {old}, is not kept"));
        }
        if self.root.pending().is_some() {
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
        match self.served.contains(new) && self.root.current().as_deref() != Some(new) {
            true => Err(format!("LOST: version {new} served, and it is not the current version; {}", self.evidence())),
            false => Ok(()),
        }
    }

    /// Stop everything, start goofi again with no fault, and hold the rule: `want` serves, it is
    /// the current version over `old`, its trees are whole and nothing waits. Answers the state.
    fn settled(&mut self, want: &str, old: &str, new: &str) -> Result<String, String> {
        self.stop();
        self.serve("v2", &[])?;
        let deadline = Instant::now() + WAIT;
        loop {
            let serves = self.serves();
            let wrong = self.wrong(want, old);
            if serves.as_deref() == Some(want) && wrong.is_empty() {
                break;
            }
            // Another version serves and nothing waits: this root does not change any more.
            let other = serves.as_deref().is_some_and(|v| v != want) && self.root.pending().is_none();
            if other || Instant::now() > deadline {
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
    let answer = run.json("POST", "/api/update/apply");
    if answer["ok"] != Value::Bool(true) {
        return Err(format!("the click after the kill did not update: {answer}; {}", run.evidence()));
    }
    run.wait_serves(V2)?;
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
    let second = run.serve("v2", &[])?;
    // The second launcher cannot have the port: it ends when its version gives up.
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
/// a second launcher starts cannot have the port and ends, and that launcher waits after it
/// decided to go back. Then the version reports ready, then the launcher goes on. The version
/// that answers a request after this must be the current one.
fn ready_while_going_back(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let (version, launcher) = (Hold::new(run, "hold-version"), Hold::new(run, "hold-launcher"));
    let first = run.serve("v2", &version.faults("ready-bound"))?;
    version.reached(run, "ready-bound")?;
    let _ = run.launchers[first].kill();
    let _ = run.launchers[first].wait();
    run.serve("v2", &launcher.faults("abandon-decided"))?;
    launcher.reached(run, "abandon-decided")?;
    version.release()?;
    let port = run.port;
    run.wait("the version that was held serves or ends", |run| run.serves().is_some() || TcpListener::bind(("127.0.0.1", port)).is_ok())?;
    launcher.release()?;
    run.wait("the launcher decides", |run| run.root.pending().is_none())?;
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
        run.wait("the page says that the commit failed", |run| run.failure(V2, "commit").is_ok())?;
        if run.root.current().as_deref() != Some(V1) || run.root.pending().is_none() {
            return Err(format!("the refused commit changed the records; {}", run.evidence()));
        }
        run.stop();
    }
    let state = run.settled(V2, V1, V2)?;
    match run.root.failure() {
        Some(failure) => Err(format!("the failure record is left after the commit: {failure:?}")),
        None => Ok(state),
    }
}

/// The version cannot write its ready mark: it must not serve, and goofi goes back.
fn mark_refused(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    run.serve("v2", &[(FAIL, "write-ready")])?;
    run.wait_serves(V1)?;
    run.failure(V2, "abandoned")?;
    if run.served.contains(V2) {
        return Err(format!("version {V2} answered without a ready mark; {}", run.evidence()));
    }
    run.settled(V1, V1, V2)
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
    run.exited(launcher)?;
    let said = run.log(launcher);
    if said.matches("ends at start").count() != 1 || !said.contains("cannot write to its install folder") {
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
    run.wait("2.0.0 is current", |run| run.root.pending().is_none())?;
    run.stop();
    run.apply(V2, "v3")?;
    let launcher = run.serve("v3", &[(KILL, "sweep-moved")])?;
    run.killed(launcher, "sweep-moved")?;
    run.wait_serves(V3)?;
    run.settled(V3, V2, V3)
}

type Body = Box<dyn Fn(&mut Run) -> Result<String, String>>;

/// One row of the matrix.
pub struct Case {
    pub group: &'static str,
    pub name: String,
    /// The defect that is on. The case must then fail.
    pub breaks: Option<&'static str>,
    body: Body,
}

fn case(group: &'static str, name: &str, breaks: Option<&'static str>, body: impl Fn(&mut Run) -> Result<String, String> + 'static) -> Case {
    Case { group, name: name.to_string(), breaks, body: Box::new(body) }
}

/// Every case, in the order of an update: apply and staging, trial, commit, cleanup, and the
/// refused writes. The BROKEN cases follow the case that they prove.
pub fn cases() -> Vec<Case> {
    let mut all = Vec::new();
    for (point, lands) in [("download-mid", false), ("download-done", false), ("unpack-mid", false), ("staged", false), ("renamed", false), ("part-next.json", false), ("pending-written", true)] {
        all.push(case(if point.contains("pack") || point == "staged" || point == "renamed" { "staging" } else { "apply" }, &format!("kill the version at {point}"), None, move |run| apply_kill(run, point, lands)));
    }
    all.push(case("trial", "kill the launcher at trial-begun", None, |run| trial_kill(run, "trial-begun", None, V2)));
    all.push(case("trial", "kill the launcher at trial-begun, twice", None, killed_twice));
    all.push(case("trial", "kill the launcher at trial-begun, twice", Some("count-starts"), killed_twice));
    all.push(case("trial", "kill the launcher at trial-spawned", None, |run| trial_kill(run, "trial-spawned", Some(V2), V2)));
    all.push(case("trial", "kill the launcher at trial-spawned, start a second one on the port", None, second_start));
    all.push(case("trial", "kill the launcher at trial-spawned, start a second one on the port", Some("private-ready"), second_start));
    all.push(case("trial", "kill the version at part-ready", None, |run| trial_kill(run, "part-ready", Some(V1), V1)));
    all.push(case("trial", "kill the version at ready-written", None, |run| trial_kill(run, "ready-written", None, V2)));
    for point in ["ready-seen", "part-previous", "commit-previous", "part-current", "commit-current", "commit-logged"] {
        all.push(case("commit", &format!("kill the launcher at {point}"), None, move |run| trial_kill(run, point, Some(V2), V2)));
    }
    all.push(case("commit", "refuse the write of current", None, commit_refused));
    all.push(case("trial", "refuse the write of the ready mark", None, mark_refused));
    all.push(case("trial", "the version reports ready while the launcher goes back", None, ready_while_going_back));
    all.push(case("trial", "the version reports ready while the launcher goes back", Some("one-read"), ready_while_going_back));
    for point in ["part-update-error.json", "abandon-decided", "abandon-noted", "abandon-moved"] {
        all.push(case("cleanup", &format!("kill the launcher at {point}"), None, move |run| abandon_kill(run, point)));
    }
    all.push(case("cleanup", "refuse the removal of the pending record", None, abandon_refused));
    all.push(case("cleanup", "kill the launcher at sweep-moved", None, sweep_kill));
    all
}

/// The case for a build that has no kill point after the start of the version.
pub fn outside_case() -> Case {
    case("trial", "kill the launcher from outside after it started the version, start a second one on the port", None, second_start_from_outside)
}

/// Run `case` `runs` times. Answers whether it did what it must (a BROKEN case: fail every
/// time), and the lines to print.
pub fn run(world: &World, case: &Case, runs: u32) -> (bool, Vec<String>) {
    let label = format!("{}{}: {}", case.group, case.breaks.map(|b| format!(" BROKEN({b})")).unwrap_or_default(), case.name);
    let begun = Instant::now();
    let results: Vec<Result<String, String>> = (0..runs).map(|_| Run::new(world, case.breaks).and_then(|mut run| (case.body)(&mut run))).collect();
    let took = begun.elapsed().as_secs();
    let good = results.iter().filter(|r| r.is_ok()).count() as u32;
    let mut lines = Vec::new();
    let ok = match case.breaks {
        None => {
            lines.push(format!("[matrix] {label}: held {good} of {runs} ({took} s)"));
            good == runs
        }
        Some(_) => {
            lines.push(format!("[matrix] {label}: failed {} of {runs} ({took} s)", runs - good));
            good == 0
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
