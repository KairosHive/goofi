// What goofi-build writes around a node file: the node is safe Rust, the entry is the SDK's macro.
#[forbid(unsafe_code)]
#[path = "Script.rs"]
mod node;
probe_sdk::export!(node::Script);
