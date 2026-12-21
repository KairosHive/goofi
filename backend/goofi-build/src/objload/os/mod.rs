//! The operating system's part of the loader. One module for each system gives the same items;
//! `image` is written once on them. No code outside this directory is chosen by a system's
//! `cfg`; `link` and `image` mark there what one system's host alone makes or reads.
//!
//! What each item is, and why the systems cannot share it:
//!
//! - `Runtime::open`, `find`: the runtime library and a name in it. Linux and macOS ask the
//!   dynamic loader (`dlopen`, `dlsym`); Windows has `LoadLibraryExW` and `GetProcAddress`, and
//!   no handle that answers for the whole process, so it opens the libraries of System32 that
//!   hold the C names by name.
//! - `Space::map`: writable memory for the image, near the runtime library where the system
//!   lets the loader choose (Linux: `mmap` with a hint; Windows: `VirtualAlloc` in a hole that
//!   `VirtualQuery` finds). macOS gives executable memory to a process with a hardened runtime
//!   only as `MAP_JIT`, and a `MAP_JIT` mapping cannot be placed (`MAP_FIXED`), so the code and
//!   the data are two mappings there.
//! - `Space::seal`: text to read and execute, constants to read only, and the instruction
//!   cache. Linux: `mprotect`, and the cache instructions of AArch64, which user code may run.
//!   Windows: `VirtualProtect`, `FlushInstructionCache`. macOS: the bytes are copied in while
//!   the thread's view of `MAP_JIT` memory is writable (`pthread_jit_write_protect_np`), then
//!   `sys_icache_invalidate`. `Space::release` gives the memory of a failed load back.
//! - `register`: the unwinder of the system. libgcc (Linux) takes a whole `.eh_frame`;
//!   libunwind (macOS) takes one FDE at a time; Windows takes a sorted function table
//!   (`RtlAddFunctionTable`).
//! - `link`: the host of the link (`link::Host`), which answers a name and, for a thread-local
//!   of the runtime library, the handle its format reaches it by: ELF glibc's pair for
//!   `__tls_get_addr` or a TLS descriptor, Mach-O the variable's descriptor.
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
compile_error!("the loader links the objects of Linux, Windows and macOS");
