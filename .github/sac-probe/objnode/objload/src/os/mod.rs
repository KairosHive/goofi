//! The operating system's part of the loader. One module for each system gives the same items;
//! `crate::image` is written once on them. Nothing outside this directory names a system in a
//! `cfg`.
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
//!   cache. Linux: `mprotect` (or a sealed memfd over the text), and the cache instructions of
//!   AArch64, which user code may run. Windows: `VirtualProtect`, `FlushInstructionCache`.
//!   macOS: the bytes are copied in while the thread's view of `MAP_JIT` memory is writable
//!   (`pthread_jit_write_protect_np`), then `sys_icache_invalidate`.
//! - `Space::retire`: no access, and the range stays taken (`mmap(PROT_NONE)` over it;
//!   `VirtualFree(MEM_DECOMMIT)`). `Space::release` gives it back (`munmap`;
//!   `VirtualFree(MEM_RELEASE)`), `Space::bytes` counts it: the bound of `image::RETIRED`.
//! - `Unwind::register`, `remove`: the unwinder of the system. libgcc (Linux) takes a whole
//!   `.eh_frame`; libunwind (macOS) takes one FDE at a time; Windows takes a sorted function
//!   table (`RtlAddFunctionTable`) and, with shadow stacks, the addresses where a `catch`
//!   continues.
//! - `link` and `Place`: the thread-local model. The compiler's code reaches a thread-local in
//!   the way of its format: ELF through `__tls_get_addr` or an offset from the thread pointer,
//!   COFF through the module's slot in the thread's array (`_tls_index`), Mach-O through a
//!   descriptor's function. Each needs its own storage from the system, which the system's
//!   host gives the link as one fact (`link::Block`). The room is one arena in each thread, of
//!   the same size on each system, with places by one rule (`crate::places`): the host
//!   executable's static block (Linux), the runtime library's block (Windows), a block behind
//!   one pthread key (macOS).
//! - `HERE`: the system whose C names an object may use.
//! - `Libraries`: the libraries of the system that a grant names, and a C name in them. Linux
//!   and macOS share the code (`libraries.rs`: `dlopen`, `dlsym`, `dladdr`) and differ in what a
//!   library of the system is and where a name may bind from (`grants`): a root-owned file of
//!   the library directories and the kernel's vDSO, or an image of the dyld shared cache and
//!   those it re-exports. Windows loads a DLL from System32 and binds by the import records of
//!   the archives, which name the DLL of each symbol; the other two formats have no such record.
//! - `checked`, `refusals`: goofi's own version of a bounded name. The names are the system's
//!   (`syscall`, `dlsym`, `sched_getaffinity` of Linux; `GetModuleHandleA`, `GetProcAddress` of
//!   Windows; none of macOS), and each version calls the system function it stands for.
//! - `identity`: what the memo's key holds of a file. A Unix file has a change time that no
//!   program of the user can set. The owner of a Windows file can set each of its times; the
//!   stamp there is the update sequence number of the volume's change journal, and a volume
//!   without a journal gives none.
//!
//! `unix.rs` and `libraries.rs` are the code Linux and macOS share; `tally.rs` is the code
//! Linux and Windows share. Each system's module names them by path.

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
compile_error!("objload links the objects of Linux, Windows and macOS");
