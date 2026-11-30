//! The test harness — one live goofi, driven through [`Goofi::call`], the entry `/control` and
//! `/mcp` are transports over. Observation is [`Goofi::call`], [`Events`] and [`OutputProbe`].

use std::sync::Arc;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use goofi_bridge::AppState;
use serde_json::{json, Value};

pub use goofi_graph::Uid;

pub mod fixtures;
mod probe;
pub use probe::OutputProbe;
pub use serde_json::json as j;

/// The number the variable `name` holds now, NaN where it holds none.
pub fn number(g: &Goofi, name: &str) -> f64 {
    g.variable(name).as_f64().unwrap_or(f64::NAN)
}

/// How long [`Goofi::until`] waits before it calls a condition unmet. Only a FAILING assertion
/// pays it, so the number clears the slowest machine that runs the suite: a four-core CI runner
/// compiling a shader on lavapipe beside three other situations.
pub const WAIT: Duration = Duration::from_secs(180);
/// How long [`Goofi::stays`] watches a negative.
const SETTLE: Duration = Duration::from_millis(250);
/// A situation blocked under a lock never reaches its deadline; this long past its last wait, the
/// process aborts, naming what still ran, rather than holding a CI runner to its hour.
const STUCK: Duration = Duration::from_secs(600);

/// Every live owner by a token of its own, the test thread that booted it and its last wait.
static RUNNING: goofi_supervisor::sync::Mutex<Vec<(u64, String, Instant)>> = goofi_supervisor::sync::Mutex::new(Vec::new());

fn watchdog() {
    static ONE: std::sync::Once = std::sync::Once::new();
    ONE.call_once(|| {
        std::thread::Builder::new()
            .name("goofi-tests-watchdog".into())
            .spawn(|| loop {
                std::thread::sleep(Duration::from_secs(10));
                let live: Vec<String> = RUNNING
                    .lock()
                    .iter()
                    .map(|(_, name, since)| format!("{name} ({}s)", since.elapsed().as_secs()))
                    .collect();
                let stuck = RUNNING
                    .lock()
                    .iter()
                    .any(|(_, _, since)| since.elapsed() > STUCK);
                if stuck {
                    // The raw handle: libtest's capture, inherited from the test thread that
                    // spawned this one, would swallow `eprintln!` along with the process.
                    use std::io::Write;
                    let _ = writeln!(std::io::stderr(), "goofi-tests: a situation is stuck past {STUCK:?}; aborting with these live: {}", live.join(", "));
                    std::process::abort();
                }
            })
            .expect("the watchdog thread");
    });
}

/// A sign of life from this thread: a situation that keeps entering bounded waits is not stuck.
fn progressed() {
    let me = thread_name();
    for entry in RUNNING.lock().iter_mut().filter(|e| e.1 == me) {
        entry.2 = Instant::now();
    }
}

/// A bounded wait, which marks progress.
fn timed<F: std::future::Future>(bound: Duration, f: F) -> tokio::time::Timeout<F> {
    progressed();
    tokio::time::timeout(bound, f)
}

/// How many test threads may hold a live instance at once.
const LIVE: usize = 8;

struct Gate {
    holders: goofi_supervisor::sync::Mutex<Vec<(std::thread::ThreadId, usize)>>,
    freed: goofi_supervisor::sync::Condvar,
}

impl Gate {
    fn enter(&self) {
        let me = std::thread::current().id();
        let mut holders = self.holders.lock();
        if let Some(h) = holders.iter_mut().find(|(t, _)| *t == me) {
            h.1 += 1;
            return;
        }
        holders = self.freed.wait_while(holders, |holders| holders.len() >= LIVE);
        holders.push((me, 1));
    }

    fn leave(&self) {
        let me = std::thread::current().id();
        let mut holders = self.holders.lock();
        if let Some(i) = holders.iter().position(|(t, _)| *t == me) {
            holders[i].1 -= 1;
            if holders[i].1 == 0 {
                holders.swap_remove(i);
                self.freed.notify_all();
            }
        }
    }
}

static GATE: Gate = Gate { holders: goofi_supervisor::sync::Mutex::new(Vec::new()), freed: goofi_supervisor::sync::Condvar::new() };

fn thread_name() -> String {
    std::thread::current().name().unwrap_or("?").to_string()
}

/// A running goofi: the graph, the runtime, the document, the status-drain worker.
pub struct Goofi {
    pub state: AppState,
    actor: String,
    /// The booted manager, held by the one handle whose drop is the instance's end.
    manager: Option<goofi_bridge::Manager>,
    /// The window thread, with no screen: what the binary's main thread is where a display answers.
    windows: Option<(goofi_window::Ui, std::thread::JoinHandle<()>)>,
    /// This owner's entry in the watchdog's roll; a borrower carries none.
    token: u64,
}

/// A situation ends the way a process exits: every node stopped and waited for, so no test leaves
/// the engine alive under libtest's `exit`.
impl Drop for Goofi {
    fn drop(&mut self) {
        if let Some(manager) = self.manager.take() {
            RUNNING.lock().retain(|(t, _, _)| *t != self.token);
            drop(manager);
            GATE.leave();
            // Last: every plugin was unmade on it by the shutdown above.
            if let Some((ui, thread)) = self.windows.take() {
                ui.stop();
                let _ = thread.join();
            }
        }
    }
}

/// Wall this test process off from the real `~/.goofi` and the shell's own cargo target: a
/// developer's config or session records must not reach an assertion. The runtime is shared, as
/// the binary shares it: its caches are keyed by content. Once per process.
pub fn walled_home() {
    static HOME: std::sync::Once = std::sync::Once::new();
    HOME.call_once(|| {
        if std::env::var_os("GOOFI_HOME").is_none() {
            let dir = std::env::temp_dir().join(format!("goofi-test-home-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir); // a crashed run under a recycled pid
            std::env::set_var("GOOFI_HOME", dir);
        }
        // The suite spawns agents under one known POSIX shell, so a loud profile cannot fail a test.
        #[cfg(unix)]
        std::env::set_var("SHELL", "/bin/sh");
        #[cfg(feature = "embed")]
        goofi_runtime::python::inproc::configure_embedded();
        // Under THIS binary's target dir.
        let target = profile_dir().and_then(|profile| profile.parent().map(Path::to_path_buf));
        let nested = target.unwrap_or_else(std::env::temp_dir).join("goofi-test-cargo-target");
        std::env::set_var("CARGO_TARGET_DIR", nested);
    });
}

/// Held by a situation that holds or counts SESSIONS of its own — a second record on the
/// machine, a killed child's — so two of them never see each other's records: the mutex holds
/// off this process's, the file's lock another test process's, as the sessions' base is the machine's.
pub fn sole_session() -> (std::sync::MutexGuard<'static, ()>, std::fs::File) {
    static SOLE: goofi_supervisor::sync::Mutex<()> = goofi_supervisor::sync::Mutex::new(());
    let held = SOLE.lock();
    let file = std::fs::File::create(std::env::temp_dir().join("goofi-test-sole.lock")).expect("the lock file");
    file.lock().expect("the machine's lock");
    (held, file)
}

/// The one session this test process holds, and the hub every slot and door is found through,
/// held behind the home wall. A test binary that exits leaves its record for the next boot's sweep.
pub fn session() -> &'static (goofi_supervisor::sync::Mutex<goofi_supervisor::session::Session>, Arc<goofi_transport::Hub>) {
    static HELD: std::sync::OnceLock<(goofi_supervisor::sync::Mutex<goofi_supervisor::session::Session>, Arc<goofi_transport::Hub>)> = std::sync::OnceLock::new();
    HELD.get_or_init(|| {
        walled_home();
        let session = goofi_supervisor::session::Session::hold().expect("the test process holds a session");
        let hub = Arc::new(goofi_transport::Hub::new(session.id()));
        (goofi_supervisor::sync::Mutex::new(session), hub)
    })
}

/// The hub every slot a test opens is found through.
pub fn hub() -> Arc<goofi_transport::Hub> {
    session().1.clone()
}

/// The id of the session this test process holds.
pub fn session_id() -> String {
    session().0.lock().id().to_string()
}

impl Default for Goofi {
    fn default() -> Self {
        Self::new()
    }
}

impl Goofi {
    /// Boot one, with the status-drain worker that makes a node addressable.
    pub fn new() -> Goofi {
        Goofi::with_mode(goofi_bridge::Mode::default())
    }

    /// Boot a HEADLESS one — the layout rows are not registered.
    pub fn headless() -> Goofi {
        Goofi::with_mode(goofi_bridge::Mode { headless: true, ..Default::default() })
    }

    /// Boot one that serves `/mcp`, as `--mcp` does; the default serves none.
    pub fn mcp() -> Goofi {
        Goofi::with_mode(goofi_bridge::Mode { mcp: true, ..Default::default() })
    }

    /// One whose graphics engine runs on its OWN timer clock, as the binary does — nothing to
    /// drive by hand, and nothing to mistake a driven frame for.
    pub fn timed() -> Goofi {
        Goofi::boot(goofi_bridge::Mode::default(), goofi_bridge::Clock::External, goofi_bridge::Clock::Internal, None)
    }

    /// One whose audio engine runs on its OWN clock, as the binary does. A test on it names the
    /// `browser` device at an AudioOut's birth, so no sound card opens.
    pub fn sounding() -> Goofi {
        Goofi::boot(goofi_bridge::Mode::default(), goofi_bridge::Clock::Internal, goofi_bridge::Clock::External, None)
    }

    fn with_mode(mode: goofi_bridge::Mode) -> Goofi {
        Goofi::boot(mode, goofi_bridge::Clock::External, goofi_bridge::Clock::External, None)
    }

    /// Boot one with the plugins under `home`, as the binary loads its own home's.
    pub fn with_plugins(home: &std::path::Path) -> Goofi {
        Goofi::boot(goofi_bridge::Mode::default(), goofi_bridge::Clock::External, goofi_bridge::Clock::External, Some(home.to_path_buf()))
    }

    fn boot(mode: goofi_bridge::Mode, audio: goofi_bridge::Clock, render: goofi_bridge::Clock, plugins: Option<PathBuf>) -> Goofi {
        // The window thread has no screen: a `Window` node and a plugin editor open on a loop the
        // suite owns, and no test reaches a desktop.
        let windows = Some(window_thread());
        let mut config = goofi_bridge::Config::new(hub(), mode, audio, render);
        // The suite's own stand-in for the binary scans a bundle and hosts a node built after
        // boot; no platform folder, so an installed plugin never reaches a test.
        config.host = Some(scanner());
        config.ui = windows.as_ref().map(|(ui, _)| ui.clone());
        // A machine with no Python scans a `.py` file as unavailable, which is what a test that
        // needs one then reports.
        config.python = find_python();
        config.plugins = plugins;
        config.register = Some(Box::new(fixtures::register));
        // At most LIVE threads with a live instance at once; a thread booting a second one never
        // waits on itself.
        GATE.enter();
        let manager = goofi_bridge::boot(config).expect("the state boots");
        let state = manager.state.clone();
        watchdog();
        static TOKENS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let token = TOKENS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        RUNNING.lock().push((token, thread_name(), Instant::now()));
        Goofi { state, actor: "test".into(), manager: Some(manager), windows, token }
    }

    /// The window thread this instance runs on. Screenless, so what it proves is the SEAM: a
    /// window was asked for, and frames reached it.
    pub fn ui(&self) -> goofi_window::Ui {
        self.windows.as_ref().map(|(ui, _)| ui.clone()).expect("a window thread")
    }

    /// A second client of the SAME instance, with its own undo stack — what two browser tabs are.
    pub fn client(&self, actor: &str) -> Goofi {
        Goofi { state: self.state.clone(), actor: actor.into(), manager: None, windows: None, token: 0 }
    }

    /// Run an op and unwrap it; an unexpected refusal is a failure here.
    #[track_caller]
    pub fn call(&self, op: &str, payload: Value) -> Value {
        self.try_call(op, payload.clone())
            .unwrap_or_else(|e| panic!("{op} {payload} was refused: {e}"))
    }

    pub fn try_call(&self, op: &str, payload: Value) -> Result<Value, String> {
        self.state.call(op, payload, &self.actor)
    }

    /// Run an op as a PREVIEW — one step of a drag — and unwrap it.
    #[track_caller]
    pub fn preview(&self, op: &str, payload: Value) -> Value {
        self.state.preview(op, payload.clone(), &self.actor)
            .unwrap_or_else(|e| panic!("preview {op} {payload} was refused: {e}"))
    }

    /// Run an op that must be refused, and answer why.
    #[track_caller]
    pub fn refuse(&self, op: &str, payload: Value) -> String {
        match self.try_call(op, payload.clone()) {
            Err(e) => e,
            Ok(r) => panic!("{op} {payload} was accepted, answering {r}"),
        }
    }

    /// Add a node and answer its uid.
    #[track_caller]
    pub fn add(&self, type_name: &str) -> Uid {
        let r = self.call("node add", json!({ "type": type_name }));
        let hex = r["uid"].as_str().unwrap_or_else(|| panic!("add_node answered {r}"));
        Uid::from_hex(hex).unwrap_or_else(|| panic!("add_node answered a malformed uid {hex}"))
    }

    /// Add a node and wait until it reports `Ready`.
    #[track_caller]
    pub fn add_ready(&self, type_name: &str) -> Uid {
        let node = self.add(type_name);
        self.ready(node);
        node
    }

    /// Group `members` into a new sub-patch at the origin and answer its uid.
    #[track_caller]
    pub fn group(&self, members: &[String]) -> String {
        self.call("nodes group", json!({ "nodes": members, "pos": [0.0, 0.0] }))["inst_id"].as_str().expect("group answers an inst_id").to_string()
    }

    /// Add a node of `ty` inside the sub-patch `scope`, at the origin, and answer its uid.
    #[track_caller]
    pub fn add_in(&self, ty: &str, scope: &str) -> String {
        self.call("node add", json!({ "type": ty, "inst_id": scope, "pos": [0.0, 0.0] }))["uid"].as_str().expect("a uid").to_string()
    }

    /// The graph under its lock, for a situation's own look at the runtime.
    pub fn graph(&self) -> std::sync::MutexGuard<'_, goofi_graph::Graph> {
        self.state.graph()
    }

    /// A node's display NAME, from a uid or from a name — how every op addresses it.
    pub fn name(&self, node: &str) -> String {
        let g = self.state.graph();
        let uid = g.resolve_ref(node).unwrap_or_else(|| panic!("`{node}` names no node"));
        g.name(uid).unwrap_or_default().to_string()
    }

    /// Set one param's literal value, answering `{value, error}` — the value as STORED, coerced
    /// to the param's declared type.
    #[track_caller]
    pub fn set_param(&self, uid: Uid, group: &str, name: &str, value: impl Into<Value>) -> Value {
        self.call(
            "node param edit",
            json!({ "node": hex(uid), "param": format!("{group}/{name}"), "value": value.into() }),
        )
    }

    /// Bind one param to an expression, which must carry no error; answers `{value, error}`.
    #[track_caller]
    pub fn bind(&self, uid: Uid, group: &str, name: &str, expression: impl Into<Value>) -> Value {
        let bound = self.call(
            "node param edit",
            json!({ "node": hex(uid), "param": format!("{group}/{name}"), "expression": expression.into() }),
        );
        assert!(bound["error"].is_null(), "{bound}");
        bound
    }

    /// Ask for a param's list and answer the `state_update` that echoes it, which every client
    /// gets and which clears a spinner. The echo of the node's own refresh at its birth is not it.
    #[track_caller]
    pub fn refresh(&self, uid: Uid, group: &str, name: &str) -> Value {
        let mut ev = self.events();
        self.call("node param request", json!({ "node": hex(uid), "param": format!("{group}/{name}"), "request": "refresh" }));
        self.until("the refresh echo", |_| {
            let p = ev.next("state_update");
            (p["node"] == hex(uid) && p["refreshed_params"] == json!([[group, name]])).then_some(p)
        })
    }

    /// The palette row of `ty`, as `library list --full` answers it.
    #[track_caller]
    pub fn row(&self, ty: &str) -> Value {
        self.call("library list", json!({ "full": true }))["types"].as_array().expect("a palette").iter()
            .find(|v| v["type"] == ty).cloned().unwrap_or_else(|| panic!("{ty} is in the palette"))
    }

    /// Wire an output slot to an input slot.
    #[track_caller]
    pub fn link(&self, from: Uid, out: &str, to: Uid, into: &str) {
        self.call("link add", json!({ "from": ep(hex(from), out), "to": ep(hex(to), into) }));
    }

    /// The replicated projection every client mirrors.
    pub fn doc(&self) -> Value {
        self.call("session state", json!({}))
    }

    /// A variable's value as the store holds it now — a value is a frame, not a document field.
    pub fn variable(&self, name: &str) -> Value {
        let listed = self.call("variable list", json!({}));
        listed["variables"].as_array().into_iter().flatten().find(|e| e["name"] == name).map(|e| e["value"].clone()).unwrap_or(Value::Null)
    }

    /// The array a stream holds, read whole through `node snapshot --raw` once its feed delivers:
    /// `variables/<name>` for a variable, `node/slot` for a slot.
    pub fn snapshot_array(&self, address: &str) -> goofi_core::Data {
        self.until(&format!("a raw snapshot of `{address}`"), |g| {
            use base64::Engine;
            let got = g.call("node snapshot", json!({ "output": address, "raw": true }));
            let bytes = base64::engine::general_purpose::STANDARD.decode(got["npy_b64"].as_str()?).ok()?;
            let (shape, samples) = goofi_core::replay::read_npy(&bytes).ok()?;
            goofi_core::Data::array_f32(shape, samples, goofi_core::Meta::default()).ok()
        })
    }

    /// Bind a real server on a free port and answer its `ws://host:port` base.
    pub async fn serve(&self) -> String {
        self.serve_spa_with(&[], false).await
    }

    /// As [`Goofi::serve`], but also serving a bundle on the fallback route, with `/dev/*` open or
    /// shut — what `--debug` decides.
    pub async fn serve_spa_with(&self, spa: goofi_bridge::Spa, dev_routes: bool) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        // As the CLI does: `local_url` derives from the address actually bound.
        self.state.set_bound(addr);
        let served = self.state.clone();
        tokio::spawn(async move {
            goofi_bridge::serve_app(listener, served, spa, dev_routes).await.unwrap()
        });
        format!("ws://{addr}")
    }

    /// Register a node type with a per-instance factory, as a scan registers a discovered one.
    pub fn register_dyn(
        &self,
        manifest: &'static goofi_core::node::NodeManifest,
        factory: goofi_sdk::node::NodeFactory,
        tier: &'static goofi_core::node::IsolationCell,
    ) {
        fixtures::register_dyn(&mut self.state.graph(), manifest, factory, tier);
    }

    /// The LEAF node uids in the replicated projection, sorted. One map carries every entity, so
    /// which kind a record is is a question about its type.
    pub fn nodes(&self) -> Vec<String> {
        self.records(|n| n["type"] != goofi_graph::subpatch::SCOPE_TYPE
            && goofi_graph::subpatch::boundary_type(n["type"].as_str().unwrap_or("")).is_none())
    }

    /// The live sub-patch facades, sorted.
    pub fn instances(&self) -> Vec<String> {
        self.records(|n| n["type"] == goofi_graph::subpatch::SCOPE_TYPE)
    }

    /// The boundary ports of one scope, in the order the doc carries them.
    pub fn ports(&self, scope: &str) -> Vec<String> {
        let doc = self.doc();
        let Some(nodes) = doc["nodes"].as_object() else { return vec![] };
        nodes
            .iter()
            .filter(|(_, n)| n["scope"] == scope && goofi_graph::subpatch::boundary_type(n["type"].as_str().unwrap_or("")).is_some())
            .map(|(u, _)| u.clone())
            .collect()
    }

    /// The direct members of a scope, sorted — every record naming it.
    pub fn members(&self, scope: &str) -> Vec<String> {
        self.records(|n| n["scope"] == scope)
    }

    /// The `(node, slot)` a port's inner wire names, read from `links` as any other cable is.
    pub fn inner(&self, port: &str) -> Option<(String, String)> {
        let doc = self.doc();
        // A port wears a cable on BOTH sides: an In port FEEDS the scope, an Out port drains it.
        let inward = doc["nodes"][port]["type"].as_str()?.starts_with("In");
        doc["links"].as_object()?.values().find_map(|l| {
            let (a, b) = (l["node_out"].as_str()?, l["node_in"].as_str()?);
            match inward {
                true if a == port => Some((b.to_string(), l["slot_in"].as_str()?.to_string())),
                false if b == port => Some((a.to_string(), l["slot_out"].as_str()?.to_string())),
                _ => None,
            }
        })
    }

    /// The uids of the records `want` takes, sorted.
    fn records(&self, want: impl Fn(&Value) -> bool) -> Vec<String> {
        let doc = self.doc();
        let mut v: Vec<String> = doc["nodes"]
            .as_object()
            .map(|m| m.iter().filter(|(_, n)| want(n)).map(|(u, _)| u.clone()).collect())
            .unwrap_or_default();
        v.sort();
        v
    }

    /// Subscribe to the event broadcast — take it BEFORE the action, the channel keeps no history.
    pub fn events(&self) -> Events {
        Events { rx: self.state.events.subscribe() }
    }

    /// Open a subscriber on one output slot — the same door `/data` opens.
    #[track_caller]
    pub fn probe(&self, node: Uid, slot: &str) -> OutputProbe {
        OutputProbe::open(&self.state.hub, &self.state.graph(), node, slot)
    }

    /// Poll `f` until it answers `Some`, or fail naming `what`.
    #[track_caller]
    pub fn until<T>(&self, what: &str, mut f: impl FnMut(&Goofi) -> Option<T>) -> T {
        until(what, || f(self))
    }

    /// Watch a NEGATIVE for a settle window; answers whether `holds` was true throughout.
    pub fn stays(&self, mut holds: impl FnMut(&Goofi) -> bool) -> bool {
        let deadline = Instant::now() + SETTLE;
        while Instant::now() < deadline {
            if !holds(self) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        true
    }

    /// Wait until a node reports `Ready`: a `Control` sent before that is lost. A node that files
    /// an error instead fails NOW, wearing that error — a timeout would bury the diagnosis.
    #[track_caller]
    pub fn ready(&self, node: Uid) {
        let deadline = Instant::now() + WAIT;
        loop {
            match self.stage(node).as_str() {
                "ready" => return,
                "error" => panic!("{node} failed instead of reporting ready: {}",
                                  self.error(node).unwrap_or_default()),
                stage if Instant::now() >= deadline => {
                    panic!("timed out waiting for {node} to report ready (stage: {stage}); {}", said())
                }
                _ => std::thread::sleep(Duration::from_millis(2)),
            }
        }
    }

    /// A node's runtime stage, as the status-drain worker filed it.
    pub fn stage(&self, node: Uid) -> String {
        let mut g = self.state.graph();
        g.drain_status();
        g.node_stage(node).to_string()
    }

    /// A node's standing error, if it has one.
    pub fn error(&self, node: Uid) -> Option<String> {
        let mut g = self.state.graph();
        g.drain_status();
        g.last_error(node).map(str::to_owned)
    }
}

/// The `/control` event broadcast, as a test consumes it.
pub struct Events {
    rx: tokio::sync::broadcast::Receiver<goofi_bridge::EventText>,
}

impl Events {
    /// The next event named `name`, skipping the others.
    #[track_caller]
    pub fn next(&mut self, name: &str) -> Value {
        self.next_of(&[name]).1
    }

    /// The next event named any of `names`, in broadcast order, with its name.
    #[track_caller]
    pub fn next_of(&mut self, names: &[&str]) -> (String, Value) {
        let deadline = Instant::now() + WAIT;
        loop {
            match self.rx.try_recv() {
                Ok(raw) => {
                    let v: Value = serde_json::from_str(&raw).expect("an event is JSON");
                    if let Some(name) = v["event"].as_str().filter(|n| names.contains(n)) {
                        return (name.to_string(), v["payload"].clone());
                    }
                }
                Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(2)),
                Err(e) => panic!("no {names:?} event arrived: {e}"),
            }
        }
    }
}

/// A window loop on a thread of its own, with no screen — as the clock has no device — so the
/// editor seam is proven on every machine and no window reaches anyone's desktop.
fn window_thread() -> (goofi_window::Ui, std::thread::JoinHandle<()>) {
    let (tx, rx) = std::sync::mpsc::channel();
    let thread = std::thread::Builder::new()
        .name("goofi-windows".into())
        .spawn(move || {
            let (windows, ui) = goofi_window::Loop::headless();
            let _ = tx.send(ui);
            windows.run();
        })
        .expect("the window thread");
    (rx.recv().expect("the window thread answers"), thread)
}

/// `target/<profile>/vst3scan`: the package's bin, which cargo builds beside every test.
fn scanner() -> PathBuf {
    profile_dir().expect("the test binary is under target/<profile>").join(SCANNER)
}

const SCANNER: &str = if cfg!(windows) { "vst3scan.exe" } else { "vst3scan" };

/// `target/<profile>`: the directory above this test binary that holds the package's bin. Found
/// by that file, because the depth of a test binary under it differs between cargo versions.
fn profile_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.ancestors().find(|dir| dir.join(SCANNER).is_file()).map(Path::to_path_buf)
}

/// The last warnings and errors of the process log: what the engines said while a wait ran out,
/// which is the diagnosis a bare timeout would bury.
pub fn said() -> String {
    let said: Vec<String> = goofi_supervisor::log::since(None).groups.into_iter()
        .filter_map(|g| g.message)
        .filter(|m| m.level != goofi_supervisor::log::Level::Info)
        .map(|m| format!("[{} {}] {}", m.source.component, m.source.node.unwrap_or_default(), m.text))
        .collect();
    let tail = said.iter().rev().take(12).rev().cloned().collect::<Vec<_>>();
    format!("the log said:\n  {}", tail.join("\n  "))
}

/// Render `frames` on the audio engine's external clock and hand back what the device would get,
/// interleaved, with its channel count.
pub fn drive(g: &Goofi, frames: usize) -> (Vec<f32>, u16) {
    let mut graph = g.graph();
    goofi_bridge::audio_engine(&mut graph).drive(frames)
}

/// Put the external audio clock's next block at now in patch time, where a device's clock would be.
pub fn align(g: &Goofi) {
    goofi_bridge::audio_engine(&mut g.graph()).align();
}

/// Wait until every audio control half has taken what the patch last asked of it: one whole
/// control tick each, acknowledged, so a param edit is in the next block `drive` renders.
pub fn applied(g: &Goofi) {
    let acks = goofi_bridge::audio_engine(&mut g.graph()).flush_recording();
    for ack in acks {
        let _ = ack.recv_timeout(WAIT).expect("a control half acknowledges its tick");
    }
}

/// Tick the graphics engine's external clock `frames` times, on this thread — what the binary's
/// own timer clock does, at the caller's pace.
pub fn render(g: &Goofi, frames: usize) {
    let mut graph = g.graph();
    goofi_bridge::try_graphics_engine(&mut graph).expect("the graphics engine is registered").render(frames);
}

/// A uid as the wire spells it.
pub fn hex(u: Uid) -> String {
    u.to_string()
}

/// A link endpoint as the wire spells it: `uid/slot`.
pub fn ep(uid: impl std::fmt::Display, slot: impl std::fmt::Display) -> String {
    format!("{uid}/{slot}")
}

pub use tokio_tungstenite::tungstenite::Message;

pub type Ws = tokio_tungstenite::WebSocketStream<
    tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
>;

/// A `/control` client — what a browser tab is: RPC replies, events, and the doc replica it feeds.
pub struct Client {
    pub ws: Ws,
    next_id: i64,
    actor: String,
    doc: Replica,
    /// The events a call read past on the way to its reply: an op's events and its reply cross
    /// the socket in no promised order, so what a call skipped is what `event` reads first.
    skipped: std::collections::VecDeque<Value>,
}

impl Client {
    /// Connect and take the `hello` snapshot, which every client is sent unprompted.
    pub async fn connect(base: &str) -> (Client, Value) {
        Client::connect_as(base, "test").await
    }

    pub async fn connect_as(base: &str, actor: &str) -> (Client, Value) {
        let (ws, _) = tokio_tungstenite::connect_async(format!("{base}/control")).await.unwrap();
        let mut c = Client { ws, next_id: 1, actor: actor.into(), doc: Replica { state: json!({ "nodes": {} }), version: 0 }, skipped: Default::default() };
        let hello = c.text().await;
        (c, hello["payload"].clone())
    }

    /// This client's replica of the manager's document.
    pub fn doc(&self) -> &Replica {
        &self.doc
    }

    /// Read frames until the replica satisfies `want`. `want` must be POSITIVE: an absence
    /// predicate is already true of the empty replica.
    pub async fn until_doc(&mut self, want: impl Fn(&Replica) -> bool) {
        let deadline = Instant::now() + WAIT;
        while !want(&self.doc) {
            assert!(Instant::now() < deadline, "the replica never reached the state this test waited for");
            self.text().await;
        }
    }

    /// Send an RPC and return its result, skipping the events interleaved with the reply.
    pub async fn call(&mut self, op: &str, payload: Value) -> Value {
        match self.try_call(op, payload.clone()).await {
            Ok(r) => r,
            Err(e) => panic!("{op} {payload} was refused: {e}"),
        }
    }

    pub async fn try_call(&mut self, op: &str, payload: Value) -> Result<Value, String> {
        self.request(op, payload, None).await
    }

    /// One step of a drag over the socket: `key` is what a newer step of the same drag replaces.
    pub async fn preview(&mut self, op: &str, payload: Value, key: &str) -> Value {
        match self.request(op, payload.clone(), Some(key)).await {
            Ok(r) => r,
            Err(e) => panic!("preview {op} {payload} was refused: {e}"),
        }
    }

    async fn request(&mut self, op: &str, payload: Value, preview: Option<&str>) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let req = json!({ "id": id, "op": op, "payload": payload, "actor": self.actor, "preview": preview });
        self.ws.send(Message::Text(req.to_string().into())).await.unwrap();
        loop {
            let m = self.text().await;
            if m.get("id").and_then(Value::as_i64) == Some(id) {
                return match m.get("error") {
                    Some(e) => Err(e.as_str().map(str::to_owned).unwrap_or_else(|| e.to_string())),
                    None => Ok(m["result"].clone()),
                };
            }
            if m.get("event").is_some() {
                self.skipped.push_back(m);
            }
        }
    }

    /// The next event named `name`, skipping the others: one a call already read past, else the
    /// socket's next.
    pub async fn event(&mut self, name: &str) -> Value {
        let named = |m: &Value| m.get("event").and_then(Value::as_str) == Some(name);
        if let Some(at) = self.skipped.iter().position(named) {
            return self.skipped.remove(at).expect("found")["payload"].clone();
        }
        self.skipped.clear();
        loop {
            let m = self.text().await;
            if named(&m) {
                return m["payload"].clone();
            }
        }
    }

    /// The next TEXT frame, as JSON, feeding the replica on the way past.
    pub async fn text(&mut self) -> Value {
        loop {
            let Message::Text(t) = self.next().await else { continue };
            let v: Value = serde_json::from_str(t.as_str()).expect("an event is JSON");
            self.doc.take(&v);
            return v;
        }
    }

    async fn next(&mut self) -> Message {
        timed(WAIT, self.ws.next())
            .await
            .expect("the socket said nothing before the deadline")
            .expect("the stream ended")
            .expect("a websocket error")
    }

    /// Send a raw text frame — for a test driving the envelope itself rather than an op.
    pub async fn send(&mut self, text: String) {
        self.ws.send(Message::Text(text.into())).await.unwrap();
    }
}

/// A tab's replica of the manager's document, built from the `doc_state` and `doc_patch` events
/// alone, as the browser's is.
pub struct Replica {
    state: Value,
    version: u64,
}

impl Replica {
    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn to_json(&self) -> Value {
        self.state.clone()
    }

    /// Take one event: a whole document, or a delta. A delta this replica already holds is stale
    /// and skipped; one that reaches forward of it is a lost delta, and a panic.
    fn take(&mut self, event: &Value) {
        let p = &event["payload"];
        match event.get("event").and_then(Value::as_str) {
            Some("doc_state") => *self = Replica { state: p["doc"].clone(), version: p["v"].as_u64().expect("a version") },
            Some("doc_patch") => {
                let (from, to) = (p["from"].as_u64().expect("a base version"), p["v"].as_u64().expect("a version"));
                if to <= self.version {
                    return;
                }
                let at = self.version;
                assert!(from == at, "a delta was lost: this replica is at v{at} and the next patch is from v{from}");
                let ops: Vec<goofi_bridge::doc::Op> = serde_json::from_value(p["ops"].clone()).expect("a delta is a list of ops");
                goofi_bridge::doc::apply_ops(&mut self.state, &ops);
                self.version = to;
            }
            _ => {}
        }
    }
}

/// The panel ids in an arrangement, as a replica reads them.
pub fn panels(doc: &Replica) -> Vec<String> {
    panel_ids(&doc.to_json()["arrangement"])
}

/// One node's JSON in an arrangement, by id.
pub fn arrangement_node<'a>(arrangement: &'a Value, id: &str) -> Option<&'a Value> {
    fn down<'a>(n: &'a Value, id: &str) -> Option<&'a Value> {
        if n["id"] == id {
            return Some(n);
        }
        n["children"].as_array()?.iter().find_map(|k| down(k, id))
    }
    arrangement["tabs"].as_array()?.iter().find_map(|t| down(&t["root"], id))
}

/// Every panel id in an arrangement JSON, depth-first.
pub fn panel_ids(arrangement: &Value) -> Vec<String> {
    fn down(n: &Value, out: &mut Vec<String>) {
        if n["kind"] == "panel" {
            out.push(n["id"].as_str().unwrap_or_default().to_string());
        }
        for k in n["children"].as_array().into_iter().flatten() {
            down(k, out);
        }
    }
    let mut out = Vec::new();
    for t in arrangement["tabs"].as_array().into_iter().flatten() {
        down(&t["root"], &mut out);
    }
    out
}

/// A `/data` viewer — one subscriber on one (node, slot) stream.
pub struct Viewer {
    pub ws: Ws,
}

impl Viewer {
    pub async fn open(base: &str, node: &str, slot: &str) -> Viewer {
        let (ws, _) = tokio_tungstenite::connect_async(format!("{base}/data/{node}/{slot}"))
            .await
            .unwrap();
        Viewer { ws }
    }

    /// Publish this viewer's constraints inband.
    pub async fn view(&mut self, specs: Value) {
        self.declare(json!({ "specs": specs })).await;
    }

    /// Publish this viewer's constraints and the rate its display paints at.
    pub async fn view_at(&mut self, specs: Value, fps: f64) {
        self.declare(json!({ "specs": specs, "fps": fps })).await;
    }

    async fn declare(&mut self, msg: Value) {
        self.ws.send(Message::Text(msg.to_string().into())).await.unwrap();
    }

    /// Every binary message, data or stamps, that arrives within `window`.
    pub async fn count_for(&mut self, window: Duration) -> usize {
        let deadline = Instant::now() + window;
        let mut n = 0;
        while let Ok(Some(Ok(m))) = timed(deadline.saturating_duration_since(Instant::now()), self.ws.next()).await {
            n += matches!(m, Message::Binary(_)) as usize;
        }
        n
    }

    /// The next GOOF frame with data in it, raw; the stamps frames between are passed over. One
    /// deadline for the whole wait: the bridge's keepalive pings would otherwise keep a socket that
    /// serves nothing waiting for ever.
    pub async fn frame(&mut self) -> Vec<u8> {
        let deadline = Instant::now() + WAIT;
        loop {
            let b = self.binary(deadline).await;
            if !is_stamps(&b) {
                return b;
            }
        }
    }

    /// The next stamps frame's meta — how a held frame's `procstart`, `index` and `ufreq` keep moving.
    pub async fn stamps(&mut self) -> goofi_core::Meta {
        let deadline = Instant::now() + WAIT;
        loop {
            let b = self.binary(deadline).await;
            if is_stamps(&b) {
                return goofi_codec::frame_meta(&b).expect("a stamps frame's meta");
            }
        }
    }

    async fn binary(&mut self, deadline: Instant) -> Vec<u8> {
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match timed(left, self.ws.next()).await {
                Ok(Some(Ok(Message::Binary(b)))) => return b.to_vec(),
                Ok(Some(Ok(_))) => {}
                other => panic!("the data socket stopped before a frame arrived: {other:?}"),
            }
        }
    }

    /// The next frame, decoded — panics on anything the codec will not take.
    pub async fn decoded(&mut self) -> goofi_core::Data {
        let raw = self.frame().await;
        goofi_codec::decode(&raw).expect("a decodable GOOF frame")
    }

    /// Raw frames until one whose array body `want` accepts by its dtype and shape. A viewer's
    /// constraints reach the reducer inband, so the frames before it applies them are read past.
    pub async fn raw_until(&mut self, want: impl Fn(&str, &[usize]) -> bool) -> Vec<u8> {
        let deadline = Instant::now() + WAIT;
        loop {
            let frame = self.frame().await;
            let (_, _, body) = goofi_codec::split_frame(&frame).expect("a GOOF frame");
            let (dtype, shape, _) = goofi_codec::array_head(body).expect("an array body");
            if want(std::str::from_utf8(dtype).expect("a dtype is text"), &shape) {
                return frame;
            }
            assert!(Instant::now() < deadline, "no frame matched before the deadline");
        }
    }

    /// Read frames until one satisfies `want`.
    pub async fn until(&mut self, mut want: impl FnMut(&goofi_core::Data) -> bool) -> goofi_core::Data {
        let deadline = Instant::now() + WAIT;
        loop {
            let d = self.decoded().await;
            if want(&d) {
                return d;
            }
            assert!(Instant::now() < deadline, "no frame matched before the deadline");
        }
    }

    /// Whether NO frame with data arrives within `window` — what a suppressed re-emit looks like
    /// from here; the stamps frames of a held value do not count.
    pub async fn silent_for(&mut self, window: Duration) -> bool {
        let deadline = Instant::now() + window;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match timed(left, self.ws.next()).await {
                Ok(Some(Ok(Message::Binary(b)))) if is_stamps(&b) => continue,
                Ok(Some(Ok(Message::Binary(_)))) => return false,
                Ok(Some(Ok(_))) => continue,
                Ok(other) => panic!("the data socket stopped: {other:?}"),
                Err(_) => return true,
            }
        }
    }

    /// The close code the bridge answered with, for a subscription it refuses.
    pub async fn close_code(&mut self) -> Option<u16> {
        loop {
            match timed(WAIT, self.ws.next()).await {
                Ok(Some(Ok(Message::Close(Some(f))))) => return Some(u16::from(f.code)),
                Ok(Some(Ok(_))) => continue,
                _ => return None,
            }
        }
    }
}

/// Whether `frame` is a stamps frame: its meta alone, no data.
fn is_stamps(frame: &[u8]) -> bool {
    goofi_codec::split_frame(frame).is_ok_and(|(tag, _, _)| tag == goofi_codec::STAMPS_TAG)
}

/// Poll `f` until it answers, or fail naming `what`: [`Goofi::until`] for a situation that drives a
/// crate below the manager and has no instance to ask.
#[track_caller]
pub fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    progressed();
    let deadline = Instant::now() + WAIT;
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}; {}", said());
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Poll `f` until it holds, or fail naming `what`: [`Goofi::until`] for an async situation.
pub async fn eventually(what: &str, mut f: impl FnMut() -> bool) {
    progressed();
    let deadline = Instant::now() + WAIT;
    while !f() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}; {}", said());
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
}

/// Wait until two successive emits on `probe` are stamped under `secs` apart: proof that a rate
/// cap slower than `1 / secs` no longer holds, on a machine of any speed.
pub fn until_faster_than(g: &Goofi, probe: &OutputProbe, secs: f64) {
    let mut last: Option<(u64, f64)> = None;
    g.until(&format!("two successive emits under {secs} s apart"), |_| {
        let d = probe.latest()?;
        let now = (d.meta().index()?, d.meta().procstart()?);
        let near = last.is_some_and(|(i, t)| now.0 == i + 1 && now.1 - t < secs);
        last = Some(now);
        near.then_some(())
    });
}

/// The `host:port` inside a `ws://` base, for the HTTP half of the same server.
pub fn host(base: &str) -> &str {
    base.trim_start_matches("ws://")
}

/// One HTTP request over a raw `TcpStream`, answering `(status, head, body)`. The body stays
/// bytes because a `.gfi` is a zip.
pub async fn http(
    addr: &str,
    method: &str,
    path: &str,
    headers: &str,
    body: &[u8],
) -> (u16, String, Vec<u8>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    // The address is the Host unless the caller named one — two Host headers is a 400, and the
    // origin guard is only reachable at all from a request whose Host is not this loopback.
    let host = match headers.to_ascii_lowercase().contains("host:") {
        true => String::new(),
        false => format!("Host: {addr}\r\n"),
    };
    let head = format!(
        "{method} {path} HTTP/1.1\r\n{host}{headers}Content-Length: {}\r\n\
         Connection: close\r\n\r\n",
        body.len()
    );
    s.write_all(head.as_bytes()).await.unwrap();
    s.write_all(body).await.unwrap();
    let mut raw = Vec::new();
    timed(WAIT, s.read_to_end(&mut raw))
        .await
        .expect("the endpoint answered before the deadline")
        .unwrap();
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").expect("a well-formed HTTP reply");
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    (status, head, raw[split + 4..].to_vec())
}

/// One `goofi_exec` command line over MCP, answering the rendered text. Fails if the tool
/// reported an error.
pub async fn tool(addr: &str, command: &str) -> String {
    let req = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                      "params": { "name": "goofi_exec", "arguments": { "commands": [command] } } });
    let (status, _, body) =
        http(addr, "POST", "/mcp", "Content-Type: application/json\r\n", req.to_string().as_bytes())
            .await;
    assert_eq!(status, 200, "`{command}` answered {status}");
    let reply: Value = serde_json::from_slice(&body).expect("a JSON-RPC reply");
    assert_eq!(reply["result"]["isError"], json!(false), "`{command}` failed: {}", reply["result"]);
    reply["result"]["content"][0]["text"].as_str().unwrap().to_string()
}

/// One ARRAY frame's payload as f32s — the LE decode every scenario reads frames with.
pub fn f32s(d: &goofi_core::Data) -> Vec<f32> {
    let goofi_core::Value::Array(a) = d.value() else { panic!("not an array: {d:?}") };
    a.as_bytes().as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect()
}

/// A STRING frame's text; `None` for any other kind.
pub fn text(d: &goofi_core::Data) -> Option<&str> {
    match d.value() {
        goofi_core::Value::Str(s) => Some(s),
        _ => None,
    }
}

/// The names on one axis of a frame, as text; empty when the axis carries none.
pub fn labels(d: &goofi_core::Data, dim: &str) -> Vec<String> {
    d.meta()
        .channels()
        .dims()
        .find(|(k, _)| k == dim)
        .map(|(_, coords)| {
            coords
                .iter()
                .map(|c| match c {
                    goofi_core::Coord::Str(s) => s.to_string(),
                    goofi_core::Coord::Num(n) => n.to_string(),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// An ARRAY frame's shape.
pub fn shape(d: &goofi_core::Data) -> Vec<usize> {
    let goofi_core::Value::Array(a) = d.value() else { panic!("not an array: {d:?}") };
    a.shape().to_vec()
}

/// Serializes a binary's Python-tier tests: every one of them spawns an interpreter.
static TIER: goofi_supervisor::sync::Mutex<()> = goofi_supervisor::sync::Mutex::new(());

/// The interpreter to spawn children with, plus the tier lock — held for the rest of the test.
pub struct Tier {
    pub py: String,
    _lock: std::sync::MutexGuard<'static, ()>,
}

/// A python with BOTH goofi and numpy, or a PANIC naming the fix — these never skip. The probe
/// strips `PYTHONPATH` as the real child spawn does, so a host one cannot give a false negative.
/// The venv location is goofi-init's — the one owner of the layout.
pub fn require_python() -> Tier {
    // A panicking test poisons the mutex; recover rather than cascade onto every sibling.
    let _lock = TIER.lock();
    if let Some(py) = find_python() {
        return Tier { py, _lock };
    }
    panic!(
        "no python with goofi + numpy found (checked $GOOFI_SUBPROC_TEST_PYTHON, {}, python3, \
         python). Run `cargo run -p goofi-init`, which creates the venvs and installs the goofi \
         wheel into them.",
        goofi_supervisor::layout::runtime().python_gil().display()
    );
}

/// The python found once per test process — the lookup spawns an interpreter, and every harness
/// boot asks.
fn find_python() -> Option<String> {
    static FOUND: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    FOUND
        .get_or_init(|| {
            let venv = goofi_supervisor::layout::runtime().python_gil();
            let cands = std::env::var("GOOFI_SUBPROC_TEST_PYTHON")
                .into_iter()
                .chain(goofi_supervisor::layout::venv_python(&venv).map(|p| p.to_string_lossy().into_owned()))
                .chain(["python3".to_string(), "python".to_string()]);
            cands.into_iter().find(|py| answers(py, "import goofi, numpy"))
        })
        .clone()
}

/// Whether `py` runs `code` cleanly, with the host's Python variables stripped as the probe strips them.
pub fn answers(py: &str, code: &str) -> bool {
    std::process::Command::new(py)
        .args(["-c", code])
        .env_remove("PYTHONPATH")
        .env_remove("PYTHONHOME")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Write `source` into the patch's own `nodes_signal/` and refresh the library through the op —
/// the door a user's file takes. Answers the type name the palette now offers; a file that scans
/// as unavailable is a panic naming why.
pub fn install(g: &Goofi, file: &str, source: &str) -> String {
    install_all(g, "signal", &[(file, source)]).remove(0)
}

/// [`install`] for several `(file, source)` pairs of one `engine`'s folder under ONE refresh — the
/// scan probes them in parallel itself, one interpreter per file.
pub fn install_all(g: &Goofi, engine: &str, files: &[(&str, &str)]) -> Vec<String> {
    let dir = g.state.mount().join(goofi_core::node::folder_of(engine));
    std::fs::create_dir_all(&dir).unwrap();
    let names: Vec<String> = files
        .iter()
        .map(|(file, source)| {
            let path = dir.join(file);
            std::fs::write(&path, source).unwrap();
            goofi_core::node::type_name_of(&path).unwrap_or_else(|| panic!("{file} is not a node file"))
        })
        .collect();
    g.call("library refresh", j!({}));
    let graph = g.graph();
    for ((file, _), name) in files.iter().zip(&names) {
        if let Some((_, reason)) = graph.unavailable_types().find(|(n, _)| goofi_core::node::bare(n) == name) {
            panic!("{file} scanned as unavailable: {reason}");
        }
    }
    names
}

/// What a `broken` [`FirstVar`] refuses with.
pub const BLEW_UP: &str = "the expression blew up";

/// The one-variable evaluator a modulation step needs: its first variable's frame, whole, which
/// the reader coerces as it does any frame — no interpreter, so a scenario runs in the default
/// suite. A text with no number in it is an error, as a Python arithmetic over it would be. It
/// counts its compiles, so a test can tell a refreshed binding from a rebuilt one, and
/// holds while `latch` is raised, so a test can see a stalled evaluation hold the value before it.
/// While `broken` it refuses with [`BLEW_UP`]. A handle is live from its compile to its release,
/// as the Python evaluator's is.
#[derive(Default)]
pub struct FirstVar {
    pub compiles: std::sync::atomic::AtomicUsize,
    /// Evaluations begun, and evaluations answered: one more begun than answered is one stalled.
    pub entered: std::sync::atomic::AtomicUsize,
    pub evals: std::sync::atomic::AtomicUsize,
    pub latch: std::sync::atomic::AtomicBool,
    pub broken: std::sync::atomic::AtomicBool,
    live: std::sync::Mutex<std::collections::HashSet<goofi_core::node::BindingId>>,
}

impl goofi_core::node::ExprEvaluator for FirstVar {
    fn compile(&self, _source: &str) -> Result<goofi_core::node::Compiled, goofi_core::node::ExprError> {
        let id = self.compiles.fetch_add(1, std::sync::atomic::Ordering::Relaxed) as u64 + 1;
        self.live.lock().unwrap().insert(id);
        Ok(goofi_core::node::Compiled { id, code: std::sync::Arc::from(&b""[..]) })
    }
    fn eval(&self, id: goofi_core::node::BindingId, ctx: &goofi_core::node::EvalCtx<'_>) -> Result<goofi_core::Data, goofi_core::node::ExprError> {
        self.entered.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        while self.latch.load(std::sync::atomic::Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        self.evals.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if !self.live.lock().unwrap().contains(&id) {
            return Err(goofi_core::node::ExprError("expression not compiled".into()));
        }
        if self.broken.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(goofi_core::node::ExprError(BLEW_UP.into()));
        }
        let (_, local) = ctx.locals.first().ok_or_else(|| goofi_core::node::ExprError("no local arrived".into()))?;
        let frame = goofi_core::node::mailbox::pick(local, None).map_err(goofi_core::node::ExprError)?;
        if goofi_core::control::numbers(&frame).next().is_none() {
            return Err(goofi_core::node::ExprError(format!("no number in {:?}", frame.value())));
        }
        Ok(frame)
    }
    fn release(&self, id: goofi_core::node::BindingId) {
        self.live.lock().unwrap().remove(&id);
    }
    fn run(&self, _code: &[u8], _ctx: &goofi_core::node::EvalCtx<'_>) -> Result<goofi_core::Data, goofi_core::node::ExprError> {
        Err(goofi_core::node::ExprError("the test evaluator runs no functional".into()))
    }
}

/// Run `node` once below the graph — `singles` on its single slots, `multis` on its multi ones —
/// and answer its result and what it set on `out`.
pub fn run_once(
    node: &mut dyn goofi_sdk::node::Node,
    singles: &[(&'static str, Option<goofi_core::Data>)],
    multis: &goofi_sdk::node::MultiFrames,
    params: &goofi_core::node::ParamGroups,
) -> (goofi_sdk::node::NodeResult, Option<goofi_core::Data>) {
    let singles: goofi_core::indexmap::IndexMap<&'static str, Option<goofi_core::Data>> = singles.iter().cloned().collect();
    let mut outmap = goofi_core::indexmap::IndexMap::from([("out", None)]);
    let mut ctx = goofi_sdk::node::NodeCtx::default();
    let res = {
        let mut out = goofi_sdk::node::Outputs::new(&mut outmap);
        node.process(&goofi_sdk::node::Inputs::with_multi(&singles, multis), &mut out, &mut ctx, &goofi_core::node::Params::new(params))
    };
    (res, outmap.swap_remove("out").flatten())
}

/// The `p` quantile of `v`, nearest rank; NaN for none. What the measurement examples print.
pub fn percentile(v: &[f64], p: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    let mut sorted = v.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted[((sorted.len() - 1) as f64 * p).round() as usize]
}

/// A `_TestConst` feeding `n` `_TestEcho`, ten to a chain, all ready; answers the source.
pub fn echo_chain(g: &Goofi, n: usize) -> Uid {
    let src = g.add("_TestConst");
    let mut prev = src;
    for i in 0..n {
        let e = g.add("_TestEcho");
        if i % 10 == 0 {
            prev = src;
        }
        g.link(prev, "out", e, "input");
        prev = e;
    }
    g.ready(prev);
    src
}

/// A graph whose `_TestConst` of `len` elements at 0.5 feeds `n` nodes of `manifest`, with a probe
/// on each `out` and every producer's rate cap lifted. Its status drains for `warm`: a link
/// attaches over a sequence that advances on acks, so nothing flows until then.
pub fn fan_out(
    manifest: &'static goofi_core::node::NodeManifest,
    factory: goofi_sdk::node::NodeFactory,
    tier: &'static goofi_core::node::IsolationCell,
    len: i64,
    n: usize,
    warm: Duration,
) -> (goofi_graph::Graph, Vec<Uid>, Vec<OutputProbe>) {
    let (mut g, _) = goofi_bridge::fresh_graph(hub(), goofi_bridge::Clock::External, goofi_bridge::Clock::External).unwrap();
    fixtures::register(&mut g);
    // Every producer's rate cap is `vars.signal.default_ufreq`; the patch default measures 30 Hz.
    g.apply_variable_change("signal.default_ufreq", Some(goofi_core::Data::number(1e6)), None).unwrap();
    fixtures::register_dyn(&mut g, manifest, factory, tier);
    let src = g.create_node("_TestConst", None, "", None, None).unwrap();
    g.update_param(src, "constant", "value", goofi_core::Param::float(0.5, -1e9, 1e9)).unwrap();
    g.update_param(src, "constant", "length", goofi_core::Param::int(len, 1, 10_000_000)).unwrap();
    let mut nodes = Vec::new();
    let mut probes = Vec::new();
    for _ in 0..n {
        let node = g.create_node(manifest.type_name, None, "", None, None).unwrap();
        g.settle();
        probes.push(OutputProbe::open(&hub(), &g, node, "out"));
        g.add_link(src, "out", node, "data").unwrap();
        nodes.push(node);
    }
    let start = Instant::now();
    while start.elapsed() < warm {
        g.drain_status();
        std::thread::sleep(Duration::from_millis(1));
    }
    (g, nodes, probes)
}

/// The frames a second each node behind `probes` sustains over `window`, counted from
/// `meta["index"]` rather than from the frames a probe catches: a probe is latest-wins, one deep.
pub fn rate(g: &mut goofi_graph::Graph, probes: &[OutputProbe], what: &str, window: Duration) -> f64 {
    let index = |g: &mut goofi_graph::Graph, p: &OutputProbe| p.expect_frame(g, what).meta().index().unwrap_or(0);
    let first: Vec<u64> = probes.iter().map(|p| index(g, p)).collect();
    let t = Instant::now();
    std::thread::sleep(window);
    let emitted: u64 = probes.iter().zip(&first).map(|(p, start)| index(g, p).saturating_sub(*start)).sum();
    emitted as f64 / probes.len() as f64 / t.elapsed().as_secs_f64()
}
