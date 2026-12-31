//! The hosted native tier, for every engine: a Rust node built after boot runs its image in a
//! child of goofi's own binary, over the Python subprocess tier's exchange, so its newest build runs.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use goofi_codec::rpc;
use goofi_core::node::NodeManifest;
use crate::loaded::{in_slots, Call, CodecNode};
use goofi_supervisor::child::Child;
use goofi_transport::{Exchange, Hub, Served};

/// The factory of a native host type and its tier: a node whose objects this process linked runs
/// in it, and one built after boot runs in a child of `host`, so a re-authored node's newest
/// build runs.
pub fn factory(
    hub: Arc<Hub>,
    artifact: PathBuf,
    host: Option<PathBuf>,
    manifest: &'static NodeManifest,
) -> Result<(goofi_sdk::node::NodeFactory, goofi_core::node::Isolation), String> {
    Ok(match host {
        Some(host) => (Box::new(move |_| Box::new(node(hub.clone(), host.clone(), artifact.clone(), manifest))), goofi_core::node::Isolation::Hosted),
        None => {
            let loaded = unsafe { crate::loaded::Loaded::open(goofi_build::load(&artifact)?.as_ref()) }?;
            (Box::new(move |_| loaded.instantiate(manifest)), goofi_core::node::Isolation::Native)
        }
    })
}

/// How long the stop waits for the child to release what it holds before it is killed.
const STOP_TIMEOUT: Duration = Duration::from_secs(2);

/// A node whose image runs in a child of `host`, so this process never links it.
fn node(hub: Arc<Hub>, host: PathBuf, artifact: PathBuf, manifest: &'static NodeManifest) -> CodecNode<Spawned> {
    let type_name = manifest.type_name;
    let command = move || {
        let mut cmd = Command::new(&host);
        cmd.arg("host").arg("serve").arg(&artifact).arg(type_name);
        cmd
    };
    CodecNode::new(Spawned::new(hub, format!("native node {type_name} (hosted)"), command, None), in_slots(manifest))
}

/// A node's child, called over the exchange its environment names: spawned on the first call,
/// replaced after a failed one, and handed `stdin` once if there is one.
pub struct Spawned {
    hub: Arc<Hub>,
    name: String,
    command: Box<dyn Fn() -> Command + Send>,
    stdin: Option<String>,
    live: Option<(Child, Exchange)>,
}

impl Spawned {
    pub fn new(hub: Arc<Hub>, name: String, command: impl Fn() -> Command + Send + 'static, stdin: Option<String>) -> Spawned {
        Spawned { hub, name, command: Box::new(command), stdin, live: None }
    }

    fn spawn(&self) -> Result<(Child, Exchange), String> {
        // The parent's end stands first, so the child's ready ring finds a listener.
        let exchange = Exchange::open(&self.hub)?;
        let mut cmd = (self.command)();
        cmd.env(goofi_transport::ENV, exchange.env());
        let mut run = goofi_supervisor::child::run(self.name.clone(), &mut cmd).source(goofi_supervisor::log::source());
        if self.stdin.is_some() {
            run = run.stdin_piped();
        }
        let mut child = run.spawn().map_err(|e| format!("spawn {}: {e}", self.name))?;
        if let Some(text) = &self.stdin {
            // Its write end drops here, and that EOF is where the child stops reading.
            let mut pipe = child.stdin.take().ok_or("the child took no stdin")?;
            pipe.write_all(text.as_bytes()).map_err(|e| format!("write the child's stdin: {e}"))?;
        }
        Ok((child, exchange))
    }
}

impl Call for Spawned {
    fn needs_seed(&mut self) -> bool {
        self.live.is_none()
    }
    fn carrier(&self) -> Arc<dyn goofi_core::Carrier> {
        self.hub.pool().clone()
    }

    /// One call to the child, spawning it first if need be; a child that failed is dropped so
    /// the next call starts a fresh one. A stop is the child's last call, then its end.
    fn call(&mut self, now: f64, request: &[&[u8]]) -> Result<Vec<u8>, String> {
        if rpc::is_stop(request) {
            if let Some(live) = self.live.take() {
                end(live, now);
            }
            return Ok(rpc::done());
        }
        if self.live.is_none() {
            self.live = Some(self.spawn()?);
        }
        let (child, exchange) = self.live.as_mut().expect("spawned");
        let head = now.to_le_bytes();
        let frame: Vec<&[u8]> = std::iter::once(&head[..]).chain(request.iter().copied()).collect();
        let reply = exchange.ask(child, &frame);
        if reply.is_err() {
            // Halted mid-call or failed: it still ends by its stop, as a kill would leave its ports.
            end(self.live.take().expect("spawned"), now);
        }
        reply
    }
}

/// A child's last call, then its end. One that answered its stop leaves by itself and releases
/// its ports on the way; a kill would cut that short, so each half has its own grace.
fn end((mut child, mut exchange): (Child, Exchange), now: f64) {
    let stop = &[&now.to_le_bytes()[..], rpc::STOP];
    let by = std::time::Instant::now() + STOP_TIMEOUT;
    let _ = exchange.send(&mut child, stop).and_then(|seq| exchange.answer(&mut child, seq, Some(by)));
    let _ = child.wait_within(STOP_TIMEOUT);
}

/// The child side, `goofi host …`: `describe <objects>` prints what the node says it is;
/// `serve <objects> <type>` answers the parent's requests until the parent is gone. The type
/// only names the process: a user, and a test, find a node's child by it.
pub fn host_main(args: &[String]) -> i32 {
    let ran = match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["describe", artifact] => goofi_build::load(Path::new(artifact)).map(|opened| println!("{}", opened.describe)),
        ["serve", artifact, _type] => serve(Path::new(artifact)),
        _ => Err("usage: goofi host describe <objects> | serve <objects> <type>".into()),
    };
    match ran {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("goofi host: {e}");
            1
        }
    }
}

fn serve(artifact: &Path) -> Result<(), String> {
    // FIRST, before the objects load, so a child orphaned during a slow load still stops.
    goofi_supervisor::child::watch_parent().map_err(|e| format!("parent-liveness watcher: {e}"))?;
    // SAFETY: `load` matched the objects' build tag against the runtime library before handing it out.
    let loaded = unsafe { crate::loaded::Loaded::open(goofi_build::load(artifact)?.as_ref()) }?;
    let mut served = Served::open_from_env()?;
    let mut raw = loaded.raw(served.pool().clone());
    loop {
        let Some((seq, body)) = served.wait(None)? else { continue };
        let call = rpc::split_call(body.bytes());
        let reply = match &call {
            Ok((now, request)) => raw.call(*now, &[request]).unwrap_or_else(|e| rpc::encode_error_response(&e)),
            Err(e) => rpc::encode_error_response(e),
        };
        served.answer(seq, &reply)?;
        if matches!(call, Ok((_, request)) if rpc::is_stop(&[request])) {
            return Ok(());
        }
    }
}
