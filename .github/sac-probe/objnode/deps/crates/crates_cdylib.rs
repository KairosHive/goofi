// The control: the same node file as today's form, a library the system linker makes.
#[forbid(unsafe_code)]
#[path = "Crates.rs"]
mod node;
probe_sdk::export!(node::Crates);

/// The host's quiet panic hook (see `deps/sys/sys_cdylib.rs`).
#[no_mangle]
pub extern "C" fn probe_quiet() {
    std::panic::set_hook(Box::new(|_| {}));
}
