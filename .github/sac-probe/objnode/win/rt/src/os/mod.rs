//! What one system gives this library and another does not: the C names it lends to a node
//! beside those of every system (`lend`), the walk of a stack (`frames`), the name of a system
//! function (`system_name`), and what its thread-locals need. One file for Windows and one for
//! the Unix systems, with the same names in each; no other file of this library names a system.

/// Symbols this library links from the compiler builtins and does not export, and `lend`: the
/// address of one by its name, or null.
#[cfg(any(windows, all(target_os = "linux", target_arch = "aarch64")))]
macro_rules! lend {
    ($($name:ident)*) => {
        extern "C" {
            $(fn $name();)*
        }
        pub fn lend(name: &[u8]) -> *const std::ffi::c_void {
            $(if name == stringify!($name).as_bytes() {
                return $name as *const std::ffi::c_void;
            })*
            std::ptr::null()
        }
    };
}

#[cfg_attr(unix, path = "unix.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod system;
pub use system::*;
