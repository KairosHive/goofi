// What goofi-build writes around a node file: the node is safe Rust, the entry is the SDK's macro.
#[forbid(unsafe_code)]
#[path = "Crates.rs"]
mod node;
probe_sdk::export!(node::Crates);

extern "C" {
    #[link_name = "probe_rt_tag_BUILD"]
    static RT_TAG: u8;
}
#[used]
static RT_TAG_REF: &u8 = unsafe { &RT_TAG };
