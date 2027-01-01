//! goofi's runtime library: std, the SDK and the crates a node may use, as ONE Rust `dylib`.
//! A node is a library that `goofi_build` links against this one alone: every Rust symbol that the
//! node does not define comes from here.

pub extern crate goofi_core;
pub extern crate goofi_sdk;
pub extern crate libm;
pub extern crate realfft;
pub extern crate rustfft;

/// How this build lays a frame out, for the program that opens it ([`goofi_core::LAYOUT`]).
#[no_mangle]
pub extern "C" fn goofi_rt_layout() -> u64 {
    goofi_core::LAYOUT
}
