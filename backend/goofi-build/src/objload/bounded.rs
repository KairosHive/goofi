//! The bounded names. A few C names reach every capability by their signature (a raw
//! system call takes any number; a lookup by name finds any export), but plain crates call them
//! for one harmless purpose: parking_lot_core parks a thread with the Linux futex
//! (`syscall(SYS_futex, ...)`) and finds `WaitOnAddress` on Windows at run time
//! (`GetModuleHandleA`, `GetProcAddress`); `getrandom` and its kin read random bytes with
//! `syscall(SYS_getrandom, ...)`. The system's own function would give such a crate the whole
//! class `system`. The loader binds each of these names to goofi's checked version instead. A
//! checked version answers a fixed list of calls, each one a call that the base list already
//! permits by another name (the futex is what `std::sync` and `WaitOnAddress` do; `getrandom` is
//! what `getentropy` and `ProcessPrng` do). Any other call is refused: it answers as the system
//! does for a call it does not support (`ENOSYS`; a null handle with error 5), and goofi writes
//! why once to the process's standard error.
//!
//! So the class of each bounded name is that of its list: none.
//!
//! The bound is a capability rule, not a memory rule: the kernel reads and writes the addresses a
//! permitted call names (the futex word, the random bytes' buffer), as for the same call by its
//! base-list name.

use crate::objload::System;

/// Linux: `syscall`, which answers the list of `os::linux::bounded` alone; `dlsym`, which answers glibc's
/// `getrandom` alone (the lookup of `getrandom`'s Linux backend); `sched_getaffinity`, which
/// answers the calling process and thread alone (num_cpus, faer: how many processors this
/// process may use, as std's `available_parallelism`). Only names whose argument decides what
/// they reach are bounded: a name that says what it reaches by itself (`open`, `read`: a file
/// or a descriptor) has its class in the table of `caps`, and the node asks for it at load.
pub const LINUX: &[&str] = &["syscall", "dlsym", "sched_getaffinity"];

/// Windows: the lookup of a module and of an export by name, which answer the modules and
/// exports of the list of `os::windows::bounded` alone.
pub const WINDOWS: &[&str] = &["GetModuleHandleA", "GetProcAddress"];

/// Is `name` (decoration removed) a C name that the loader binds to a checked version on
/// `system`.
pub fn is_bounded(name: &str, system: System) -> bool {
    match system {
        System::Linux => LINUX.contains(&name),
        System::Windows => WINDOWS.contains(&name),
        System::Macos => false,
    }
}
