//! The guest door: a second listener, on loopback, that a tunnel publishes. The LISTENER is the
//! door: a request that arrived on the host's own listener is the host's, one that arrived here is
//! a guest's, and nothing a request says can move it from one to the other.
//!
//! A guest is let in by an invite (single use by default, and it expires) that `/join` trades for
//! a session cookie; every later request on this door, every WebSocket handshake included, must
//! carry a live session. What a guest may then DO is decided per op ([`policy`]) and, for a write,
//! on what the write changed (the commit check in [`crate::guest`]).

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{Path, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use axum::{Extension, Router};
use goofi_supervisor::sync::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::watch;

use crate::{AppState, Spa};

/// The cookie a redeemed invite leaves in the guest's browser.
pub const COOKIE: &str = "goofi_guest";

/// The largest frame a guest socket takes. The host's own door keeps axum's default.
pub const GUEST_FRAME: usize = 1 << 20;

/// What a guest may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Watches: reads, streams and presence, no write.
    Viewer,
    /// Edits the patch within the guest policy: never code, never the host's machine.
    Editor,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Role::Viewer => "viewer",
            Role::Editor => "editor",
        }
    }
}

/// One guest, as a call carries it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Guest {
    pub id: u64,
    pub role: Role,
}

impl Guest {
    /// The actor a guest's calls run as: its own, so its drags and its undo are its own, and never
    /// one a client could name.
    pub fn actor(self) -> String {
        format!("guest-{}", self.id)
    }
}

/// Which door a call came through. Set by the server from the listener that took the request,
/// never read from the request itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Door {
    #[default]
    Host,
    Guest(Guest),
}

impl Door {
    pub fn guest(self) -> Option<Guest> {
        match self {
            Door::Host => None,
            Door::Guest(g) => Some(g),
        }
    }
}

/// The least role an op needs on the guest door, or `None` where no guest may call it. EVERY op
/// the registry declares is named here: `every_op_answers_each_door_as_the_table_says` fails on
/// one that is not, so a new op is a decision and never a default.
pub static POLICY: &[(&str, Option<Role>)] = &[
    // Plugins run code of their own on the host.
    ("plugin list", None),
    ("plugin state list", None),
    ("plugin state edit", None),
    // The session is the host's: paths, resources, files.
    ("session status", None),
    ("session state", None),
    ("session manifest", None),
    ("session save", None),
    ("session load", None),
    ("session new", None),
    ("session recoverable", None),
    ("session recover", None),
    ("session discard", None),
    // A node: reads, and the writes the commit check bounds.
    ("node state", Some(Role::Viewer)),
    ("node snapshot", Some(Role::Viewer)),
    ("node add", Some(Role::Editor)),
    ("node edit", Some(Role::Editor)),
    ("node param edit", Some(Role::Editor)),
    // A request runs the node's own code for its options, which reaches devices and files.
    ("node param request", None),
    ("node remove", Some(Role::Editor)),
    ("node baseline", Some(Role::Editor)),
    // A restart reopens a device; an editor window is a native window on the host's screen.
    ("node restart", None),
    ("node editor", None),
    ("nodes inspect", Some(Role::Viewer)),
    ("nodes copy", Some(Role::Viewer)),
    ("nodes paste", Some(Role::Editor)),
    ("nodes group", Some(Role::Editor)),
    ("nodes ungroup", Some(Role::Editor)),
    ("nodes arrange", Some(Role::Editor)),
    ("link add", Some(Role::Editor)),
    ("link remove", Some(Role::Editor)),
    ("variable list", Some(Role::Viewer)),
    ("variable entry add", Some(Role::Editor)),
    ("variable entry edit", Some(Role::Editor)),
    ("variable entry remove", Some(Role::Editor)),
    ("variable entry lock", Some(Role::Editor)),
    ("variable entry rename", Some(Role::Editor)),
    ("variable group add", Some(Role::Editor)),
    ("variable group rename", Some(Role::Editor)),
    ("variable group remove", Some(Role::Editor)),
    ("variable group lock", Some(Role::Editor)),
    ("machine list", Some(Role::Viewer)),
    ("machine add", Some(Role::Editor)),
    ("machine remove", Some(Role::Editor)),
    ("machine edit", Some(Role::Editor)),
    ("machine arrange", Some(Role::Editor)),
    ("machine attribute add", Some(Role::Editor)),
    ("machine attribute edit", Some(Role::Editor)),
    ("machine attribute remove", Some(Role::Editor)),
    ("machine state add", Some(Role::Editor)),
    ("machine state edit", Some(Role::Editor)),
    ("machine state remove", Some(Role::Editor)),
    ("machine transition add", Some(Role::Editor)),
    ("machine transition edit", Some(Role::Editor)),
    ("machine transition remove", Some(Role::Editor)),
    ("machine playhead add", Some(Role::Editor)),
    ("machine playhead edit", Some(Role::Editor)),
    ("machine playhead remove", Some(Role::Editor)),
    ("machine fire", Some(Role::Editor)),
    ("machine jump", Some(Role::Editor)),
    ("machine reset", Some(Role::Editor)),
    ("clock set", Some(Role::Editor)),
    ("timeline list", Some(Role::Viewer)),
    ("timeline track add", Some(Role::Editor)),
    ("timeline track edit", Some(Role::Editor)),
    ("timeline track move", Some(Role::Editor)),
    // A recording reads an expression or a device's group.
    ("timeline track record", None),
    ("timeline track remove", Some(Role::Editor)),
    // MIDI devices are the host's hardware.
    ("midi list", None),
    ("midi learn", None),
    ("control list", Some(Role::Viewer)),
    ("control add", Some(Role::Editor)),
    ("control edit", Some(Role::Editor)),
    ("control remove", Some(Role::Editor)),
    ("control paint", Some(Role::Editor)),
    ("library list", Some(Role::Viewer)),
    // `--source` is the host's code, a custom node's most of all.
    ("library get", None),
    ("library save", None),
    ("library refresh", None),
    ("dir stat", None),
    ("dir list", None),
    ("log list", None),
    ("log write", None),
    ("op list", Some(Role::Viewer)),
    ("op vocabulary", Some(Role::Viewer)),
    ("op complete", Some(Role::Viewer)),
    ("guide list", None),
    ("guide get", None),
    ("agent list", None),
    ("agent start", None),
    ("agent stop", None),
    // Recording writes files on the host.
    ("record status", None),
    ("record arm", None),
    ("record quality", None),
    ("record disarm", None),
    ("record start", None),
    ("record stop", None),
    // A guest's undo and redo flip only its own steps (`History::next_actor`, in `ops/history.rs`).
    ("undo", Some(Role::Editor)),
    ("redo", Some(Role::Editor)),
    // Each step is asked the same question as the op alone.
    ("compound", Some(Role::Editor)),
    // The layout is the host's screen.
    ("layout inspect", Some(Role::Viewer)),
    ("layout panel add", None),
    ("layout panel edit", None),
    ("layout move", None),
    ("layout remove", None),
    ("layout tab edit", None),
    ("layout split edit", None),
    ("layout viewpoint edit", None),
    // Sharing is the host's to give.
    ("share start", None),
    ("share stop", None),
    ("share status", None),
    ("share invite", None),
    ("share kick", None),
];

/// The least role `op` needs on the guest door; `None` for an op no guest may call, a plugin's
/// and an op this table does not name included.
pub fn policy(op: &str) -> Option<Role> {
    POLICY.iter().find(|(name, _)| *name == op).and_then(|(_, role)| *role)
}

/// Whether `guest` may call `op`, answered as the refusal it gets.
pub fn admit_op(op: &str, guest: Guest) -> Result<(), String> {
    match policy(op) {
        Some(least) if guest.role >= least => Ok(()),
        Some(_) => Err(format!("`{op}` is refused: a {} cannot change the patch", guest.role.name())),
        None => Err(format!("`{op}` is refused: it is the host's alone")),
    }
}

/// What ends a guest's socket: the session's revocation, or the share closing.
#[derive(Clone, Default)]
pub struct Ending {
    revoked: Option<watch::Receiver<bool>>,
    /// When the session runs out of itself, if it does.
    until: Option<Instant>,
}

impl Ending {
    /// This ending, or the moment the host hides `node`, whichever comes first: a guest's stream
    /// on a node it may no longer see ends with it.
    pub fn or_hidden(mut self, state: &AppState, node: &str) -> Ending {
        let (tx, rx) = watch::channel(false);
        let (state, node) = (state.clone(), node.to_string());
        let mut tick = state.share.hidden_tick.subscribe();
        tokio::spawn(async move {
            let hidden = async {
                while crate::hide::may_stream(&state, &node) {
                    if tick.changed().await.is_err() {
                        std::future::pending::<()>().await;
                    }
                }
            };
            tokio::select! {
                _ = self.wait() => {}
                _ = hidden => {}
                // The socket went first: nothing listens any more.
                _ = tx.closed() => return,
            }
            let _ = tx.send(true);
        });
        Ending { revoked: Some(rx), until: None }
    }

    /// The host's sockets: nothing ends them from here.
    pub fn never() -> Ending {
        Ending { revoked: None, until: None }
    }

    /// Resolves once the session is revoked, gone or out of time. Safe to poll afresh in every
    /// `select!`.
    pub async fn wait(&mut self) {
        let until = self.until;
        let out_of_time = async move {
            match until {
                Some(at) => tokio::time::sleep_until(at.into()).await,
                None => std::future::pending().await,
            }
        };
        let revoked = async {
            match &mut self.revoked {
                None => std::future::pending().await,
                Some(rx) => loop {
                    if *rx.borrow_and_update() {
                        return;
                    }
                    if rx.changed().await.is_err() {
                        return;
                    }
                },
            }
        };
        tokio::select! {
            _ = out_of_time => {}
            _ = revoked => {}
        }
    }
}

/// One invite: a token to redeem, for a role, a number of times, before a deadline.
struct Invite {
    id: u64,
    token: String,
    role: Role,
    uses: u32,
    expires: Instant,
}

/// One redeemed invite: the cookie's token, the guest it names, and the switch that ends its
/// sockets — dropped, or set, and every one of them closes.
struct Session {
    token: String,
    guest: Guest,
    /// The invite it was redeemed from: a guest sent away does not come back by it.
    invite: u64,
    since: SystemTime,
    /// When it ends of itself.
    expires: Instant,
    /// The sockets it holds open now.
    sockets: Arc<Sockets>,
    revoked: watch::Sender<bool>,
    /// The ops this guest may still send now, across every socket it opens.
    ops: Budget,
}

/// The most ops a second a guest sends, sustained: a drag previews at the display's rate, and
/// twice that is a guest's whole budget. A burst of as many is let through at once.
pub const GUEST_OPS: f64 = 120.0;

/// A token bucket: `rate` a second, and as many held at most.
pub struct Budget {
    rate: f64,
    tokens: f64,
    at: Instant,
}

impl Budget {
    pub fn new(rate: f64) -> Budget {
        Budget { rate, tokens: rate, at: Instant::now() }
    }

    /// Spend one, if one is held.
    pub fn take(&mut self) -> bool {
        let now = Instant::now();
        self.tokens = (self.tokens + now.duration_since(self.at).as_secs_f64() * self.rate).min(self.rate);
        self.at = now;
        if self.tokens < 1.0 {
            return false;
        }
        self.tokens -= 1.0;
        true
    }
}

/// An open share: its listener's address, the origin a guest reaches it at, and who holds what.
struct Open {
    port: u16,
    /// The origin a guest's browser names: the tunnel's, or this machine's for a share with none.
    origin: String,
    invites: Vec<Invite>,
    sessions: Vec<Session>,
    next_invite: u64,
    /// The copy of the patch taken as the share began.
    checkpoint: String,
    /// The tunnel that puts the door on the internet, when the share opened one.
    tunnel: Option<Tunnel>,
    /// Every expression shape the patch has held since the share began: the host's text, which a
    /// guest may bring back by undoing its own removal, and never author.
    known: std::collections::HashSet<String>,
    /// Dropped with the share, which ends the listener's task.
    _stop: watch::Sender<()>,
}

impl Open {
    fn session(&self, token: &str) -> Option<&Session> {
        let now = Instant::now();
        self.sessions.iter().find(|s| same(&s.token, token) && s.expires > now)
    }
}

/// The share this instance holds: none, or one.
#[derive(Default)]
pub struct Share {
    open: Mutex<Option<Open>>,
    /// The app the guest door serves, handed over when the host's door starts serving.
    spa: Mutex<Option<Spa>>,
    next_guest: std::sync::atomic::AtomicU64,
    /// The tunnel program a share with a tunnel runs, and how long it has to give an address.
    tunnel_program: Mutex<Option<(String, Duration)>>,
    /// How often a guest's quiet socket is pinged; [`GUEST_BEAT`] when never set.
    beat: Mutex<Option<Duration>>,
    /// The guests' copy of the document while a share is open, each hidden node a box.
    guest_doc: Mutex<Option<crate::hide::GuestDoc>>,
    /// Ticks each time what is hidden changes: what a guest's stream on a node listens to.
    hidden_tick: watch::Sender<u64>,
    /// How long a session lasts; [`SESSION_TTL`] when never set.
    session_ttl: Mutex<Option<Duration>>,
}

/// How often a guest's socket is pinged when nothing else crosses it. A tunnel closes a socket
/// that carries nothing for a while (Cloudflare's: 100 s, measured at about two minutes), and a
/// calm patch says nothing on the control, presence or readout socket for longer than that.
pub const GUEST_BEAT: Duration = Duration::from_secs(20);

/// What keeps a guest's socket open across a tunnel: a tick every beat. A host's socket, on
/// loopback, has none, and its tick never comes.
pub struct Beat(Option<tokio::time::Interval>);

impl Beat {
    pub fn none() -> Beat {
        Beat(None)
    }

    fn every(every: Duration) -> Beat {
        let mut i = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
        i.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        Beat(Some(i))
    }

    /// Resolves at the next beat. Safe to poll afresh in every `select!`.
    pub async fn tick(&mut self) {
        match &mut self.0 {
            None => std::future::pending().await,
            Some(i) => {
                i.tick().await;
            }
        }
    }
}

/// Compare two tokens in time independent of where they differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// A fresh 128-bit token.
fn token() -> Result<String, String> {
    goofi_supervisor::session::nonce_hex(16)
}

impl Share {
    /// Run `program` for a share's tunnel, giving it `wait` to print its address; `cloudflared`
    /// and thirty seconds when never set. What a test points at a stand-in.
    pub fn set_tunnel_program(&self, program: &str, wait: Duration) {
        *self.tunnel_program.lock() = Some((program.to_string(), wait));
    }

    /// The host's document moved by `ops` to version `v`: the event that takes the guests' copy
    /// along, while a share is open.
    pub fn follow_doc(&self, doc: &crate::doc::GraphDoc, from: u64, ops: &[crate::doc::Op]) -> Option<crate::event::Event> {
        let mut held = self.guest_doc.lock();
        let guest = held.as_mut()?;
        let was = (!guest.hidden().is_empty()).then(|| guest.hidden().clone());
        let ops = guest.follow(doc.state(), doc.version(), ops);
        if was.as_ref() != (!guest.hidden().is_empty()).then(|| guest.hidden()) {
            self.hidden_tick.send_modify(|t| *t += 1);
        }
        Some(crate::event::Event::GuestDocPatch { from, v: doc.version(), ops })
    }

    /// The document as a guest is seeded with it, and its version; `None` once the share closed.
    pub fn guest_doc(&self) -> Option<(u64, Value)> {
        self.guest_doc.lock().as_ref().map(crate::hide::GuestDoc::state)
    }

    /// The nodes guests are kept from, while a share is open.
    pub fn hidden_uids(&self) -> Option<std::collections::HashSet<String>> {
        self.guest_doc.lock().as_ref().map(|d| d.hidden().clone())
    }

    /// End every session made from now on `ttl` after it was made: what a test shortens.
    pub fn set_session_ttl(&self, ttl: Duration) {
        *self.session_ttl.lock() = Some(ttl);
    }

    /// Ping a guest's quiet socket every `every`: what a test shortens.
    pub fn set_beat(&self, every: Duration) {
        *self.beat.lock() = Some(every);
    }

    /// The beat a socket through `door` keeps.
    pub fn beat(&self, door: Door) -> Beat {
        match door {
            Door::Host => Beat::none(),
            Door::Guest(_) => Beat::every(self.beat.lock().unwrap_or(GUEST_BEAT)),
        }
    }

    fn tunnel_program(&self) -> (String, Duration) {
        self.tunnel_program.lock().clone().unwrap_or_else(|| ("cloudflared".into(), TUNNEL_WAIT))
    }

    /// The tunnel behind `ended` ended: when it is the open share's, nobody can reach the door any
    /// more by its address, and whoever held a session there is cut.
    fn tunnel_ended(&self, ended: &Arc<std::sync::atomic::AtomicBool>) {
        let mut open = self.open.lock();
        let Some(open) = open.as_mut() else { return };
        if !open.tunnel.as_ref().is_some_and(|t| Arc::ptr_eq(&t.ended, ended)) {
            return;
        }
        for s in open.sessions.drain(..) {
            let _ = s.revoked.send(true);
        }
        open.invites.clear();
    }

    /// Spend one of `guest`'s ops: false when its budget is out, or it holds no session.
    pub fn spend_op(&self, guest: u64) -> bool {
        let mut open = self.open.lock();
        let now = Instant::now();
        let Some(session) = open.as_mut().and_then(|o| o.sessions.iter_mut().find(|s| s.guest.id == guest && s.expires > now)) else { return false };
        session.ops.take()
    }

    /// Join what the share remembers of the patch's expressions with `now`, both ways.
    pub fn remember(&self, now: &mut std::collections::HashSet<String>) {
        if let Some(open) = self.open.lock().as_mut() {
            open.known.extend(now.iter().cloned());
            now.extend(open.known.iter().cloned());
        }
    }

    /// The app the guest door serves: the one the host's door serves.
    pub fn set_spa(&self, spa: Spa) {
        *self.spa.lock() = Some(spa);
    }

    pub fn is_open(&self) -> bool {
        self.open.lock().is_some()
    }

    /// The session a cookie's token names, if it is live.
    fn guest(&self, token: &str) -> Option<(Guest, Ending, Arc<Sockets>)> {
        let open = self.open.lock();
        let s = open.as_ref()?.session(token)?;
        Some((s.guest, Ending { revoked: Some(s.revoked.subscribe()), until: Some(s.expires) }, s.sockets.clone()))
    }

    /// The origin the open share is reached at, if one is open.
    fn origin(&self) -> Option<String> {
        self.open.lock().as_ref().map(|o| o.origin.clone())
    }

    /// Trade an invite for a session: the invite loses a use, and an exhausted one goes.
    fn redeem(&self, invite: &str) -> Result<(String, Guest), &'static str> {
        let mut open = self.open.lock();
        let open = open.as_mut().ok_or("nothing is shared")?;
        let now = Instant::now();
        open.invites.retain(|i| i.expires > now && i.uses > 0);
        let i = open.invites.iter_mut().find(|i| same(&i.token, invite)).ok_or("this link was used or has expired")?;
        i.uses -= 1;
        let (role, invite) = (i.role, i.id);
        open.invites.retain(|i| i.uses > 0);
        let id = self.next_guest.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        let guest = Guest { id, role };
        let token = token().map_err(|_| "no randomness")?;
        // A session gone by its own end is dropped as the next one is made.
        open.sessions.retain(|s| s.expires > now);
        open.sessions.push(Session {
            token: token.clone(),
            guest,
            invite,
            since: SystemTime::now(),
            expires: now + self.session_ttl.lock().unwrap_or(SESSION_TTL),
            sockets: Arc::default(),
            revoked: watch::channel(false).0,
            ops: Budget::new(GUEST_OPS),
        });
        Ok((token, guest))
    }
}

/// `share start`: open the guest listener on loopback, at `port` or any free one.
pub fn start(state: &AppState, port: u16, origin: Option<String>, tunnel: bool) -> Result<Value, String> {
    let share = &state.share;
    if share.is_open() {
        return Err("a share is already open: `share stop` ends it".into());
    }
    // The patch as it was before anyone else touched it: what `session load` brings back.
    let checkpoint = checkpoint(state)?;
    // What the host has written so far is the host's: the shapes a guest may bring back.
    let known = crate::guest::shapes(&state.graph.lock());
    // The app the host's door serves; none for a server that serves the API alone.
    let spa = (*share.spa.lock()).unwrap_or(&[]);
    // The guests' copy, from the document as it stands: each later change follows it.
    {
        let doc = state.doc.lock();
        *share.guest_doc.lock() = Some(crate::hide::GuestDoc::of(doc.state(), doc.version()));
    }
    let runtime = tokio::runtime::Handle::try_current().map_err(|_| "the share needs the server's runtime".to_string())?;
    let listener = std::net::TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("could not bind 127.0.0.1:{port}: {e}"))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    // The tunnel is opened before the share is: a share without the address it was asked for is
    // none, and nothing is left listening.
    let tunnel = tunnel.then(|| Tunnel::open(state, port)).transpose()?;
    let origin = match &tunnel {
        Some(t) => t.url.clone(),
        None => origin.unwrap_or_else(|| format!("http://127.0.0.1:{port}")),
    };
    let mut open = share.open.lock();
    if open.is_some() {
        return Err("a share is already open: `share stop` ends it".into());
    }
    let (stop, mut stopped) = watch::channel(());
    let app = guest_app(state.clone(), spa);
    runtime.spawn(async move {
        let Ok(listener) = tokio::net::TcpListener::from_std(listener) else { return };
        use axum::serve::ListenerExt;
        let listener = listener.tap_io(|tcp| {
            let _ = tcp.set_nodelay(true);
        });
        let served = axum::serve(listener, app);
        tokio::select! {
            _ = served => {}
            _ = stopped.changed() => {}
        }
    });
    let tunneled = tunnel.is_some();
    *open = Some(Open { port, origin: origin.clone(), invites: Vec::new(), sessions: Vec::new(), next_invite: 0, known, checkpoint: checkpoint.clone(), tunnel, _stop: stop });
    Ok(json!({ "url": origin, "port": port, "checkpoint": checkpoint, "tunnel": tunneled }))
}

/// How long a tunnel has to print the address it serves at.
pub const TUNNEL_WAIT: Duration = Duration::from_secs(30);

/// The tunnel a share runs: `cloudflared tunnel --url` to the guest door, which prints the address
/// it was given on its log. It lives as long as the share, and no longer than this goofi.
struct Tunnel {
    child: goofi_supervisor::child::Child,
    url: String,
    /// Set when the tunnel's output ends, which is its end.
    ended: Arc<std::sync::atomic::AtomicBool>,
    /// Set when the tunnel says it reached Cloudflare's edge: before that its address answers
    /// nothing, and a fresh name may not resolve yet.
    connected: Arc<std::sync::atomic::AtomicBool>,
}

impl Tunnel {
    fn open(state: &AppState, port: u16) -> Result<Tunnel, String> {
        let (program, wait) = state.share.tunnel_program();
        let found = find_program(&program).ok_or_else(|| {
            format!("`{program}` is not installed: a share reaches the internet through a Cloudflare tunnel; install cloudflared (https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/downloads/) or open the share without `--tunnel`")
        })?;
        let target = format!("http://127.0.0.1:{port}");
        let args = ["tunnel", "--no-autoupdate", "--url", target.as_str()];
        // The tunnel knows nothing of goofi: guarded, it dies with goofi, crash or not, and no
        // address outlives the door it points at.
        let mut cmd = goofi_supervisor::child::guarded(&found);
        cmd.args(args);
        let mut child = goofi_supervisor::child::run("share tunnel", &mut cmd)
            .stdout(goofi_supervisor::child::Out::Null)
            .stderr(goofi_supervisor::child::Out::Pipe)
            .spawn()
            .map_err(|e| format!("could not start `{program}`: {e}"))?;
        let stderr = child.stderr.take().ok_or("the tunnel's log is not piped")?;
        let ended = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel::<Option<String>>();
        let connected = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (state, flag, edge) = (state.clone(), ended.clone(), connected.clone());
        goofi_supervisor::worker::spawn("goofi-share-tunnel", move || {
            use std::io::BufRead;
            let mut told = false;
            // Read to the end, whatever it says after the address: a full pipe would stall it.
            for line in std::io::BufReader::new(stderr).lines() {
                let Ok(line) = line else { break };
                if !told {
                    if let Some(url) = tunnel_address(&line) {
                        told = tx.send(Some(url)).is_ok();
                    }
                }
                if line.contains("Registered tunnel connection") && !edge.swap(true, std::sync::atomic::Ordering::SeqCst) {
                    let _ = changed(&state, Ok(Value::Null));
                }
            }
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = tx.send(None);
            state.share.tunnel_ended(&flag);
            let _ = changed(&state, Ok(Value::Null));
        })
        .map_err(|e| e.to_string())?;
        match rx.recv_timeout(wait) {
            Ok(Some(url)) => Ok(Tunnel { child, url, ended, connected }),
            Ok(None) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                Err(format!("the tunnel ended before it gave an address: is `{program}` working? The log says what it said"))
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                Err(format!("the tunnel gave no address within {} s: the share is not opened", wait.as_secs()))
            }
        }
    }

    fn running(&self) -> bool {
        !self.ended.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl Drop for Tunnel {
    /// A share that ends ends its tunnel: asked, then killed, with whatever it started.
    fn drop(&mut self) {
        let _ = self.child.stop(Duration::from_secs(2));
    }
}

/// The address a tunnel's log line announces: the first `https://` address on a
/// `trycloudflare.com` host, or any `https://` address a stand-in prints alone on its line.
fn tunnel_address(line: &str) -> Option<String> {
    let at = line.find("https://")?;
    let url: String = line[at..].chars().take_while(|c| c.is_ascii_alphanumeric() || "-.:/".contains(*c)).collect();
    let host = url.trim_start_matches("https://").split(['/', ':']).next().unwrap_or_default();
    (host.ends_with(".trycloudflare.com") || line.trim() == url).then(|| url.trim_end_matches('/').to_string())
}

/// `program` as found: a path as given, or the first match on `PATH`.
fn find_program(program: &str) -> Option<std::path::PathBuf> {
    let given = std::path::Path::new(program);
    if given.components().count() > 1 {
        return given.is_file().then(|| given.to_path_buf());
    }
    let exe = if cfg!(windows) { format!("{program}.exe") } else { program.to_string() };
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(&exe)).find(|p| p.is_file())
}


/// Where a share's checkpoints are kept, the newest [`CHECKPOINTS`] of them.
fn checkpoints() -> std::path::PathBuf {
    goofi_supervisor::layout::home().join("share-checkpoints")
}

/// How many share checkpoints are kept: one per share started, the oldest going first.
pub const CHECKPOINTS: usize = 20;

/// Pack the patch as it stands into a fresh checkpoint, and keep the newest few.
fn checkpoint(state: &AppState) -> Result<String, String> {
    let dir = checkpoints();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let at = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let path = dir.join(format!("{at}-{}.gfi", goofi_supervisor::session::nonce_hex(3)?));
    crate::patchfile::pack_to(state, &path).map_err(|e| format!("could not checkpoint the patch before sharing it: {e}"))?;
    let mut kept: Vec<_> = std::fs::read_dir(&dir).map(|d| d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "gfi")).collect()).unwrap_or_default();
    kept.sort();
    for old in kept.iter().rev().skip(CHECKPOINTS) {
        let _ = std::fs::remove_file(old);
    }
    Ok(path.to_string_lossy().into_owned())
}

/// `share stop`: every session revoked, every socket closed, the listener gone.
pub fn stop(state: &AppState) -> Result<Value, String> {
    let closed = state.share.open.lock().take();
    *state.share.guest_doc.lock() = None;
    let Some(open) = closed else { return Ok(json!({ "stopped": false })) };
    for s in &open.sessions {
        let _ = s.revoked.send(true);
    }
    Ok(json!({ "stopped": true, "guests": open.sessions.len() }))
}

/// Tell the host's clients the share changed, when `result` says it did: the whole status, so a
/// client never works out a transition. Passes `result` through.
pub fn changed(state: &AppState, result: Result<Value, String>) -> Result<Value, String> {
    if result.is_ok() {
        state.events.send(crate::event::Event::ShareChanged(status(state)));
    }
    result
}

/// `share invite`: a link for `role`, good `uses` times for `ttl`.
pub fn invite(state: &AppState, role: Role, uses: u32, ttl: Duration) -> Result<Value, String> {
    if uses == 0 {
        return Err("an invite is good at least once".into());
    }
    let mut open = state.share.open.lock();
    let open = open.as_mut().ok_or("nothing is shared: `share start` first")?;
    open.next_invite += 1;
    let token = token()?;
    let id = open.next_invite;
    open.invites.push(Invite { id, token: token.clone(), role, uses, expires: Instant::now() + ttl });
    Ok(json!({ "invite": id, "link": format!("{}/join?k={token}", open.origin), "role": role.name(), "uses": uses, "expires_in_s": ttl.as_secs() }))
}

/// `share kick`: one guest's session revoked, its sockets closed, its cookie dead.
pub fn kick(state: &AppState, guest: u64) -> Result<Value, String> {
    let mut open = state.share.open.lock();
    let open = open.as_mut().ok_or("nothing is shared")?;
    let before = open.sessions.len();
    let mut came_by = None;
    open.sessions.retain(|s| {
        let gone = s.guest.id == guest;
        if gone {
            let _ = s.revoked.send(true);
            came_by = Some(s.invite);
        }
        !gone
    });
    if open.sessions.len() == before {
        return Err(format!("no guest {guest} is here"));
    }
    // The link it came by is spent with it: a guest sent away is not let back by its own link.
    open.invites.retain(|i| Some(i.id) != came_by);
    Ok(json!({ "kicked": guest }))
}

/// `share status`: whether a share is open, where, its live invites and its guests.
pub fn status(state: &AppState) -> Value {
    let open = state.share.open.lock();
    let Some(open) = open.as_ref() else { return json!({ "open": false }) };
    let now = Instant::now();
    let invites: Vec<Value> = open
        .invites
        .iter()
        .filter(|i| i.expires > now && i.uses > 0)
        .map(|i| json!({ "invite": i.id, "role": i.role.name(), "uses": i.uses, "expires_in_s": i.expires.duration_since(now).as_secs() }))
        .collect();
    let guests: Vec<Value> = open
        .sessions
        .iter()
        .map(|s| {
            let since = s.since.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
            json!({ "guest": s.guest.id, "role": s.guest.role.name(), "since": since })
        })
        .collect();
    let tunnel = open.tunnel.as_ref().map(|t| {
        json!({ "url": t.url, "running": t.running(), "connected": t.connected.load(std::sync::atomic::Ordering::SeqCst) })
    });
    json!({ "open": true, "url": open.origin, "port": open.port, "invites": invites, "guests": guests, "checkpoint": open.checkpoint, "tunnel": tunnel })
}

/// A guest let through the guard: who, and what ends its sockets.
#[derive(Clone)]
pub(crate) struct Admitted {
    pub guest: Guest,
    pub ending: Ending,
    /// The socket this request opens, held by the socket's task until it ends.
    pub socket: Option<Arc<Socket>>,
}

/// How long a session lasts before its guest needs a new link.
pub const SESSION_TTL: Duration = Duration::from_secs(24 * 3600);

/// The most sockets one session holds open, and of those, the most presence sockets: each
/// presence socket fans every move out to every peer.
pub const GUEST_SOCKETS: usize = 32;
pub const GUEST_PRESENCE: usize = 2;

/// The sockets a session holds open now.
#[derive(Default)]
pub struct Sockets {
    all: std::sync::atomic::AtomicUsize,
    presence: std::sync::atomic::AtomicUsize,
}

/// One socket a session holds: it gives its place back as it is dropped.
pub struct Socket {
    of: Arc<Sockets>,
    presence: bool,
}

impl Socket {
    fn take(of: &Arc<Sockets>, presence: bool) -> Option<Socket> {
        use std::sync::atomic::Ordering::SeqCst;
        let up = |n: &std::sync::atomic::AtomicUsize, max: usize| n.try_update(SeqCst, SeqCst, |k| (k < max).then_some(k + 1)).is_ok();
        if !up(&of.all, GUEST_SOCKETS) {
            return None;
        }
        if presence && !up(&of.presence, GUEST_PRESENCE) {
            of.all.fetch_sub(1, SeqCst);
            return None;
        }
        Some(Socket { of: of.clone(), presence })
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        use std::sync::atomic::Ordering::SeqCst;
        self.of.all.fetch_sub(1, SeqCst);
        if self.presence {
            self.of.presence.fetch_sub(1, SeqCst);
        }
    }
}

/// The guest door's routes: an allowlist. `/exec`, `/term`, `/mcp` and `/patch.gfi` are not
/// mounted, and a route goofi adds later is absent here until someone decides otherwise.
fn guest_app(state: AppState, spa: Spa) -> Router {
    let routes = Router::new()
        .route("/join", get(join_page).post(join))
        .route("/control", any(control))
        .route("/params/{node}", any(params))
        .route("/presence", any(presence))
        .route("/audio", any(audio))
        .route("/data/{node}/{slot}", any(data))
        .route("/plugins/{id}/{*file}", get(crate::plugins::asset))
        // The host's doors, named so the app's fallback cannot stand in for them: nothing here.
        .route("/exec", any(absent))
        .route("/mcp", any(absent))
        .route("/patch.gfi", any(absent))
        .route("/term/{instance}", any(absent))
        .route("/dev/{*rest}", any(absent))
        .with_state(state.clone());
    let served = if spa.is_empty() {
        routes
    } else {
        // The guest door never serves the development pages.
        routes.fallback(move |uri: axum::http::Uri, headers: HeaderMap| crate::serve_spa_file(spa, uri, headers, false))
    };
    served.layer(axum::middleware::from_fn_with_state(state, guard))
}

/// A host door, absent from the guest's.
async fn absent() -> StatusCode {
    StatusCode::NOT_FOUND
}

/// The guest door's one guard: a live session on every request but `/join`, an origin that is
/// the share's own, and the headers that keep the page from being framed or leaking its address.
async fn guard(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    let headers = req.headers();
    let get = |n: &str| headers.get(n).and_then(|v| v.to_str().ok());
    let spa = (*state.share.spa.lock()).unwrap_or(&[]);
    let origin = state.share.origin();
    let csp = crate::csp(spa, origin.as_deref());
    let refused = |status: StatusCode, why: &'static str| hardened((status, [(header::CACHE_CONTROL, "no-store")], why).into_response(), &csp);
    // A page the guest merely visited reaching in: script cannot set `Sec-Fetch-Site`.
    // A link is followed from anywhere; the invite is spent only from the share's own page.
    let preview = req.uri().path() == "/join" && req.method() == axum::http::Method::GET;
    if matches!(get("sec-fetch-site"), Some("cross-site" | "same-site")) && !preview {
        return refused(StatusCode::FORBIDDEN, "goofi refuses requests from another site.\n");
    }
    let Some(origin) = origin.clone() else {
        return refused(StatusCode::NOT_FOUND, "nothing is shared here any more.\n");
    };
    if let Some(sent) = get(header::ORIGIN.as_str()) {
        if !same_origin(sent, &origin) {
            return refused(StatusCode::FORBIDDEN, "goofi refuses requests from a page it did not serve.\n");
        }
    }
    if req.uri().path() == "/join" {
        let mut res = hardened(next.run(req).await, JOIN_CSP);
        // The page's form posts home with its origin said, which the check above reads.
        res.headers_mut().insert(header::REFERRER_POLICY, HeaderValue::from_static("same-origin"));
        return res;
    }
    let admitted = cookie(headers, COOKIE).and_then(|t| state.share.guest(t));
    let Some((guest, ending, sockets)) = admitted else {
        return refused(StatusCode::UNAUTHORIZED, "this goofi is shared by invitation: ask the host for a link.\n");
    };
    // A socket is held for as long as it lives; past the session's share of them, refused.
    let socket = match headers.get(header::UPGRADE).is_some() {
        true => match Socket::take(&sockets, req.uri().path() == "/presence") {
            Some(socket) => Some(Arc::new(socket)),
            None => return refused(StatusCode::TOO_MANY_REQUESTS, "this guest holds as many sockets as one guest may.\n"),
        },
        false => None,
    };
    req.extensions_mut().insert(Admitted { guest, ending, socket });
    hardened(next.run(req).await, &csp)
}

/// Whether the `Origin` a browser sent is the share's own. A share with no tunnel is reached on
/// loopback, under either spelling of it.
fn same_origin(sent: &str, origin: &str) -> bool {
    sent == origin || origin.strip_prefix("http://127.0.0.1:").is_some_and(|port| sent == format!("http://localhost:{port}"))
}

/// The headers every guest-door answer carries.
fn hardened(mut res: Response, csp: &str) -> Response {
    let h = res.headers_mut();
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    if let Ok(v) = HeaderValue::from_str(csp) {
        h.insert(header::CONTENT_SECURITY_POLICY, v);
    }
    res
}

/// The value of cookie `name`, if the request carries one.
fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v)
}

#[derive(Deserialize)]
struct JoinQuery {
    k: Option<String>,
}

/// The policy of the page `/join` answers: no script, nothing loaded, one form posted home.
const JOIN_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'";

/// `GET /join?k=<invite>`: a page that asks before it spends the invite. A link's preview — a
/// chat app fetching it to show a card — reads this page and spends nothing.
async fn join_page(Query(q): Query<JoinQuery>) -> Response {
    let Some(invite) = q.k.filter(|k| k.len() <= 128 && k.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))) else {
        return (StatusCode::BAD_REQUEST, [(header::CACHE_CONTROL, "no-store")], "this link carries no invite.\n").into_response();
    };
    let page = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><meta name=\"robots\" content=\"noindex\"><title>Join a goofi patch</title>\
         <style>body{{font:16px system-ui,sans-serif;background:#141414;color:#eee;display:grid;place-items:center;height:100vh;margin:0}}button{{font:inherit;padding:.6em 1.4em;border-radius:8px;border:0;background:#6aa9ff;color:#000;cursor:pointer}}</style></head>\
         <body><form method=\"post\" action=\"/join\"><p>You were invited to a goofi patch.</p><input type=\"hidden\" name=\"k\" value=\"{invite}\"><button type=\"submit\" id=\"join\">Join</button></form></body></html>"
    );
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], page).into_response()
}

/// `POST /join` with `k=<invite>`: the invite traded for a session cookie, then the app, with the
/// invite gone from the address bar.
async fn join(State(state): State<AppState>, axum::Form(q): axum::Form<JoinQuery>) -> Response {
    let Some(invite) = q.k else {
        return (StatusCode::BAD_REQUEST, [(header::CACHE_CONTROL, "no-store")], "this link carries no invite.\n").into_response();
    };
    match state.share.redeem(&invite) {
        Ok((session, _)) => {
            let _ = changed(&state, Ok(Value::Null));
            let secure = state.share.origin().is_some_and(|o| o.starts_with("https://"));
            let cookie = format!(
                "{COOKIE}={session}; HttpOnly; SameSite=Strict; Path=/{}",
                if secure { "; Secure" } else { "" }
            );
            let mut res = (StatusCode::SEE_OTHER, [(header::LOCATION, "/"), (header::CACHE_CONTROL, "no-store")]).into_response();
            if let Ok(v) = HeaderValue::from_str(&cookie) {
                res.headers_mut().insert(header::SET_COOKIE, v);
            }
            res
        }
        Err(why) => (StatusCode::GONE, [(header::CACHE_CONTROL, "no-store")], format!("{why}: ask the host for a new link.\n")).into_response(),
    }
}

async fn control(ws: WebSocketUpgrade, State(state): State<AppState>, Extension(a): Extension<Admitted>) -> Response {
    ws.max_message_size(GUEST_FRAME)
        .on_upgrade(move |socket| async move {
            let _held = a.socket;
            crate::handle_control(socket, state, Door::Guest(a.guest), a.ending).await
        })
}

async fn params(ws: WebSocketUpgrade, Path(node): Path<String>, State(state): State<AppState>, Extension(a): Extension<Admitted>) -> Response {
    if !crate::hide::may_stream(&state, &node) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let mut ending = a.ending.or_hidden(&state, &node);
    // A readout keeps nothing to clean: the socket simply ends with the session, or the node's
    // hiding.
    let held = a.socket;
    ws.max_message_size(GUEST_FRAME).on_upgrade(move |socket| async move {
        let _held = held;
        tokio::select! {
            _ = crate::handle_params(socket, state.clone(), node, state.share.beat(Door::Guest(a.guest))) => {}
            _ = ending.wait() => {}
        }
    })
}

async fn presence(ws: WebSocketUpgrade, State(state): State<AppState>, Extension(a): Extension<Admitted>) -> Response {
    ws.max_message_size(crate::presence::FRAME)
        .on_upgrade(move |socket| async move {
            let _held = a.socket;
            crate::presence::handle(socket, &state.presence, Some(a.guest), a.ending, state.share.beat(Door::Guest(a.guest))).await
        })
}

#[derive(Deserialize)]
struct AudioQuery {
    codec: Option<String>,
}

async fn audio(ws: WebSocketUpgrade, Query(q): Query<AudioQuery>, State(state): State<AppState>, Extension(a): Extension<Admitted>) -> Response {
    let Some(codec) = crate::listen::Codec::named(q.codec.as_deref()) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mut ending = a.ending;
    let held = a.socket;
    // The listener's own guard leaves the mix when the future goes.
    ws.max_message_size(GUEST_FRAME).on_upgrade(move |socket| async move {
        let _held = held;
        tokio::select! {
            _ = state.listen.clone().handle(socket, codec) => {}
            _ = ending.wait() => {}
        }
    })
}

async fn data(ws: WebSocketUpgrade, Path((node, slot)): Path<(String, String)>, State(state): State<AppState>, Extension(a): Extension<Admitted>) -> Response {
    if !crate::hide::may_stream(&state, &node) || (node == "variables" && !crate::hide::may_stream_variable(&slot)) {
        return StatusCode::NOT_FOUND.into_response();
    }
    ws.max_message_size(GUEST_FRAME).on_upgrade(move |socket| async move {
        let _held = a.socket;
        let ending = if node == "variables" { a.ending } else { a.ending.or_hidden(&state, &node) };
        crate::handle_data(socket, state, node, slot, ending).await
    })
}

/// The share, held by the state.
pub type Shared = Arc<Share>;
