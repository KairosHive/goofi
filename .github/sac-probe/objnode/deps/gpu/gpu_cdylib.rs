// The control: the same node file as today's form, a library the system linker makes.
#[forbid(unsafe_code)]
#[path = "Gpu.rs"]
mod node;
probe_sdk::export!(node::Gpu);

/// The host's quiet panic hook, as the runtime library sets it for the objects (`probe_rt_quiet`):
/// a library of today's form carries its own std and its own hook.
#[no_mangle]
pub extern "C" fn probe_quiet() {
    std::panic::set_hook(Box::new(|_| {}));
}
