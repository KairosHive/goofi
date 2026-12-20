//! The axum server: `/control` (JSON RPC, events, the document), `/data/<node>/<slot>` (ONE reduced
//! stream per slot), `/params/<node>`, `/term`, `/mcp` under `--mcp`, and the SPA compiled into the binary.

pub mod boot;
mod event;
mod txn;
pub use event::{Broadcaster, Event, EventText};
pub use txn::Txn;
pub use boot::{boot, Config, Manager};
pub mod autosave;
pub mod phrase;
pub mod text;
/// The control-plane document and its deltas — shape-agnostic.
pub mod doc;
mod drawing;
mod fsbrowse;
mod inspect;
mod mcp;
pub(crate) mod listen;
pub(crate) mod guest;
pub mod reach;
pub mod hide;
pub mod machines;
pub mod midi;
pub mod ops;
pub mod plugins;
mod origin;
mod patchfile;
pub mod presence;
pub mod share;
mod record;
pub mod reducer;
pub mod schemas;
pub mod orientation;
pub mod variables;
pub mod vocab;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, MutexGuard};
use goofi_supervisor::sync::Mutex;
use std::time::{Duration, Instant};

use goofi_core::node::{ScannedType, Stamp};
use goofi_core::indexmap::IndexMap;

/// How long a closing socket waits for the peer's own close before it drops the connection.
const FAREWELL: Duration = Duration::from_millis(250);


use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::{any, get, post};
use axum::Router;
use futures_util::{SinkExt, StreamExt};
use goofi_graph::archive::Fingerprint;
use goofi_graph::{Graph, Uid};
use serde_json::{json, Value};
use tokio::sync::broadcast;

/// The actor for a caller that names none — what a preview's drag is keyed by.
pub const DEFAULT_ACTOR: &str = "default";

/// Who is calling: the actor whose drag a preview belongs to, an opaque navigation `context` the
/// step keeps, a `label` that overrides the op's own, and a `group` token under which several
/// calls merge into one step.
#[derive(Clone, Debug, Default, serde::Deserialize)]
pub struct Caller {
    #[serde(default)]
    pub actor: String,
    #[serde(default)]
    pub context: Value,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub group: Option<String>,
    /// The door the call came through: the server's to set, from the listener that took it.
    #[serde(skip)]
    pub door: share::Door,
}

impl Caller {
    pub fn new(actor: &str) -> Caller {
        Caller { actor: actor.to_string(), ..Caller::default() }
    }

    /// A guest's call: the actor is the guest's own, whatever the request named.
    pub fn guest(guest: share::Guest) -> Caller {
        Caller { actor: guest.actor(), door: share::Door::Guest(guest), ..Caller::default() }
    }
}

/// The built SPA as it ships: a URL path, its bytes, and their gzip where the build kept one.
/// Empty when the crate was built without a frontend, which [`HEADLESS_BUILD`] says was asked for.
pub type Spa = &'static [(&'static str, &'static [u8], Option<&'static [u8]>)];
include!(concat!(env!("OUT_DIR"), "/spa.rs"));

/// The doors this server opens, decided once at start and never again.
#[derive(Clone, Copy, Debug, Default)]
pub struct Mode {
    /// The API alone: no app is served, and the layout group leaves the vocabulary.
    pub headless: bool,
    /// Serve `/mcp`. Off unless asked: a door with no auth that only an MCP client needs.
    pub mcp: bool,
}

#[derive(Clone)]
pub struct AppState {
    /// Where every slot, door and queue of this manager and its engines is found by name.
    pub hub: Arc<goofi_transport::Hub>,
    pub plugins: Arc<plugins::Plugins>,
    pub(crate) graph: Arc<Mutex<Graph>>,
    /// What this instance serves, one owner: the op table, the routes and the engines read it.
    pub mode: Mode,
    /// The patch `--load` named, opened before the first client connects.
    pub load: Option<PathBuf>,
    pub events: Broadcaster,
    pub instance_id: Arc<str>,
    /// The op rows THIS instance serves — headless leaves the layout group out.
    ops: Arc<Vec<ops::Row>>,
    /// The control-plane document every client replicates, re-projected from the graph after each
    /// successful op; its deltas ride the `events` channel.
    pub doc: Arc<Mutex<crate::doc::GraphDoc>>,
    /// Whether the patch has been mutated since it was last saved or loaded. Nothing persists it,
    /// so a fresh session starts clean.
    dirty: Arc<std::sync::atomic::AtomicBool>,
    /// One reduction per active (node, slot), fanned out to every viewer.
    pub reducers: reducer::SlotReducers,
    /// The patch's own producer: every variable's wire, written from the store.
    pub variables: Arc<variables::Variables>,
    /// The MIDI devices open on the bus, each writing its group through the store.
    pub midi: Arc<midi::Midi>,
    /// The browser device's mix on its way to the browsers.
    listen: listen::Listen,
    /// The state machines' thread, handed the settled model and every request.
    pub machines: Arc<machines::Driver>,
    /// Pulsed after every settle, for whoever derives its address from the graph: a `/data`
    /// socket re-asks which physical slot stands behind its port on the pulse, not on a clock.
    settled: Arc<tokio::sync::watch::Sender<u64>>,
    /// The live pairs the `/params` sockets read, filled off the graph lock by the status drain
    /// and the op tail, so a readout never takes it.
    live: Arc<LiveHub>,
    /// What the status beat last broadcast: each node's live pair and rate. A beat sends what
    /// moved since; a seed hands a new client this whole, so it is current at once.
    pub(crate) beat: Arc<Mutex<Readings>>,
    /// The one history of snapshots. Locked AFTER `graph`, BEFORE `doc`.
    pub history: Arc<Mutex<goofi_graph::History>>,
    /// Liveness policy for `/data` sockets, injectable so a test need not sit through a
    /// production-length deadline.
    pub data_liveness: DataLiveness,
    /// The node source roots beyond the patch's own, in precedence order: the shipped bundles, then
    /// each `--extra-nodes`. The patch's workspace is scanned last, and wins a name.
    pub roots: Vec<PathBuf>,
    /// The private node library `$GOOFI_HOME/.goofi/custom/`, the ONE root goofi writes into. It beats a
    /// shipped node and loses to the open patch's own file.
    pub custom: PathBuf,
    /// The one reader of node files: what every scan registers from.
    pub library: Arc<goofi_runtime::Library>,
    /// What the last scan found, by type name → the file's stamp: the baseline the next [`rescan`]
    /// diffs against, and the only list it removes from.
    node_index: Arc<Mutex<std::collections::BTreeMap<String, Seen>>>,
    /// The tree a `.gfi` packs and unpacks. Behind a lock because a LOAD replaces it while every
    /// handler holds its own clone of the state; `None` once the shutdown let it go.
    mount: Arc<Mutex<Option<Mount>>>,
    /// The workspace as it was last packed or unpacked — what [`AppState::is_dirty`] compares the
    /// live mount against. Re-taken at BOTH ends.
    workspace_baseline: Arc<Mutex<Fingerprint>>,
    /// Pulsed whenever what the autosave keeps may have moved: a settle, a dirty transition, a
    /// workspace file. The autosave parks on it; nothing polls.
    changed: Arc<goofi_core::node::DrainWaker>,
    /// Where the open patch lives on disk. Manager-owned rather than per tab, so it rides the
    /// snapshot every client connects with.
    save_path: Arc<Mutex<Option<String>>>,
    /// The bound address — ONE owner for every local base url: the session file's `/exec`
    /// url derives from it.
    bound: Arc<Mutex<std::net::SocketAddr>>,
    /// The session's harness plane: the agents this process spawned, and every other's.
    pub agents: Arc<goofi_agent::Agents>,
    /// The browsers in the patch right now, and where their pointers are.
    pub presence: Arc<Mutex<presence::Presence>>,
    /// The guest door, when the host opened one.
    pub share: share::Shared,
    /// The one recorder every engine's armed streams queue to. Whether it runs is RUNTIME —
    /// `record status` and the `record_changed` event carry it, never the document.
    pub recorder: Arc<goofi_record::Recorder>,
    /// Raised once, at shutdown: every worker of the manager's own reads it and leaves.
    stopping: Arc<goofi_transport::Halt>,
    /// The manager's own threads — the status drain, the tap follower, the autosave — closed at
    /// shutdown.
    pub scope: Arc<goofi_supervisor::scope::Scope>,
}

/// How a `/data` socket detects a dead-but-not-closed peer, which a socket with no traffic cannot
/// report on its own.
#[derive(Clone, Copy, Debug)]
pub struct DataLiveness {
    /// How often an otherwise-idle peer is probed with a WS Ping.
    pub ping_interval: Duration,
    /// How long an un-answered ping may stand before the peer is declared dead; several ping
    /// intervals, so a few lost round-trips do not disconnect a healthy viewer.
    pub pong_deadline: Duration,
    /// The longest one outgoing write may block: a NON-PARKING bound, not a liveness verdict.
    pub send_timeout: Duration,
}

impl DataLiveness {
    pub const DEFAULT: DataLiveness = DataLiveness {
        ping_interval: Duration::from_secs(10),
        pong_deadline: Duration::from_secs(30),
        send_timeout: Duration::from_secs(5),
    };
}

impl AppState {
    /// An instance named by `instance` — the binary's, which names it after the session it holds,
    /// so the id a shell sets `GOOFI_SESSION` to is the one `session status` answers.
    pub fn with_instance(hub: Arc<goofi_transport::Hub>, instance: String, mode: Mode, clock: Clock, render: Clock) -> Result<AppState, String> {
        // The runtime's caches are swept HERE, by the manager, before any engine
        // exists: a crash's part files, old versions.
        goofi_supervisor::session::sweep_runtime();
        autosave::sweep_dead();
        let events = Broadcaster::new(256);
        // Seeded BEFORE the baseline is taken, or the patch is dirty from boot, having written
        // the seed itself.
        let mount = Mount::new(hub.id())?;
        let dir = mount.path();
        orientation::seed(&dir);
        seed_skills(&dir);
        let workspace_baseline = goofi_graph::archive::fingerprint(&dir);
        // Project the INITIAL graph — no nodes, but the seeded system variables — so a client that
        // connects to a fresh backend has the current state at once.
        let (mut graph_val, recorder) = fresh_graph(hub.clone(), clock, render)?;
        graph_val.set_workspace(&dir);
        let mut doc = crate::doc::GraphDoc::new();
        doc.apply_projection(graph_val.projection());
        // On the plane before anything reads: the seeded system values are its first frames. Every
        // wire is named under the GRAPH's instance, the one its nodes' services carry.
        let variables = Arc::new(variables::Variables::new(hub.clone(), graph_val.instance()));
        graph_val.variables().set_plane(variables.clone());
        let midi = Arc::new(midi::Midi::new(graph_val.variable_store()));
        let listen = listen::Listen::new(audio_engine(&mut graph_val).outlet());
        let graph = Arc::new(Mutex::new(graph_val));
        recorder.set_engines(Arc::new(record::Engines(Arc::downgrade(&graph))));
        let (follow_tx, follow_rx) = std::sync::mpsc::channel();
        let (machines, machines_rx) = machines::Driver::new(&hub, &mut graph.lock());
        graph.lock().variable_store().lock().set_watch(machines.watch());
        let reducers = reducer::SlotReducers::new(hub.clone(), graph.clone(), follow_tx);
        let state = AppState {
            hub: hub.clone(),
            plugins: Arc::new(plugins::Plugins::default()),
            graph,
            events,
            instance_id: Arc::from(instance.as_str()),
            mode,
            load: None,
            ops: Arc::new(ops::table(mode)),
            doc: Arc::new(Mutex::new(doc)),
            dirty: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            reducers,
            variables,
            midi,
            listen,
            machines: Arc::new(machines),
            settled: Arc::new(tokio::sync::watch::channel(0).0),
            live: Arc::new(LiveHub::default()),
            beat: Arc::new(Mutex::new(Readings::default())),
            history: Arc::default(),
            data_liveness: DataLiveness::DEFAULT,
            roots: materialise_shipped(),
            custom: goofi_supervisor::layout::custom_nodes(),
            library: Arc::new(goofi_runtime::Library::new(None, None)),
            node_index: Arc::new(Mutex::new(Default::default())),
            mount: Arc::new(Mutex::new(Some(mount))),
            workspace_baseline: Arc::new(Mutex::new(workspace_baseline)),
            changed: Arc::new(goofi_core::node::DrainWaker::default()),
            save_path: Arc::new(Mutex::new(None)),
            bound: Arc::new(Mutex::new(([127, 0, 0, 1], 8000).into())),
            agents: Arc::new(goofi_agent::Agents::of(hub.id())),
            presence: Arc::new(Mutex::new(presence::Presence::default())),
            share: Arc::default(),
            recorder,
            stopping: Arc::new(goofi_transport::Halt::default()),
            scope: Arc::new(goofi_supervisor::scope::Scope::default()),
        };
        spawn_follower(state.clone(), follow_rx);
        machines::spawn(state.clone(), machines_rx);
        let (served, graph, stopping) = (state.variables.clone(), state.graph.clone(), state.stopping.clone());
        state.scope.spawn("goofi-variables", move || served.serve(&graph, &stopping));
        autosave::spawn(state.clone());
        spawn_midi(state.clone());
        let listen = state.listen.clone();
        state.scope.spawn("goofi-listen", move || listen.serve());
        Ok(state)
    }

    /// Release everything this manager holds, in the one safe order: agents, recording and
    /// plugins, the manager's workers, the engines, then the mount. The session is the process's.
    pub fn shutdown(&self) {
        if let Some(insist) = self.agents.reap_all() {
            insist();
        }
        self.stop_recording();
        self.stopping.stop();
        // Parked workers read the stop when they wake.
        self.changed.ring(0);
        self.variables.poke();
        self.midi.release_all();
        self.listen.close();
        self.scope.close(goofi_transport::SHUTDOWN_WAIT);
        self.reducers.stop_all(goofi_transport::SHUTDOWN_WAIT);
        self.graph.lock().shutdown();
        self.release_mount();
    }

    /// End the take, every file closed, and send the recorder's workers away.
    pub fn stop_recording(&self) {
        self.recorder.shutdown();
        self.plugins.stop();
    }

    /// Record the address this server actually bound — what `local_url` derives from.
    pub fn set_bound(&self, addr: std::net::SocketAddr) {
        *self.bound.lock() = addr;
    }

    /// The base URL a LOCAL client reaches this server at: loopback whenever loopback listens, else the
    /// bound address that `--bind` named.
    pub fn local_url(&self) -> String {
        let a = *self.bound.lock();
        match a.ip().is_unspecified() || a.ip().is_loopback() {
            true => format!("http://127.0.0.1:{}", a.port()),
            false => format!("http://{a}"),
        }
    }

    /// Where the open patch lives on disk, if anywhere.
    pub(crate) fn save_path(&self) -> Option<String> {
        self.save_path.lock().clone()
    }

    /// The graph under its lock: the harness's and the CLI's door for a READ. An op is the way
    /// to change it, and holds the lock through its tail.
    pub fn graph(&self) -> MutexGuard<'_, Graph> {
        self.graph.lock()
    }

    pub fn mount(&self) -> PathBuf {
        self.mount.lock().as_ref().map(Mount::path).unwrap_or_default()
    }

    /// A hold on the live mount: its directory stays while the hold does, whatever a load replaces.
    pub(crate) fn hold_mount(&self) -> Option<Mount> {
        self.mount.lock().clone()
    }

    /// Every node root OUTSIDE the open patch, in precedence order, each with the origin its types wear.
    /// The patch's own workspace is scanned after these and wins a shared name.
    pub fn node_roots(&self) -> Vec<(PathBuf, goofi_graph::Origin)> {
        let named = |d: &PathBuf| {
            goofi_graph::Origin::Root(d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
        };
        let mut roots: Vec<(PathBuf, goofi_graph::Origin)> =
            self.roots.iter().map(|d| (d.clone(), named(d))).collect();
        roots.extend(self.plugins.node_roots());
        roots.push((self.custom.clone(), goofi_graph::Origin::Custom));
        roots
    }

    /// Forget one workspace file in the unsaved-changes baseline, after a MOVE out of the mount. The
    /// `.gfi` still carries the file, so the unsaved dot must not rise for it.
    pub(crate) fn forget_baseline(&self, rel: &std::path::Path) {
        self.workspace_baseline.lock().remove(rel);
    }

    /// Drop the workspace mount, nonce directory and all, waiting HERE — what teardown wants,
    /// because nothing is waiting on teardown and a thread it left behind would not run.
    pub fn release_mount(&self) {
        if let Some(finish) = self.mount.lock().take().and_then(|mount| self.reclaim(mount)) {
            finish();
        }
    }

    /// Reclaim one mount: its harnesses leave FIRST, and the directory goes only once they are gone,
    /// because a harness holds it as its cwd. `None` says nothing had to be waited for.
    #[must_use]
    pub(crate) fn reclaim(&self, mount: Mount) -> Option<impl FnOnce() + Send + 'static> {
        let insist = self.agents.reap_all()?;
        Some(move || {
            insist();
            drop(mount);
        })
    }
}

/// A workspace mount: `<workspaces>/<session>/<nonce>/workspace`, with the nonce directory leased.
/// Shared, so a save packing the directory keeps it until the pack is done.
#[derive(Clone)]
pub(crate) struct Mount(Arc<goofi_supervisor::scope::PathLease>);

impl Mount {
    fn new(session: &str) -> Result<Mount, String> {
        let nonce = goofi_supervisor::session::workspace_dir(session).join(nonce_hex()?);
        let _ = std::fs::create_dir_all(nonce.join("workspace"));
        Ok(Mount(Arc::new(goofi_supervisor::scope::PathLease::new(nonce))))
    }

    pub(crate) fn path(&self) -> PathBuf {
        self.0.path().join("workspace")
    }
}

/// A 128-bit random name, hex — enough to keep two concurrent goofis from colliding.
pub(crate) fn nonce_hex() -> Result<String, String> {
    goofi_supervisor::session::nonce_hex(16)
}

/// Open the patch `--load` named, before the first client can connect. Nothing to do where none
/// was named.
pub fn open_load(state: &AppState) -> Result<(), String> {
    let Some(path) = state.load.as_deref() else { return Ok(()) };
    ops::session::load_file(state, path).map(|_| ())
}

/// Pack the patch to `target`: `manifest` beside the live workspace `mount`. Written to a temp
/// sibling and RENAMED, so a write that dies part-way leaves the previous `.gfi` standing.
pub fn save_archive(
    target: &std::path::Path,
    manifest: &str,
    mount: &std::path::Path,
    extra: &[(String, PathBuf)],
    overwrite: bool,
) -> Result<(), String> {
    // The mount's nonce directory is deleted when the patch closes, so a save into it saves into
    // nothing. Both sides go through `resolve`, or they disagree on what a path means.
    let owned = fsbrowse::resolve(&mount.parent().unwrap_or(mount).to_string_lossy());
    if std::path::Path::new(&fsbrowse::resolve(&target.to_string_lossy())).starts_with(&owned) {
        return Err("save failed: that folder is the patch's own temporary workspace".into());
    }
    // Suffix appended, not substituted, so the rename below stays within one filesystem.
    let tmp = PathBuf::from({
        let mut s = target.as_os_str().to_owned();
        s.push(format!(".tmp-{}", nonce_hex()?));
        s
    });
    let packed = goofi_graph::archive::write_gfi(&tmp, manifest, mount, extra)
        .and_then(|()| {
            if overwrite { std::fs::rename(&tmp, target) } else { std::fs::hard_link(&tmp, target) }
                .map_err(|e| format!("{}: {e}", target.display()))
        });
    let _ = std::fs::remove_file(&tmp);
    packed.map_err(|e| format!("save failed: {e}"))
}

/// The front half of a load, against a mount that is not yet live. It stops AT the manifest, because
/// the patch's node types must be registered before `load_doc` resolves the graph.
pub(crate) fn stage_load(
    mount: &std::path::Path,
    custom: &std::path::Path,
    source: &ops::session::Source,
) -> Result<(String, Option<String>, Option<PathBuf>), String> {
    use ops::session::Source;
    let mut recovered = None;
    let (content, from_path, unpacked) = match source {
        Source::Recover(dir) => {
            // A crash's autosave: the layout a `.gfi` unpacks to, already unpacked. Its home is the
            // patch's, so the save that follows lands where the lost session's would have.
            let dir = autosave::recovery(dir)?;
            let manifest = goofi_graph::archive::read_unpacked(&dir, mount)?;
            let home = autosave::home_of(&dir);
            recovered = Some(dir);
            (manifest, home, true)
        }
        Source::File { path, adopt } => {
            // Expand `~` exactly as the browser does — the two must agree on what a path means.
            let path = fsbrowse::resolve(path);
            let manifest = goofi_graph::archive::read_gfi(std::path::Path::new(&path), mount)?;
            (manifest, adopt.then_some(path), true)
        }
        Source::Inline(content) => (content.clone(), None, false),
        // The empty patch is a source like any other, so New cannot drift from Load.
        Source::Empty => (Graph::new(goofi_supervisor::session::fresh_id()?).serialize(), None, false),
    };
    // Only a workspace goofi minted empty is seeded: an archive has just unpacked the patch's OWN
    // workspace into `mount`, and goofi does not write into someone's patch.
    if unpacked {
        adopt_custom(mount, custom);
    } else {
        orientation::seed(mount);
    }
    // BOTH ways, unlike the orientation: a skill goofi GAINED since the save is added, absent-only, so
    // nothing of the patch's is touched.
    seed_skills(mount);
    Ok((content, from_path, recovered))
}

/// The API routes, unguarded. The ONLY caller is [`app`], because `Router::layer` wraps only what
/// is already on the router — a route added elsewhere would miss the [`origin`] guard.
fn routes(state: AppState) -> Router {
    Router::new()
        .route(
            "/control",
            any(|ws: WebSocketUpgrade, State(state): State<AppState>| async {
                ws.on_upgrade(move |socket| handle_control(socket, state, share::Door::Host, share::Ending::never()))
            }),
        )
        // One node's evaluated params, at a readout's pace — opened by whatever is DISPLAYING them.
        .route(
            "/params/{node}",
            any(|Path(node): Path<String>,
                 ws: WebSocketUpgrade,
                 State(state): State<AppState>| async {
                ws.on_upgrade(move |socket| handle_params(socket, state, node, share::Beat::none()))
            }),
        )
        // The browsers in the patch and their pointers; a tab is a peer while its socket is open.
        .route(
            "/presence",
            any(|ws: WebSocketUpgrade, State(state): State<AppState>| async {
                ws.on_upgrade(move |socket| async move { presence::handle(socket, &state.presence, None, share::Ending::never(), share::Beat::none()).await })
            }),
        )
        // The browser device's mix, as Opus or as PCM.
        .route(
            "/audio",
            any(|ws: WebSocketUpgrade, axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>, State(state): State<AppState>| async move {
                match listen::Codec::named(q.get("codec").map(String::as_str)) {
                    Some(codec) => ws.on_upgrade(move |socket| state.listen.clone().handle(socket, codec)),
                    None => axum::response::IntoResponse::into_response(axum::http::StatusCode::NOT_FOUND),
                }
            }),
        )
        // One stream per (node, slot): each connection sends its viewers' ViewSpecs inband.
        .route(
            "/data/{node}/{slot}",
            any(|Path((node, slot)): Path<(String, String)>,
                 ws: WebSocketUpgrade,
                 State(state): State<AppState>| async {
                ws.on_upgrade(move |socket| handle_data(socket, state, node, slot, share::Ending::never()))
            }),
        )
        .with_state(state.clone())
        .merge(host_routes(state))
}

/// The routes that reach the host rather than the graph. `/mcp` unasked answers 404 itself:
/// left out, the app's fallback would answer it with the page.
fn host_routes(state: AppState) -> Router {
    let mcp = match state.mode.mcp {
        true => post(mcp::endpoint),
        false => any(|| async { axum::http::StatusCode::NOT_FOUND }),
    };
    // The body limit is lifted: axum caps at 2 MB and a patch with a workspace is larger.
    let patch = get(patchfile::download).post(patchfile::upload).layer(axum::extract::DefaultBodyLimit::disable());
    // A spawned harness's terminal: binary frames are PTY bytes, text frames JSON control.
    let term = any(|Path(instance): Path<String>, ws: WebSocketUpgrade, State(state): State<AppState>| async {
        ws.on_upgrade(move |socket| handle_term(socket, state, instance))
    });
    Router::new()
        .route("/patch.gfi", patch)
        // The CLI's door: the same lines, parse and batch semantics as `goofi_exec`.
        .route("/exec", post(exec_endpoint))
        .route("/plugins/{id}/{*file}", get(plugins::asset))
        .route("/term/{instance}", term)
        .route("/mcp", mcp)
        .with_state(state)
}

/// How often the drained reports are broadcast — the event rate, distinct from the drain, which
/// is EVENT-WOKEN: a node's report notifies the waker, so nothing polls to discover one.
const BROADCAST_PERIOD: Duration = Duration::from_millis(500);

/// …and how often the drain refreshes the live pairs `/params` reads: a live value is a READOUT, and
/// on the health period a slider following an expression moved twice a second.
const LIVE_PERIOD: Duration = Duration::from_millis(50);

/// What a node measures of its own runs: its rate on its own pace, or the share of the frame a
/// node the graphics tick runs took.
#[derive(Clone, Copy)]
pub(crate) enum Measure {
    Rate(f64),
    FrameShare(f64),
}

impl Measure {
    fn of(g: &goofi_graph::Graph, uid: goofi_core::node::Uid) -> Option<Measure> {
        g.node_frame_share(uid).map(Measure::FrameShare).or_else(|| g.node_ufreq(uid).map(Measure::Rate))
    }

    fn json(self) -> Value {
        match self {
            Measure::Rate(hz) => json!({ "updates_per_second": hz }),
            Measure::FrameShare(share) => json!({ "frame_share": share }),
        }
    }

    /// Whether this is another kind of reading than `held`, or more than a percent off it.
    fn moved_from(self, held: Option<Measure>) -> bool {
        match (self, held) {
            (Measure::Rate(now), Some(Measure::Rate(was))) | (Measure::FrameShare(now), Some(Measure::FrameShare(was))) => {
                (now - was).abs() > 0.01 * was.abs().max(f64::EPSILON)
            }
            _ => true,
        }
    }
}

/// The runtime readings a status beat broadcasts, as last sent.
#[derive(Default)]
pub(crate) struct Readings {
    pub(crate) live: HashMap<String, Value>,
    pub(crate) measures: HashMap<String, Measure>,
}

impl Readings {
    /// Take on `live` and `measures`, answering the entries that moved: a node whose pair left
    /// the set goes as an empty pair, and a measure moves when it differs by more than a percent.
    fn advance(&mut self, live: HashMap<String, Value>, measures: HashMap<String, Measure>) -> (serde_json::Map<String, Value>, serde_json::Map<String, Value>) {
        let mut pairs = serde_json::Map::new();
        for (node, pair) in &live {
            if self.live.get(node) != Some(pair) {
                pairs.insert(node.clone(), pair.clone());
            }
        }
        for node in self.live.keys().filter(|n| !live.contains_key(*n)) {
            pairs.insert(node.clone(), json!({ "values": {}, "errors": {} }));
        }
        let mut stats = serde_json::Map::new();
        for (node, measure) in &measures {
            if measure.moved_from(self.measures.get(node).copied()) {
                stats.insert(node.clone(), measure.json());
                self.measures.insert(node.clone(), *measure);
            }
        }
        self.measures.retain(|n, _| measures.contains_key(n));
        self.live = live;
        (pairs, stats)
    }

    /// The whole beat as a seed carries it.
    pub(crate) fn snapshot(&self) -> (Value, Value) {
        let stats = self.measures.iter().map(|(n, measure)| (n.clone(), measure.json())).collect();
        (Value::Object(self.live.clone().into_iter().collect()), Value::Object(stats))
    }
}

/// One watch per node a `/params` socket displays, holding the node's last pair as the wire
/// carries it. A pair equal to the held one wakes nobody; a watch nobody reads is dropped.
#[derive(Default)]
pub(crate) struct LiveHub {
    watches: Mutex<HashMap<Uid, tokio::sync::watch::Sender<String>>>,
}

impl LiveHub {
    fn subscribe(&self, uid: Uid) -> tokio::sync::watch::Receiver<String> {
        self.watches.lock().entry(uid).or_insert_with(|| tokio::sync::watch::channel(String::new()).0).subscribe()
    }

    /// Restate every displayed node's pair from the graph as it stands.
    fn fill(&self, g: &Graph) {
        let mut watches = self.watches.lock();
        watches.retain(|_, w| w.receiver_count() > 0);
        for (uid, w) in watches.iter() {
            let text = live_pair(g, *uid).to_string();
            w.send_if_modified(|held| if *held == text { false } else { *held = text; true });
        }
    }
}

/// The log's sequence number, pushed by the log on every record: what a `/control` socket parks
/// on for its next batch. Process-wide, as the log is.
fn logged() -> &'static tokio::sync::watch::Sender<u64> {
    static LOGGED: std::sync::OnceLock<tokio::sync::watch::Sender<u64>> = std::sync::OnceLock::new();
    LOGGED.get_or_init(|| {
        let tx = tokio::sync::watch::channel(0).0;
        let pusher = tx.clone();
        let _ = goofi_supervisor::log::set_listener(move |seq| { pusher.send_replace(seq); });
        tx
    })
}

/// The status drain: take every node's reports, apply them, and broadcast their events. It sets
/// dirty only for a node that changed its own state, and FORGETS a uid on removal so a stale error
/// cannot outlive its node.
pub fn spawn_workers(state: &AppState) {
    let state = state.clone();
    state.scope.clone().spawn("goofi-status-drain", move || {
        let waker = state.graph.lock().drain_waker();
        // A node's stage changes on its own thread, with no RPC to ride on. It carries the error
        // too, because a facade HAS health and never reports one.
        let mut last: HashMap<String, NodeState> = HashMap::new();
        let mut broadcast = goofi_supervisor::timing::Pace::new(BROADCAST_PERIOD);
        let mut live = goofi_supervisor::timing::Pace::new(LIVE_PERIOD);
        let mut held = ops::host::Held::new(&state.agents);
        let mut last_roster = held.roster(&state.agents);
        loop {
            // Parked until a report lands or a pace comes due — pacing, not polling.
            waker.wait_until(broadcast.next().min(live.next()));
            if state.stopping.stopped() {
                return;
            }
            let due = broadcast.due();
            let (edits, collected) = {
                let mut g = state.graph.lock();
                // Readers derive from settled state: a drain that moved none owes them no wake.
                let epoch = g.epoch();
                let was = epoch.load(std::sync::atomic::Ordering::Acquire);
                let staged = g.drain_status();
                if staged || epoch.load(std::sync::atomic::Ordering::Acquire) != was {
                    state.settled_now();
                }
                if live.due() {
                    state.live.fill(&g);
                    live.reset();
                }
                let edits = g.take_edits();
                (edits, if !due {
                    None
                } else {
                    // Options are the one thing a node reports that the doc has no field for, so
                    // this echo is the only way they reach a client.
                    let refreshed = g.take_refreshed();
                    let g = &*g;
                    let mut measures: Vec<(String, Measure)> = Vec::new();
                    let mut stages: Vec<(String, bool, NodeState)> = Vec::new();
                    let leaves = g.node_uids();
                    for u in g.all_uids() {
                        let hex = u.to_hex();
                        if let Some(measure) = Measure::of(g, u) {
                            measures.push((hex.clone(), measure));
                        }
                        let err = g.last_error(u).map(str::to_string);
                        // The tier rides the TRANSITION channel, not the snapshot alone: a node
                        // added after connecting is in no snapshot, and a demotion changes it live.
                        let tier = g.node_tier(u).map(goofi_core::node::Isolation::as_str);
                        stages.push((hex, leaves.contains(&u), (g.node_generation(u), g.node_stage(u), err, tier)));
                    }
                    let refreshed: Vec<Event> = refreshed
                        .into_iter()
                        .filter(|(uid, _)| leaves.contains(uid))
                        .map(|(uid, key)| {
                            param_state_update(g, uid, &[(&key.group, &key.name)])
                        })
                        .collect();
                    Some((measures, stages, refreshed, live_pairs(g)))
                })
            };
            // A knob turned in a plugin's own window is authoring, and enters by the door every
            // other author uses — its own actor, so a tab's undo never takes a window's edit.
            let (authored, projected): (Vec<_>, Vec<_>) = edits.into_iter().partition(|e| e.origin == goofi_core::node::Origin::Authored);
            for e in authored {
                let payload = json!({ "node": e.uid.to_hex(), "param": format!("{}/{}", e.key.group, e.key.name), "value": goofi_graph::param_value_json(&e.value) });
                let _ = state.call("node param edit", payload, "editor");
            }
            // What a plugin's own state holds is shown, never authored: no step to undo, and the
            // patch changes only when the plugin changed it, not when a load restored it.
            if !projected.is_empty() {
                let mut changed = false;
                let mut g = state.graph.lock();
                for e in projected {
                    let moved = g.project_param(e.uid, &e.key, e.value).unwrap_or(false);
                    changed |= moved && e.origin == goofi_core::node::Origin::Changed;
                }
                let (doc, projection) = settle_and_project(&state, &mut g);
                drop(g);
                let outbox: Vec<Event> = if changed { state.set_dirty(true).into_iter().collect() } else { Vec::new() };
                reconcile_and_broadcast(&state, doc, projection, outbox);
            }
            let Some((measures, stages, refreshed, live)) = collected else { continue };
            // From NOW, not the deadline just passed: a worker held off the lock owes no burst of
            // catch-up broadcasts.
            broadcast.reset();
            // The harness plane is the session's, not this process's: an instance another process
            // spawned, or one of its own that exited, shows up here.
            let roster = held.roster(&state.agents);
            if roster != last_roster {
                state.events.send(Event::HarnessChanged(roster.clone()));
                last_roster = roster;
            }
            for ev in refreshed {
                state.events.send(ev);
            }
            // A running recording re-announces itself on this beat: its elapsed time and buffer
            // health advance with no op to ride on.
            if state.recorder.running() {
                state.events.send(ops::record::record_changed(&state));
            }
            // What moved since the last beat, each node's pair whole; a new client is seeded with
            // the beat itself, so nothing here is a delta it had to have heard.
            let (pairs, stats) = state.beat.lock().advance(live.into_iter().collect(), measures.into_iter().collect());
            if !pairs.is_empty() {
                state.events.send(Event::ParamValues { nodes: Value::Object(pairs) });
            }
            if !stats.is_empty() {
                state.events.send(Event::NodeStats { stats: Value::Object(stats) });
            }
            last.retain(|h, _| stages.iter().any(|(s, ..)| s == h));
            for (node, leaf, now) in stages {
                let prev = last.get(&node);
                if prev == Some(&now) {
                    continue;
                }
                // The console is a transcript of REPORTS from a node that runs; a rebirth at a uid
                // is a transition whatever its predecessor last said.
                if leaf && prev.map_or(now.2.is_some(), |p| p.0 != now.0 || p.2 != now.2) {
                    if let Some(text) = &now.2 {
                        goofi_supervisor::log::record(goofi_supervisor::log::Source { component: "node".into(), node: Some(node.clone()) }, goofi_supervisor::log::Level::Error, None, text.clone());
                    }
                }
                let ev =
                    json!({ "node": &node, "stage": now.1, "error": &now.2, "runtime": now.3 });
                state.events.send(Event::NodeStage(ev));
                last.insert(node, now);
            }
        }
    });
}

/// What every node with a live source is producing and failing with. A node with neither is left
/// out: the DOCUMENT says its params are constants.
fn live_pairs(g: &Graph) -> Vec<(String, Value)> {
    g.all_uids()
        .into_iter()
        .filter(|u| g.driven(*u) || !g.param_errors(*u).is_empty())
        .map(|u| (u.to_hex(), live_pair(g, u)))
        .collect()
}

/// One node's pair: its driven params' values and errors, both maps WHOLE, so a param a map no
/// longer names was withdrawn or cleared.
fn live_pair(g: &Graph, uid: Uid) -> Value {
    json!({
        "values": schemas::expression_value_map(g, uid),
        "errors": schemas::param_error_map(g, uid),
    })
}

/// What the state sweep diffs per node: generation, stage, last error, and the tier it runs on.
/// A change in any of them is one `node_stage` event.
type NodeState = (u64, &'static str, Option<String>, Option<&'static str>);

/// The full router, optionally serving the SPA on the fallback; `dev_routes` opens `/dev/*`. The
/// [`origin`] guard goes on LAST, so it wraps every route, the WebSocket upgrades included.
pub fn app(state: AppState, spa: Spa, dev_routes: bool) -> Router {
    let base = routes(state);
    let served = if spa.is_empty() {
        base
    } else {
        // The host's page runs only its own scripts: a string a guest or a pasted patch wrote that
        // reaches the page as markup cannot run. Its sockets, images and frames stay open: a
        // plugin's UI may reach a service of its own.
        let policy = axum::http::HeaderValue::from_str(&host_csp(spa)).expect("a CSP is a header value");
        base.fallback(move |uri: axum::http::Uri, headers: axum::http::HeaderMap| {
            let policy = policy.clone();
            async move {
                let mut res = serve_spa_file(spa, uri, headers, dev_routes).await;
                res.headers_mut().insert(axum::http::header::CONTENT_SECURITY_POLICY, policy);
                res
            }
        })
    };
    served.layer(axum::middleware::from_fn(origin::guard))
}

/// One embedded file, or the page itself for anything else: the client router owns every route
/// under `/`, so an unknown path is one of ITS routes and not a 404.
pub(crate) async fn serve_spa_file(spa: Spa, uri: axum::http::Uri, headers: axum::http::HeaderMap, dev_routes: bool) -> Response {
    use axum::http::{header, HeaderValue};
    // The client router owns unknown paths, so withholding a dev route means refusing it HERE —
    // handing back the page would let the router mount it anyway.
    if !dev_routes && uri.path().starts_with("/dev/") {
        return axum::response::IntoResponse::into_response((
            axum::http::StatusCode::NOT_FOUND,
            "development routes are off — start with --debug (or GOOFI_DEBUG=1) to open them",
        ));
    }
    let path = uri.path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    let file = |name: &str| spa.iter().find(|(p, _, _)| *p == name);
    // The build names a file under `IMMUTABLE` by its content, so a browser can keep it for ever.
    // The page that stands in for an unknown path is never such a file, whatever the path asked.
    let (&(name, body, gzip), cache) = match file(path) {
        Some(found) if path.starts_with(IMMUTABLE) => (found, "public, max-age=31536000, immutable"),
        Some(found) => (found, "no-cache"),
        None => match file("index.html") {
            Some(page) => (page, "no-cache"),
            None => return axum::response::IntoResponse::into_response(
                (axum::http::StatusCode::NOT_FOUND, "no frontend build")),
        },
    };
    let packed = gzip.filter(|_| takes_gzip(&headers));
    let mut response = axum::response::IntoResponse::into_response((
        [(header::CONTENT_TYPE, content_type(name)), (header::CACHE_CONTROL, cache)],
        packed.unwrap_or(body),
    ));
    if gzip.is_some() {
        response.headers_mut().insert(header::VARY, HeaderValue::from_static("accept-encoding"));
    }
    if packed.is_some() {
        response.headers_mut().insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    }
    response
}

/// Where the frontend build puts the files it names by their content.
const IMMUTABLE: &str = "_app/immutable/";

/// Whether the request's `Accept-Encoding` lists gzip, and not at a weight of zero.
fn takes_gzip(headers: &axum::http::HeaderMap) -> bool {
    let listed = headers.get_all(axum::http::header::ACCEPT_ENCODING).iter().filter_map(|v| v.to_str().ok());
    listed.flat_map(|v| v.split(',')).any(|coding| {
        let mut parts = coding.split(';').map(str::trim);
        let named = parts.next().is_some_and(|name| name.eq_ignore_ascii_case("gzip"));
        named && !parts.any(|p| p.strip_prefix("q=").and_then(|q| q.parse::<f32>().ok()) == Some(0.0))
    })
}

/// The types the built bundle contains, plus what a `static/` asset may add; anything else is
/// served as bytes.
fn content_type(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "txt" => "text/plain; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

pub fn serve_app(
    listener: tokio::net::TcpListener,
    state: AppState,
    spa: Spa,
    dev_routes: bool,
) -> impl std::future::Future<Output = std::io::Result<()>> {
    // The guest door serves the same app, when the host opens one: handed over at the call, not at
    // the first poll, so a share opened next cannot find it missing.
    state.share.set_spa(spa);
    async move {
        // Every reply and delta goes out at once: a frame held back for a delayed ACK is lag.
        use axum::serve::ListenerExt;
        let listener = listener.tap_io(|tcp| {
            let _ = tcp.set_nodelay(true);
        });
        axum::serve(listener, app(state, spa, dev_routes)).await
    }
}

/// The content security policy a page is served under: scripts only from this origin and the
/// app's own inline bootstrap, by hash; sockets only back to `origin`; never framed.
pub(crate) fn csp(spa: Spa, origin: Option<&str>) -> String {
    let scripts = inline_scripts(spa);
    let sockets = origin
        .map(|o| match (o.strip_prefix("https://"), o.strip_prefix("http://")) {
            (Some(host), _) => format!(" wss://{host}"),
            (None, Some(host)) => format!(" ws://{host}"),
            _ => String::new(),
        })
        .unwrap_or_default();
    format!(
        "default-src 'none'; script-src 'self'{scripts} 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; \
         img-src 'self' data: blob:; font-src 'self' data:; media-src 'self' blob:; worker-src 'self' blob:; \
         connect-src 'self'{sockets}; manifest-src 'self'; frame-src 'none'; frame-ancestors 'none'; \
         base-uri 'none'; form-action 'none'; object-src 'none'"
    )
}

/// The host's own page's policy: scripts from this origin and the app's inline bootstrap alone,
/// no plugin objects, no `<base>` that would move where scripts load from.
pub(crate) fn host_csp(spa: Spa) -> String {
    format!("script-src 'self'{} 'wasm-unsafe-eval'; object-src 'none'; base-uri 'none'", inline_scripts(spa))
}

/// Each inline `<script>` body of the app's page, hashed as the browser hashes it: its exact text.
fn inline_scripts(spa: Spa) -> String {
    use base64::Engine;
    use sha2::Digest;
    let page = spa.iter().find(|(p, _, _)| *p == "index.html").map(|(_, body, _)| String::from_utf8_lossy(body)).unwrap_or_default();
    let mut scripts = String::new();
    let mut rest = &*page;
    while let Some(open) = rest.find("<script>") {
        let body = &rest[open + "<script>".len()..];
        let Some(close) = body.find("</script>") else { break };
        let hash = base64::engine::general_purpose::STANDARD.encode(sha2::Sha256::digest(&body.as_bytes()[..close]));
        scripts.push_str(&format!(" 'sha256-{hash}'"));
        rest = &body[close..];
    }
    scripts
}

include!(concat!(env!("OUT_DIR"), "/shipped.rs"));
include!(concat!(env!("OUT_DIR"), "/skills.rs"));

/// Where a workspace keeps the skills an agent spawned into it can read.
pub const SKILLS_DIR: &str = "skills";

/// Lay every shipped skill DIRECTORY into `mount/skills/`, absent-only, so the patch's own skills stay.
/// Called BEFORE the workspace baseline is taken, or goofi's own seeding dirties the patch.
pub fn seed_skills(mount: &std::path::Path) {
    let root = mount.join(SKILLS_DIR);
    for (rel, bytes) in SHIPPED_SKILLS {
        let Some((skill, _)) = rel.split_once('/') else { continue };
        if root.join(skill).exists() {
            continue;
        }
        let at = root.join(rel);
        if let Some(dir) = at.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(at, bytes);
    }
}

/// The shipped bundles, written once into the runtime, keyed by the embed's content, beside the
/// artifacts goofi's build made, so a shipped node loads with no toolchain.
fn materialise_shipped() -> Vec<PathBuf> {
    let runtime = goofi_supervisor::layout::runtime();
    let tree = runtime.shipped().join(SHIPPED_KEY);
    let mut roots = Vec::new();
    for (rel, bytes) in SHIPPED_SOURCES {
        goofi_build::write_if_changed(&tree.join(rel), bytes);
        let bundle = tree.join(rel.split('/').next().unwrap_or(rel));
        if !roots.contains(&bundle) {
            roots.push(bundle);
        }
    }
    let base = runtime.build();
    for (key, file, bytes) in SHIPPED_ARTIFACTS {
        let _ = goofi_build::place(&base.join("out").join(key).join(file), bytes);
    }
    roots
}

/// Every private-library file the patch's own nodes need, as a workspace-relative slash path and
/// the file behind it — what a `.gfi` carries, so it opens where no such library exists.
pub fn bundled_custom(state: &AppState, g: &Graph) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    for uid in g.node_uids() {
        let Some(ty) = g.node_type(uid) else { continue };
        if g.origin(&ty) != Some(&goofi_graph::Origin::Custom) {
            continue;
        }
        let (Some(engine), bare) = goofi_core::node::split_type_id(&ty) else { continue };
        let Some(path) = state.library.find(&state.custom, bare, engine) else { continue };
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        let rel = format!("{}/{name}", goofi_core::node::folder_of(engine));
        if !out.iter().any(|(at, _)| *at == rel) {
            out.push((rel, path));
        }
    }
    out
}

/// Drop the copies a `.gfi` carried that the private library already holds BYTE FOR BYTE, so the
/// library keeps the one copy. One that DIFFERS stays, and wins the name as any patch file does.
fn adopt_custom(mount: &std::path::Path, custom: &std::path::Path) {
    let Ok(folders) = std::fs::read_dir(mount) else { return };
    for folder in folders.filter_map(Result::ok).map(|e| e.path()).filter(|p| goofi_core::node::engine_of_folder(p).is_some()) {
        let Ok(carried) = std::fs::read_dir(&folder) else { continue };
        for theirs in carried.filter_map(Result::ok).map(|e| e.path()).filter(|p| goofi_core::node::type_name_of(p).is_some()) {
            let Some(name) = theirs.file_name() else { continue };
            if let (Ok(a), Ok(b)) = (std::fs::read(custom.join(name)), std::fs::read(&theirs)) {
                if a == b {
                    let _ = std::fs::remove_file(&theirs);
                }
            }
        }
    }
}

/// Every folder a scan reads, in precedence order: the roots outside the patch, then the
/// patch's own workspace, whose node wins a shared name.
fn scan_dirs(state: &AppState, engines: &[&'static str], patch: &std::path::Path) -> Vec<(PathBuf, goofi_graph::Origin)> {
    let workspace = engines.iter().map(|id| (patch.join(goofi_core::node::folder_of(id)), goofi_graph::Origin::Patch));
    state.node_roots().into_iter().chain(workspace).collect()
}

/// Everything a scan would wait on, done BEFORE the graph lock is taken: every `.rs` node file
/// is built and every `.py` file probed, for the caller who asked.
pub fn prebuild(state: &AppState, patch: &std::path::Path) {
    let engines = state.graph.lock().engine_ids();
    let dirs: Vec<PathBuf> = scan_dirs(state, &engines, patch).into_iter().map(|(dir, _)| dir).collect();
    state.library.prepare(&dirs);
}

/// A graph with every engine this machine has, and the one recorder its armed outputs queue to.
pub fn fresh_graph(hub: Arc<goofi_transport::Hub>, clock: Clock, render: Clock) -> Result<(Graph, Arc<goofi_record::Recorder>), String> {
    let mut g = Graph::new(goofi_supervisor::session::fresh_id()?);
    let recorder = Arc::new(goofi_record::Recorder::new(g.time(), hub.clone()));
    let signal = goofi_signal::SignalEngine::new(hub.clone(), g.instance().to_string(), g.time(), g.drain_waker());
    g.register_engine(Box::new(signal));
    g.register_engine(Box::new(goofi_audio::AudioEngine::new(hub.clone(), g.instance().to_string(), g.time(), g.drain_waker(), clock)?));
    match goofi_graphics::GraphicsEngine::open(hub, g.instance().to_string(), g.time(), g.drain_waker(), render, recorder.running_flag()) {
        Ok(engine) => g.register_engine(Box::new(engine)),
        Err(why) => goofi_supervisor::log::record(goofi_supervisor::log::Source::component("bridge"), goofi_supervisor::log::Level::Error, None, format!("graphics: {why}; this machine renders no shaders")),
    }
    Ok((g, recorder))
}

/// The graphics engine registered in `g`, or nothing where no GPU adapter answered.
pub fn try_graphics_engine(g: &mut Graph) -> Option<&mut goofi_graphics::GraphicsEngine> {
    g.engine_mut("graphics").and_then(|e| e.as_any_mut().downcast_mut())
}

pub use goofi_supervisor::timing::Clock;

/// The audio engine registered in `g` — its external clock is the concrete door a test drives.
pub fn audio_engine(g: &mut Graph) -> &mut goofi_audio::AudioEngine {
    g.engine_mut("audio").and_then(|e| e.as_any_mut().downcast_mut()).expect("the audio engine is registered")
}

/// One output slot's data service name — the resolver over the graph's own birth facts, a
/// variable's under the variables producer. Also the `/data` plane's subscribe address.
pub fn output_service_of(g: &Graph, uid: goofi_graph::Uid, slot: &str) -> String {
    let base = match uid {
        Uid::VARIABLES => goofi_transport::variables_base(g.instance()),
        uid => goofi_transport::service_base(g.instance(), uid, g.node_generation(uid)),
    };
    goofi_transport::output_service(&base, slot)
}

/// Whether anything produces `(uid, slot)` right now: a running node, or a variable the patch holds.
pub(crate) fn producer_alive(g: &Graph, uid: Uid, slot: &str) -> bool {
    match uid {
        Uid::VARIABLES => g.variables().contains(slot),
        uid => g.manifest(uid).is_some(),
    }
}

/// Every node type name visible in the catalog — all engines' libraries plus the unavailable
/// overlay, `_`-prefixed test nodes hidden.
pub fn catalog_type_names(g: &Graph) -> Vec<String> {
    g.library_entries()
        .into_iter()
        .filter(|(_, l)| !l.manifest.type_name.starts_with('_'))
        .map(|(engine, l)| goofi_core::node::qualify(engine, l.manifest.type_name))
        .chain(g.unavailable_types().map(|(name, _)| name.to_string()))
        .collect()
}

/// The root a name was found under (none for an engine's own types) and that file's stamp: a copy
/// that keeps its source's mtime is still another file.
type Seen = (Option<PathBuf>, Option<Stamp>);

/// What a [`rescan`] changed, for the caller that asked.
#[derive(Default)]
pub struct ScanDiff {
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
}

/// Re-derive the registry from the roots that exist NOW, patch last so its node wins a name. The
/// previous scan is the baseline, so this answers a DIFF and removes only what it registered.
pub fn rescan(
    state: &AppState,
    g: &mut Graph,
    patch: &std::path::Path,
) -> (ScanDiff, Vec<ScannedType>) {
    let mut found: std::collections::BTreeMap<String, Seen> = Default::default();
    let mut origins: std::collections::HashMap<String, goofi_graph::Origin> = Default::default();
    let mut outcomes = Vec::new();
    for (root, origin) in scan_dirs(state, &g.engine_ids(), patch) {
        let files = state.library.read(&root);
        for t in g.scan_root(&root, &files) {
            origins.insert(t.type_name.clone(), origin.clone());
            found.insert(t.type_name.clone(), (Some(root.clone()), t.stamp));
            outcomes.push(t);
        }
    }
    goofi_supervisor::progress::report("Scanning installed plugins (cached results are reused)");
    for t in g.scan_own() {
        origins.insert(t.type_name.clone(), goofi_graph::Origin::Plugin);
        found.insert(t.type_name.clone(), (None, t.stamp));
        outcomes.push(t);
    }
    g.set_type_origins(origins);

    let mut prev = state.node_index.lock();
    let mut diff = ScanDiff::default();
    for (name, seen) in &found {
        match prev.get(name) {
            None => diff.added.push(name.clone()),
            Some(before) if before != seen => diff.changed.push(name.clone()),
            Some(_) => {}
        }
    }
    diff.removed = prev.keys().filter(|n| !found.contains_key(*n)).cloned().collect();
    for name in &diff.removed {
        g.remove_type(name);
    }
    *prev = found;
    (diff, outcomes)
}

/// Restart every live instance of a type whose file changed, so an edit reaches the nodes already
/// on the canvas. NOT part of [`rescan`], whose graph may be about to be replaced by a load.
pub(crate) fn restart_changed(g: &mut Graph, diff: &ScanDiff) {
    for uid in g.node_uids() {
        if g.node_type(uid).is_some_and(|t| diff.changed.contains(&t)) {
            let _ = g.restart_node(uid);
        }
    }
}

/// `POST /exec {commands, actor, style, width}`: the CLI's door, with the MCP tool's parse and
/// batch semantics. Each entry answers its JSON and its text in the style the body asks for
/// (`human` at `width` columns, else compact); a refusal is one `{error}`.
async fn exec_endpoint(State(state): State<AppState>, body: String) -> Response {
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    let Ok(req) = serde_json::from_str::<Value>(&body) else {
        return (StatusCode::BAD_REQUEST, axum::Json(json!({ "error": "the body is JSON: {commands, actor}" })))
            .into_response();
    };
    let lines = phrase::command_lines(&req);
    let actor = req["actor"].as_str().unwrap_or(DEFAULT_ACTOR).to_string();
    let style = text::Style::from_request(&req);
    let ran = blocking(&state, move |state| Ok(phrase::exec_lines(state, &lines, &actor))).await;
    match ran {
        Ok(Ok(results)) => {
            let entries: Vec<Value> = results
                .iter()
                .map(|r| json!({ "result": r, "text": phrase::render(r, &style) }))
                .collect();
            axum::Json(json!({ "results": entries })).into_response()
        }
        // A refusal is laid out for the reader's style too; a task that died is the one bare line.
        Ok(Err(refusal)) => {
            (StatusCode::BAD_REQUEST, axum::Json(json!({ "error": refusal.render(&style) }))).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, axum::Json(json!({ "error": e }))).into_response(),
    }
}

/// Run `work` off the async workers: a batch, a pack or a load holds the graph for seconds, and
/// the sockets must keep being polled meanwhile.
pub(crate) async fn blocking<T: Send + 'static>(state: &AppState, work: impl FnOnce(&AppState) -> Result<T, String> + Send + 'static) -> Result<T, String> {
    let state = state.clone();
    tokio::task::spawn_blocking(move || work(&state)).await.unwrap_or_else(|e| Err(unfinished(e)))
}

/// What a caller is told when the task that ran its op unwound.
fn unfinished(e: tokio::task::JoinError) -> String {
    format!("the op did not finish: {e}")
}

/// Seed (or re-seed) a control socket: the hello snapshot, then the whole document; false when a
/// send fails. The filesystem reads happen BEFORE the graph lock, which the status drain waits on.
async fn seed(tx: &mut futures_util::stream::SplitSink<WebSocket, Message>, state: &AppState, door: share::Door) -> bool {
    let unsaved = state.is_dirty();
    let saved_at = state.save_path();
    let roster = ops::host::roster(&state.agents, goofi_agent::Agents::offered());
    let hello = {
        let g = state.graph.lock();
        let mut snap = schemas::snapshot(&g, state, true, unsaved, saved_at.as_deref(), roster);
        // A lag may have dropped a `node_types` event, so a re-seed carries the palette too.
        snap["node_types"] = schemas::catalog_types(&g, schemas::Detail::Palette);
        // The history outlives every socket: a reload finds the undo where it left it.
        snap["history"] = state.history_labels();
        if let Some(guest) = door.guest() {
            guest::redact_hello(state, &mut snap, guest);
        }
        Event::Hello(snap).text()
    };
    let doc = match door.guest() {
        None => {
            let doc = state.doc.lock();
            Event::DocState { v: doc.version(), doc: doc.to_json() }.text()
        }
        // A guest is seeded with its own copy, every hidden node a box.
        Some(_) => match state.share.guest_doc() {
            Some((v, doc)) => Event::DocState { v, doc }.text(),
            None => return false,
        },
    };
    tx.send(Message::Text(hello.into())).await.is_ok() && tx.send(Message::Text(doc.into())).await.is_ok()
}

/// The least time between two log batches on one control socket.
const LOG_PACE: std::time::Duration = std::time::Duration::from_millis(100);

/// The most requests one control socket holds behind the op in flight; one more is refused.
const QUEUE: usize = 1024;

pub(crate) async fn handle_control(socket: WebSocket, state: AppState, door: share::Door, mut ending: share::Ending) {
    let (mut tx, mut rx) = socket.split();

    // Subscribe BEFORE snapshotting the document: in the other order a peer's edit lands in
    // neither, and the replica desyncs silently. A re-delivery is read as stale and skipped.
    let mut events = state.events.subscribe();

    if !seed(&mut tx, &state, door).await {
        return;
    }
    // The host's log is the host's: a guest is sent none of it.
    let guest = door.guest();

    // The log so far, then a batch per push; nothing ticks for one.
    let mut logged = logged().subscribe();
    let mut log_cursor = None;
    let send_logs = |cursor: &mut Option<u64>| -> Option<String> {
        let batch = goofi_supervisor::log::since(*cursor);
        if *cursor == Some(batch.cursor) {
            return None;
        }
        *cursor = Some(batch.cursor);
        match serde_json::to_value(batch) {
            Ok(payload) => Some(Event::Logs(payload).text()),
            Err(e) => {
                goofi_supervisor::log::record(goofi_supervisor::log::Source::component("bridge"), goofi_supervisor::log::Level::Error, None, format!("the log batch does not serialize: {e}"));
                None
            }
        }
    };
    if let Some(logs) = send_logs(&mut log_cursor).filter(|_| guest.is_none()) {
        if tx.send(Message::Text(logs.into())).await.is_err() {
            return;
        }
    }
    // A line that repeats every process call pushes thousands of times a second; send one batch per pace.
    let (mut log_owed, mut log_due) = (false, tokio::time::Instant::now());
    // The op in flight, run off this task: a load builds nodes for seconds, and the log lines
    // and events it raises meanwhile must reach the client that asked. One at a time, in order.
    // Beside it, the request's id: a task that died has no reply of its own to carry it.
    let mut pending: Option<(Value, tokio::task::JoinHandle<Option<String>>)> = None;
    // What arrived while one ran, in order; a preview waiting here is replaced by a newer one of
    // its key, so a drag never replays the sizes it went through.
    let mut queue: std::collections::VecDeque<Request> = std::collections::VecDeque::new();
    // Whose socket this is: the last actor it presented, whose drags in flight end with it.
    let mut actor = DEFAULT_ACTOR.to_string();
    let mut beat = state.share.beat(door);
    loop {
        if pending.is_none() {
            if let Some(req) = queue.pop_front() {
                let (state, id) = (state.clone(), req.id.clone());
                pending = Some((id, tokio::task::spawn_blocking(move || dispatch(&state, req))));
            }
        }
        tokio::select! {
            _ = ending.wait() => break,
            _ = beat.tick() => {
                if tx.send(Message::Ping(Default::default())).await.is_err() {
                    break;
                }
            },
            pushed = logged.changed(), if !log_owed && guest.is_none() => {
                if pushed.is_err() {
                    break;
                }
                log_owed = true;
            },
            _ = tokio::time::sleep_until(log_due), if log_owed => {
                log_owed = false;
                log_due = tokio::time::Instant::now() + LOG_PACE;
                if let Some(logs) = send_logs(&mut log_cursor) {
                    if tx.send(Message::Text(logs.into())).await.is_err() {
                        break;
                    }
                }
            },
            replied = async { (&mut pending.as_mut().unwrap().1).await }, if pending.is_some() => {
                let id = pending.take().map(|(id, _)| id);
                // An op whose task died is answered as one that failed: the caller waits on the
                // reply that carries its id, and nothing else ends that wait.
                let reply = match replied {
                    Ok(reply) => reply,
                    Err(e) => id.filter(Value::is_number).map(|id| json!({ "id": id, "error": unfinished(e) }).to_string()),
                };
                if let Some(reply) = reply {
                    if tx.send(Message::Text(reply.into())).await.is_err() {
                        break;
                    }
                }
            },
            incoming = rx.next() => match incoming {
                Some(Ok(Message::Text(t))) => {
                    // What is no request, or one more than the socket queues, is answered so: a
                    // caller waits on the reply that carries its id.
                    let req = serde_json::from_str::<Request>(&t).map_err(|e| format!("not a request: {e}"));
                    let req = req.and_then(|r| if queue.len() < QUEUE { Ok(r) } else { Err(format!("`{}` is refused: {QUEUE} requests wait on this socket", r.op)) });
                    // A guest's call is the guest's, whatever the request names: its door and its
                    // actor are the server's to set.
                    let req = req.and_then(|mut r| {
                        if let Some(g) = guest {
                            r.caller.actor = g.actor();
                            r.caller.door = share::Door::Guest(g);
                            guest::tidy_caller(&r.op, &r.caller)?;
                            if !state.share.spend_op(g.id) {
                                return Err(format!("`{}` is refused: a guest sends at most {} ops a second", r.op, share::GUEST_OPS));
                            }
                        }
                        Ok(r)
                    });
                    match req {
                        Ok(req) => {
                            if !req.caller.actor.is_empty() {
                                actor.clone_from(&req.caller.actor);
                            }
                            match req.preview.as_ref().and_then(|k| queue.iter().position(|q| q.preview.as_ref() == Some(k))) {
                                Some(i) => queue[i] = req,
                                None => queue.push_back(req),
                            }
                        }
                        Err(why) => {
                            let id = serde_json::from_str::<Value>(&t).ok().map(|v| v["id"].clone()).filter(Value::is_number);
                            let reply = id.map(|id| json!({ "id": id, "error": why }).to_string());
                            if let Some(reply) = reply {
                                if tx.send(Message::Text(reply.into())).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                }
                Some(Ok(Message::Close(_))) | None => break,
                Some(Err(_)) => break,
                _ => {}
            },
            broadcasted = events.recv() => match broadcasted {
                Ok(e) => {
                    // A guest is sent what the patch is, never what the host's machine is.
                    let e = match guest {
                        // The guests' copy of a change is the guests' alone.
                        None => (!e.as_str().starts_with("{\"event\":\"guest_")).then_some(e),
                        Some(g) => guest::event_for(&state, g, e),
                    };
                    if let Some(e) = e {
                        if tx.send(Message::Text(e)).await.is_err() {
                            break;
                        }
                    }
                }
                // Lagged past the shared ring, so both halves are re-seeded exactly as a fresh
                // connection seeds them.
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    if !seed(&mut tx, &state, door).await {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Closed) => break,
            },
        }
    }
    let _ = tokio::task::spawn_blocking(move || state.end_previews(&actor)).await;
    farewell(tx, rx, 1000, "").await;
}

impl AppState {
    /// A socket closed mid-drag: its actor's previews go back to the last committed state.
    pub fn end_previews(&self, actor: &str) {
        let reverted = {
            let mut g = self.graph.lock();
            self.history.lock().end_previews(&mut g, actor)
        };
        if reverted {
            resync_and_broadcast(self);
        }
    }

    /// The graph settled: wake every reducer and pulse every `/data` socket, so each re-reads
    /// what it derives from the graph — an address, a generation, a node's very existence.
    pub(crate) fn settled_now(&self) {
        self.reducers.poke_all();
        self.settled.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// Whether the patch differs from its last saved state. TWO sources, because a patch is a graph
    /// AND a workspace, and the workspace half is walked on ask rather than watched.
    pub fn is_dirty(&self) -> bool {
        self.dirty_against(&goofi_graph::archive::fingerprint(&self.mount()))
    }

    /// The same, against a walk the caller already took.
    pub(crate) fn dirty_against(&self, seen: &Fingerprint) -> bool {
        self.dirty.load(std::sync::atomic::Ordering::Relaxed) || *seen != *self.workspace_baseline.lock()
    }

    /// Set the dirty flag, returning an `unsaved_changes` event only when it actually changed.
    pub(crate) fn set_dirty(&self, dirty: bool) -> Option<Event> {
        let was = self.dirty.swap(dirty, std::sync::atomic::Ordering::Relaxed);
        if was == dirty {
            return None;
        }
        self.changed.ring(0);
        Some(Event::UnsavedChanges { unsaved_changes: dirty })
    }
}

/// A per-node `state_update` event with a node's options. `refreshed` names the params whose
/// refresh completed, sent on EVERY outcome, or the button spins on.
pub(crate) fn param_state_update(g: &Graph, peer: Uid, refreshed: &[(&str, &str)]) -> Event {
    Event::StateUpdate(json!({
        "node": peer.to_hex(),
        "options": schemas::node_options(g, peer),
        "refreshed_params": refreshed.iter().map(|(g, n)| json!([g, n])).collect::<Vec<_>>(),
    }))
}

/// A node's stage, error and runtime, pushed at once: the status sweep sends the same event later.
pub(crate) fn node_stage(g: &Graph, uid: Uid) -> Event {
    let mut stage = schemas::runtime_json(g, uid);
    stage["node"] = json!(uid.to_hex());
    Event::NodeStage(stage)
}

/// How a read NAMES a node: the display name, which is what every op takes back. A uid is the
/// fallback for the nameless and never the first thing a caller reads.
pub(crate) fn named(g: &goofi_graph::Graph, uid: Uid) -> String {
    g.name(uid).map(str::to_string).unwrap_or_else(|| uid.to_hex())
}

impl AppState {
    /// The op rows this instance serves.
    pub fn ops(&self) -> Vec<ops::Row> {
        self.ops.iter().copied().chain(self.plugins.operations().iter().copied()).collect()
    }

    /// The served row for `name` — absent rows (headless's layout group) answer `unknown op`.
    pub fn find_op(&self, name: &str) -> Option<ops::Row> {
        self.ops.iter().chain(self.plugins.operations()).find(|op| op.name == name).copied()
    }

    /// Run one control op: the single entry point every surface shares, `actor` scoping the undo
    /// history. A Write's re-mirror and dirty decision happen in the transaction, once.
    pub fn call(&self, op: &str, payload: Value, actor: &str) -> Result<Value, String> {
        self.call_as(op, payload, &Caller::new(actor), false)
    }

    /// The op run as a PREVIEW: the same arm, and the graph moves for real, but the history keeps
    /// no entry and the patch stays clean. The commit is the same op without the flag.
    pub fn preview(&self, op: &str, payload: Value, actor: &str) -> Result<Value, String> {
        self.call_as(op, payload, &Caller::new(actor), true)
    }

    /// Run one op as `caller`: a guest's call, as the guest door makes it.
    pub fn call_with(&self, op: &str, payload: Value, caller: &Caller) -> Result<Value, String> {
        self.call_as(op, payload, caller, false)
    }

    /// What the next undo and redo would take back — what the hello carries.
    pub fn history_labels(&self) -> Value {
        match history_event(&self.history.lock()) {
            Event::History { undo, redo, guests } => json!({ "undo": undo, "redo": redo, "guests": guests }),
            _ => unreachable!("a history event"),
        }
    }

    fn call_as(&self, op: &str, payload: Value, caller: &Caller, preview: bool) -> Result<Value, String> {
        let actor = caller.actor.as_str();
        let Some(spec) = self.find_op(op) else {
            return Err(format!("unknown op `{op}`"));
        };
        // The guest door's first question, before a plugin or the op sees the payload.
        if let Some(g) = caller.door.guest() {
            share::admit_op(op, g)?;
            hide::guard_read(self, op, &payload)?;
        }
        if preview && !spec.handler.is_write() {
            return Err(format!("`{op}` cannot be previewed: only an undoable write can"));
        }
        let _scope = plugins::CallScope::enter(op)?;
        let _record_start = (op == "record start").then(|| self.plugins.record_start.lock());
        // A plugin patches the JSON; deserializing into the op's `Args` is the validation after it.
        let payload = self.plugins.pre_op(op, payload, actor)?;
        let result = match spec.handler {
            ops::Handler::PluginRead | ops::Handler::PluginEffect => self.plugins.call(op, &payload, actor),
            ops::Handler::Read(f) | ops::Handler::Write(f) => {
                let mut tx = Txn::begin(self, caller, preview, spec.handler.is_write());
                let result = f(&mut tx, &payload);
                // Only a drag's write keeps a way back: a preview of anything else is refused, and
                // the drop takes back what it applied. A refusal drops the transaction likewise.
                if preview && result.is_ok() && !tx.keyed() {
                    return Err(format!("`{op}` cannot be previewed: only a drag's write can"));
                }
                // A guest's write is held to what a guest may do before anything settles from it.
                let result = result.and_then(|r| tx.admit().map(|()| r));
                if result.is_ok() {
                    tx.commit();
                }
                result
            }
            ops::Handler::Effect(f) => f(self, &payload, caller),
        };
        self.plugins.post_op(op, &payload, &result, actor);
        match caller.door.guest() {
            Some(_) => hide::redact(self, result),
            None => result,
        }
    }
}

/// A `/control` request: `{id, op, payload, actor, preview?, context?, label?, group?}`. A newer
/// preview of the same key replaces an older one still waiting.
#[derive(serde::Deserialize)]
struct Request {
    #[serde(default)]
    id: Value,
    op: String,
    #[serde(default = "empty_payload")]
    payload: Value,
    preview: Option<String>,
    #[serde(flatten)]
    caller: Caller,
}

fn empty_payload() -> Value {
    json!({})
}

/// Run a request; `{id, result}` or `{id, error}` out. A request with no numeric `id` wants no
/// reply.
fn dispatch(state: &AppState, req: Request) -> Option<String> {
    let Request { id, op, payload, preview, mut caller } = req;
    // Absent actor ⇒ the one shared actor, so a caller that presents none still works.
    if caller.actor.is_empty() {
        caller.actor = DEFAULT_ACTOR.to_string();
    }
    let result = state.call_as(&op, payload, &caller, preview.is_some());
    match id {
        Value::Number(_) => Some(match result {
            Ok(r) => json!({ "id": id, "result": r }).to_string(),
            Err(e) => json!({ "id": id, "error": e }).to_string(),
        }),
        _ => None,
    }
}

/// The history's labels as the event every client takes them from.
pub(crate) fn history_event(history: &goofi_graph::History) -> Event {
    let (undo, redo) = history.labels();
    let (u, r) = history.authors();
    let guest = |a: Option<&str>| a.is_some_and(|a| a.starts_with("guest-"));
    Event::History { undo, redo, guests: Some([guest(u), guest(r)]) }
}

/// Settle the graph and project what moved, taking the document guard before the caller releases
/// the graph: apply→re-project is atomic, and the diff against the document runs off the graph lock.
pub(crate) fn settle_and_project<'a>(state: &'a AppState, g: &mut Graph) -> (MutexGuard<'a, crate::doc::GraphDoc>, goofi_graph::Projection) {
    g.settle();
    let marks = g.take_marks();
    // A settle is the one place an arming, a disarm, a rebirth or a quality change becomes settled state.
    if marks.armed {
        state.recorder.arm(record::armed(g));
    }
    state.changed.ring(0);
    let moved = marks.types;
    sync_followers(state, g, marks);
    state.live.fill(g);
    let doc = state.doc.lock();
    let mut projection = g.projection();
    projection.types = schemas::declared_types(g, doc.types(), moved);
    (doc, projection)
}

/// Wake the readers of settled state, then take the document to what `projection` says and
/// broadcast the delta, then `outbox` behind it, under the document guard: nothing a later tail
/// says can overtake what this one said.
pub(crate) fn reconcile_and_broadcast(state: &AppState, mut doc: MutexGuard<crate::doc::GraphDoc>, projection: goofi_graph::Projection, outbox: Vec<Event>) {
    state.settled_now();
    let from = doc.version();
    if let Some(ops) = doc.apply_projection(projection) {
        let guests = state.share.follow_doc(&doc, from, &ops);
        state.events.send(Event::DocPatch { from, v: doc.version(), ops });
        state.events.send(guests);
    }
    for event in outbox {
        state.events.send(event);
    }
}

/// The follower, the manager's expression worker: every tap's frame lands here, a batch at a
/// time, in the expression that reads it; a bare one is copied and a computed one evaluated, and
/// the value is written into the store — which publishes it — under the store's lock alone. The
/// manager writing, so no undo entry, no dirty mark, and no document.
fn spawn_follower(state: AppState, rx: std::sync::mpsc::Receiver<reducer::Followed>) {
    state.scope.clone().spawn("goofi-follower", move || {
        let (store, time) = {
            let g = state.graph.lock();
            (g.variable_store(), g.time())
        };
        let mut pace = goofi_supervisor::timing::Grid::new();
        let mut held: IndexMap<String, goofi_core::node::Expression> = IndexMap::new();
        let mut evaluator: Option<Arc<dyn goofi_core::node::ExprEvaluator>> = None;
        loop {
            // A bounded wait, so the stop is read between batches; a timed expression runs on it.
            let first = match rx.recv_timeout(state.reducers.cap_interval()) {
                Ok(first) => Some(first),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if state.stopping.stopped() => return,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
            };
            // One write per viewer interval: a followed slot at its full rate lands each frame's
            // newest once, and the batch is read whole before anything is evaluated.
            let interval = state.reducers.cap_interval();
            let due = pace.due(interval, Instant::now());
            let mut touched: Vec<String> = Vec::new();
            let mut batch: Vec<reducer::Followed> = first.into_iter().collect();
            while let Ok(msg) = rx.recv_timeout(goofi_supervisor::timing::Deadline::at(due).left()) {
                batch.push(msg);
            }
            pace.take(interval, Instant::now());
            for msg in batch {
                match msg {
                    reducer::Followed::Desired(wanted, ev) => {
                        evaluator = ev;
                        let previous = std::mem::take(&mut held);
                        for (name, mut expr) in wanted {
                            if let Some(p) = previous.get(&name) {
                                expr.carry(p, |var| p.vars.contains_key(var));
                            }
                            held.insert(name.clone(), expr);
                            touched.push(name);
                        }
                    }
                    reducer::Followed::Frame { variable, var, frame } => {
                        if let Some(expr) = held.get_mut(&variable) {
                            expr.deliver(&var, frame);
                            touched.push(variable);
                        }
                    }
                }
            }
            // An expression of the time follows it every interval: one computed with no stream
            // behind it, or one that reads a functional.
            touched.extend(held.iter().filter(|(_, e)| e.holds_functional() || e.id.is_some() && e.vars.values().all(|m| matches!(m.value(), Some(goofi_core::node::Local::Value(_))))).map(|(n, _)| n.clone()));
            touched.sort();
            touched.dedup();
            let t = time.position();
            for name in touched {
                let Some(expr) = held.get(&name) else { continue };
                let value = match expr.inputs() {
                    Ok(Some(goofi_core::node::mailbox::Inputs::Bare(frame))) => match (&evaluator, frame.as_functional()) {
                        (Some(ev), Some(_)) => goofi_core::node::at(&**ev, &frame, t, (0.0, 1.0)).map_err(|e| e.0),
                        (None, Some(_)) => Err("no expression evaluator available".to_string()),
                        (_, None) => Ok(frame),
                    },
                    Ok(Some(goofi_core::node::mailbox::Inputs::Computed(locals))) => match (&evaluator, expr.id) {
                        (Some(ev), Some(id)) => ev.eval(id, &goofi_core::node::EvalCtx { locals: &locals, t, range: (0.0, 1.0), state: Some(&expr.state) }).map_err(|e| e.0),
                        _ => Err("no expression evaluator available".to_string()),
                    },
                    Ok(None) => continue,
                    Err(e) => Err(e),
                };
                match value {
                    Ok(frame) => store.lock().follow(&name, frame),
                    Err(why) => goofi_supervisor::log::record(goofi_supervisor::log::Source::component("variables"), goofi_supervisor::log::Level::Error, None, format!("`{name}`: {why}")),
                }
            }
        }
    });
}

/// Hand the follower every variable expression, the reducers every slot one reads, the machines
/// their model and the plugins their state, from settled state — each on the mark that says its input moved.
fn sync_followers(state: &AppState, g: &Graph, marks: goofi_graph::Marks) {
    if marks.machines {
        state.machines.configure(g);
    }
    if marks.groups {
        let (closed, _) = state.midi.resync(g);
        drop(closed);
    }
    if marks.plugins {
        state.plugins.follow(g.plugin_states());
    }
    if !marks.ringers {
        return;
    }
    let mut taps: HashMap<reducer::SlotKey, Vec<reducer::Tap>> = HashMap::new();
    let mut wanted = Vec::new();
    for b in g.variable_bindings() {
        let vars = b.vars.iter().map(|v| {
            let (var, resolved) = match v {
                // The reducer brings the frame; the follower subscribes to nothing itself.
                goofi_core::node::BoundVar::Stream { var, producer, slot, .. } => {
                    taps.entry((*producer, slot.to_string())).or_default().push(reducer::Tap { variable: b.name.to_string(), var: var.clone() });
                    (var, goofi_core::node::Var::Stream { service: String::new() })
                }
                goofi_core::node::BoundVar::Value { var, value } => (var, goofi_core::node::Var::Value(value.clone())),
                goofi_core::node::BoundVar::Missing { var, reason } => (var, goofi_core::node::Var::Missing(reason.clone())),
            };
            (var.clone(), resolved)
        });
        wanted.push((b.name.to_string(), goofi_core::node::Expression::new(b.rewritten.to_string(), b.id, vars)));
    }
    state.reducers.follow(reducer::Followed::Desired(wanted, g.evaluator()));
    state.reducers.set_taps(taps);
    // The bindings moved: the producer re-reads who it rings.
    state.variables.poke();
}

/// How often the host is asked which MIDI ports it lists: a plug or a pull shows within it.
const MIDI_POLL: Duration = Duration::from_secs(2);

/// How often a host with no MIDI at all is asked again: a sequencer is a driver, not a plug, and
/// a host without one logs every ask.
const MIDI_POLL_ABSENT: Duration = Duration::from_secs(60);

/// The MIDI watch: the host's ports asked for on a clock, the devices the patch reads opened and
/// the ones it stopped reading — or a learn ran out on — closed, each move broadcast.
fn spawn_midi(state: AppState) {
    state.scope.clone().spawn("goofi-midi", move || {
        while !state.stopping.stopped() {
            let absent = state.midi.probe().is_some();
            if resync_midi(&state) {
                resync_and_broadcast(&state);
            }
            let poll = if absent { MIDI_POLL_ABSENT } else { MIDI_POLL };
            if state.stopping.wait_stopped_until(Instant::now() + poll) {
                return;
            }
        }
    });
}

/// Open the ports the patch reads or a learn wants and close the rest, off the settled graph;
/// answers whether a port moved. The closed ports drop after the graph and the store are let go.
pub(crate) fn resync_midi(state: &AppState) -> bool {
    let g = state.graph.lock();
    let (closed, changed) = state.midi.resync(&g);
    drop(g);
    drop(closed);
    changed
}

/// Re-project the authoritative graph into the document and broadcast the delta, after an RPC
/// mutates the graph. The projection is built WHOLE, so a stale leaf converges too.
pub(crate) fn resync_and_broadcast(state: &AppState) {
    let mut g = state.graph.lock();
    let (doc, projection) = settle_and_project(state, &mut g);
    drop(g);
    reconcile_and_broadcast(state, doc, projection, Vec::new());
}

/// The inband control a `/term` client sends; resize is the only one there is.
#[derive(serde::Deserialize)]
struct TermControl {
    op: String,
    cols: u16,
    rows: u16,
}

/// One `/term` socket: binary frames are PTY bytes, text frames JSON control, each carried as is
/// between the browser and the instance's view — the owner replays the tail, arbitrates the size
/// and sends `{exit_code}` last, whichever process it runs in.
async fn handle_term(socket: WebSocket, state: AppState, instance: String) {
    let (mut tx, mut rx) = socket.split();
    let view = match state.agents.attach(&instance) {
        Ok(view) => Arc::new(view),
        Err(_) => {
            farewell(tx, rx, 4004, "unknown harness instance").await;
            return;
        }
    };
    // The view's frames come off a blocking read, on a thread of their own; the channel's bound
    // is what lets a slow browser fall behind rather than stall the owner.
    let (frames, mut inbound) = tokio::sync::mpsc::channel::<goofi_agent::Frame>(256);
    let reading = view.clone();
    let _pump = goofi_supervisor::worker::spawn("goofi-term-view", move || {
        while let Ok(Some(frame)) = reading.read() {
            if frames.blocking_send(frame).is_err() {
                break;
            }
        }
    });
    loop {
        tokio::select! {
            incoming = rx.next() => match incoming {
                Some(Ok(Message::Binary(b))) => { let _ = view.keys(&b); }
                Some(Ok(Message::Text(t))) => {
                    if let Ok(c) = serde_json::from_str::<TermControl>(t.as_str()) {
                        if c.op == "resize" {
                            let _ = view.resize(c.cols, c.rows);
                        }
                    }
                }
                Some(Ok(_)) => {}
                Some(Err(_)) | None => break,
            },
            frame = inbound.recv() => match frame {
                Some(goofi_agent::Frame::Bytes(b)) => {
                    if tx.send(Message::Binary(b.into())).await.is_err() {
                        break;
                    }
                }
                Some(goofi_agent::Frame::Control(c)) => {
                    let last = c.get("exit_code").is_some();
                    if tx.send(Message::Text(c.to_string().into())).await.is_err() || last {
                        break;
                    }
                }
                None => break,
            },
        }
    }
    view.close();
    farewell(tx, rx, 1000, "").await;
}

/// How EVERY socket here ends: by the handshake, never by dropping, because a reset discards what
/// is still in flight, the exit code and a refusal's close code most of all.
async fn farewell(
    mut tx: futures_util::stream::SplitSink<WebSocket, Message>,
    mut rx: futures_util::stream::SplitStream<WebSocket>,
    code: u16,
    reason: &str,
) {
    if tx.send(Message::Close(Some(CloseFrame { code, reason: reason.into() }))).await.is_err() {
        return;
    }
    // The peer's own close is what says it read everything; the bound is for one that never sends it.
    let _ = tokio::time::timeout(FAREWELL, async { while rx.next().await.is_some() {} }).await;
}

/// How a bounded `/data` write ended: delivered, given up on (peer stalled past the bound), or
/// the socket itself failed.
#[derive(Debug, PartialEq)]
enum SendOutcome {
    Sent,
    Dropped,
    Gone,
}

/// Write one message to a `/data` socket, giving up after `bound`. The bound is not a policy about
/// slow viewers: an `.await` in a select branch body runs to completion, parking the keepalive beat.
async fn send_bounded<S>(tx: &mut S, msg: Message, bound: Duration) -> SendOutcome
where
    S: futures_util::Sink<Message> + Unpin,
{
    let deadline = tokio::time::Instant::now() + bound;
    match tokio::time::timeout_at(deadline, tx.feed(msg)).await {
        Ok(Ok(())) => {}
        Ok(Err(_)) => return SendOutcome::Gone,
        Err(_) => return SendOutcome::Dropped,
    }
    // Accepted: a flush that runs out leaves it buffered, and the next write or ping carries it.
    match tokio::time::timeout_at(deadline, tx.flush()).await {
        Ok(Err(_)) => SendOutcome::Gone,
        _ => SendOutcome::Sent,
    }
}

/// What the `/data` keepalive timer should do on this beat.
#[derive(Debug, PartialEq, Eq)]
enum Beat {
    /// Probe the peer, and start (or keep) the pong deadline running.
    Ping,
    /// A ping is outstanding but still inside the deadline.
    Wait,
    /// The deadline lapsed unanswered: the peer is gone.
    Dead,
}

/// Whether the peer on one `/data` socket has shown, within the deadline, that its receive path is
/// moving. A stalled WRITE is not evidence of death — a slow phone stalls writes too.
struct PeerLiveness {
    cfg: DataLiveness,
    /// When the oldest un-answered probe was sent; `None` while the peer is known to be moving.
    awaiting_pong_since: Option<std::time::Instant>,
}

impl PeerLiveness {
    fn new(cfg: DataLiveness) -> PeerLiveness {
        PeerLiveness { cfg, awaiting_pong_since: None }
    }

    /// The verdict for this beat. A probe is marked outstanding on the ATTEMPT, not on a successful
    /// write: a jammed peer cannot be pinged at all, which is what the deadline exists to catch.
    fn beat(&mut self, now: std::time::Instant) -> Beat {
        match self.awaiting_pong_since {
            // From the OLDEST unanswered probe, so beating faster than the deadline — the normal
            // case — cannot keep postponing the verdict.
            Some(sent) if now.duration_since(sent) >= self.cfg.pong_deadline => Beat::Dead,
            Some(_) => Beat::Wait,
            None => {
                self.awaiting_pong_since = Some(now);
                Beat::Ping
            }
        }
    }

    /// The peer answered. The ONLY thing that keeps a connection alive: neither a sent probe nor a
    /// flushed frame is proof of life, because a socket buffer swallows frames until it is full.
    fn pong(&mut self) {
        self.awaiting_pong_since = None;
    }
}

/// `/params/{node}`: one node's evaluated params and errors, RESTATED each [`LIVE_PERIOD`], per
/// connection. The control plane carries the same pairs, so a lost frame needs no recovery.
pub(crate) async fn handle_params(socket: WebSocket, state: AppState, node: String, mut beat: share::Beat) {
    let (mut tx, mut rx) = socket.split();
    let Some(uid) = Uid::from_hex(&node) else {
        farewell(tx, rx, 4004, "bad node uid").await;
        return;
    };
    // Not resolved to a live node: a port with nothing behind it and a node still being born are
    // both real addresses with nothing to say yet, exactly as `/data` treats them.
    let mut live = state.live.subscribe(uid);
    // A watch another socket already filled holds the pair: a joiner is owed it at once.
    if !live.borrow().is_empty() {
        live.mark_changed();
    }
    loop {
        tokio::select! {
            _ = beat.tick() => {
                if tx.send(Message::Ping(Default::default())).await.is_err() {
                    return;
                }
            }
            moved = live.changed() => {
                if moved.is_err() {
                    break;
                }
                let text = live.borrow_and_update().clone();
                if tx.send(Message::Text(text.into())).await.is_err() {
                    return;
                }
            }
            incoming = rx.next() => match incoming {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            },
        }
    }
    farewell(tx, rx, 1000, "").await;
}

pub(crate) async fn handle_data(socket: WebSocket, state: AppState, node: String, slot: String, mut ending: share::Ending) {
    let (mut tx, mut rx) = socket.split();

    // `variables` is the patch's own producer, its slots the variables by name.
    let uid = match (node.as_str(), Uid::from_hex(&node)) {
        ("variables", _) => Uid::VARIABLES,
        (_, Some(u)) => u,
        (_, None) => {
            farewell(tx, rx, 4004, "bad node uid").await;
            return;
        }
    };
    // The address must NAME an output slot of a leaf, a port or a facade. What is behind it is asked
    // again below, because a port with nothing wired is a real node with no data.
    let named = {
        let g = state.graph.lock();
        match uid {
            Uid::VARIABLES => g.variables().contains(&slot).then_some(slot.clone()),
            uid => vocab::resolve_slot(&g, uid, &slot).ok(),
        }
    };
    let Some(slot) = named else {
        farewell(tx, rx, 4004, "unknown node/slot").await;
        return;
    };

    // The SHARED reducer of the PHYSICAL slot, onto which a facade port, its inner port and the leaf
    // coalesce. The socket re-asks which slot it is, so a later wire or re-wire is followed.
    let conn = state.reducers.new_conn();
    let epoch = state.graph.lock().epoch();
    let mut seen = epoch.load(std::sync::atomic::Ordering::Acquire);
    let mut key = stream_behind(&state.graph.lock(), uid, &slot);
    let mut frames = key.clone().map(|k| state.reducers.subscribe(k, conn));
    let mut declared = reducer::Declared::default();
    let mut settled = state.settled.subscribe();

    // A dead-but-not-closed peer produces NO socket error, so without an active probe this
    // connection would live forever.
    let cfg = state.data_liveness;
    let mut live = PeerLiveness::new(cfg);
    let mut keepalive = tokio::time::interval(cfg.ping_interval);

    loop {
        let mut recheck = false;
        tokio::select! {
            _ = ending.wait() => break,
            frame = next_frame(&mut frames) => match frame {
                Ok(bytes) => {
                    // Giving up on a frame is NOT a liveness signal in either direction: only the
                    // pong decides.
                    match send_bounded(&mut tx, Message::Binary(bytes), cfg.send_timeout).await {
                        SendOutcome::Sent => {}
                        // The sweep will not resend an unchanged frame, so a dropped one must be
                        // asked for again.
                        SendOutcome::Dropped => reoffer(&state, &key),
                        SendOutcome::Gone => break, // the socket really is gone
                    }
                }
                // A lagged viewer drops frames rather than stalling the shared reducer, and
                // re-offers because the missed frame may have been the last.
                Err(broadcast::error::RecvError::Lagged(_)) => reoffer(&state, &key),
                Err(broadcast::error::RecvError::Closed) => break,
            },
            incoming = rx.next() => match incoming {
                Some(Ok(Message::Close(_))) | None => break,
                Some(Err(_)) => break,
                Some(Ok(Message::Text(t))) => {
                    // The page's `{specs, fps}`, latest-wins. Held, because a re-subscribe onto
                    // another physical slot has to carry this viewer's constraints with it or it
                    // asks for full resolution.
                    if let Ok(d) = serde_json::from_str::<reducer::Declared>(t.as_str()) {
                        declared = d;
                        if let Some(k) = &key {
                            state.reducers.declare(k, conn, declared.clone());
                        }
                    }
                }
                Some(Ok(Message::Pong(_))) => live.pong(),
                _ => {}
            },
            pulsed = settled.changed() => match pulsed {
                Ok(()) => recheck = true,
                Err(_) => break,
            },
            // The bounded send above stops the loop parking on a BACKED-UP peer; this catches an
            // IDLE dead one, where no frames means no send and a write timeout never fires.
            _ = keepalive.tick() => match live.beat(std::time::Instant::now()) {
                Beat::Ping => {
                    if send_bounded(&mut tx, Message::Ping(Default::default()), cfg.send_timeout).await
                        == SendOutcome::Gone
                    {
                        break;
                    }
                }
                Beat::Wait => {}
                Beat::Dead => break,
            },
        }
        // Only a graph that moved can have moved the stream behind this address.
        if recheck && epoch.load(std::sync::atomic::Ordering::Acquire) != seen {
            seen = epoch.load(std::sync::atomic::Ordering::Acquire);
            let want = stream_behind(&state.graph.lock(), uid, &slot);
            if want != key {
                if let Some(old) = &key {
                    state.reducers.unsubscribe(old, conn);
                }
                frames = want.clone().map(|k| {
                    let rx = state.reducers.subscribe(k.clone(), conn);
                    state.reducers.declare(&k, conn, declared.clone());
                    rx
                });
                key = want;
            }
        }
    }
    if let Some(k) = &key {
        state.reducers.unsubscribe(k, conn);
    }
    farewell(tx, rx, 1000, "").await;
}

/// The physical `(node, slot)` a `/data` address stands for — the engine's ONE wiring resolution.
/// `None` while nothing is behind a port yet — a wait, never an error.
pub(crate) fn stream_behind(g: &Graph, uid: Uid, slot: &str) -> Option<reducer::SlotKey> {
    match g.stream(uid, slot) {
        Some(goofi_graph::Stream::At(leaf, s)) => Some((leaf, s.to_string())),
        _ => None,
    }
}

/// The next frame, or a future that never finishes while nothing is behind the address yet — which
/// is what keeps an unwired port's socket open and silent instead of closed.
async fn next_frame(
    frames: &mut Option<broadcast::Receiver<axum::body::Bytes>>,
) -> Result<axum::body::Bytes, broadcast::error::RecvError> {
    match frames {
        Some(f) => f.recv().await,
        None => std::future::pending().await,
    }
}

fn reoffer(state: &AppState, key: &Option<reducer::SlotKey>) {
    if let Some(k) = key {
        state.reducers.reoffer(k);
    }
}
