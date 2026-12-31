//! A Python node: one child interpreter per node, called over the exchange the hosted tier uses,
//! `[entry][now]` then the codec request.

use std::process::Command;
use std::sync::Arc;

use crate::loaded::CodecNode;
use crate::hosted::Spawned;

/// A Python node in a child interpreter of its own, spawned lazily on its first call.
pub type RemoteNode = CodecNode<Spawned>;

/// The child interpreter that runs `source`, with `env` set in it besides. The source rides
/// stdin, never the environment: Windows caps a whole environment block at 32767 characters.
pub fn subproc_in(hub: Arc<goofi_transport::Hub>, python: impl Into<String>, source: impl Into<String>, env: Vec<(&'static str, String)>) -> Spawned {
    let python = python.into();
    let name = format!("python node ({python})");
    let command = move || {
        let mut cmd = Command::new(&python);
        cmd.arg("-c").arg("import goofi; goofi.serve()").env("PYTHONUNBUFFERED", "1").envs(env.iter().map(|(key, value)| (*key, value.as_str())));
        cmd
    };
    Spawned::new(hub, name, command, Some(source.into()))
}

/// What names a node's `file` to its child, for [`subproc_in`]'s `env`.
pub fn named(file: &std::path::Path) -> (&'static str, String) {
    (goofi_supervisor::child::NODE_FILE_ENV, file.to_string_lossy().into_owned())
}

/// The factory of a Python type: each node of it is a child of `interpreter` running `source`.
pub fn factory(hub: Arc<goofi_transport::Hub>, manifest: &'static goofi_core::node::NodeManifest, file: &std::path::Path, source: String, interpreter: String) -> goofi_sdk::node::NodeFactory {
    let (in_slots, env) = (crate::loaded::in_slots(manifest), vec![named(file)]);
    Box::new(move |_| Box::new(RemoteNode::new(subproc_in(hub.clone(), &interpreter, &source, env.clone()), in_slots.clone())))
}
