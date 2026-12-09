// What goofi-build writes around a node file: the node is safe Rust, the entry is the SDK's macro.
#[forbid(unsafe_code)]
#[path = "Reach.rs"]
mod node;
probe_sdk::export!(node::Reach);

// The build tag of the runtime library this object was compiled for (see probe_rt): a link
// against another build is refused by name, before any code of the object runs.
// `BUILD` is a placeholder: the build step writes the runtime's tag here (`objhost tag`).
extern "C" {
    #[link_name = "probe_rt_tag_BUILD"]
    static RT_TAG: u8;
}
#[used]
static RT_TAG_REF: &u8 = unsafe { &RT_TAG };
