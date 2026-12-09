//! r8/K: the bounded names. A few C names reach every capability by their signature (a raw
//! system call takes any number; a lookup by name finds any export), but plain crates call them
//! for one harmless purpose: parking_lot_core parks a thread with the Linux futex
//! (`syscall(SYS_futex, ...)`) and finds `WaitOnAddress` on Windows at run time
//! (`GetModuleHandleA`, `GetProcAddress`); `getrandom` and its kin read random bytes with
//! `syscall(SYS_getrandom, ...)`. The system's own function would give such a crate the whole
//! class `system`. The loader binds each of these names to goofi's checked version instead. A
//! checked version answers a fixed list of calls, each one a call that the base list already
//! permits by another name (the futex is what `std::sync` and `WaitOnAddress` do; `getrandom` is
//! what `getentropy` and `ProcessPrng` do). Any other call is refused: it answers as the system
//! does for a call it does not support (`ENOSYS`; a null handle with error 5), and goofi records
//! why (`refusals`) and writes it once to the process's standard error.
//!
//! So the class of each bounded name is that of its list: none. A node with the system grant
//! binds the system's own function from the libraries of its grant, as before.
//!
//! The bound is a capability rule, not a memory rule: the kernel reads and writes the addresses a
//! permitted call names (the futex word, the random bytes' buffer), as for the same call by its
//! base-list name.

use crate::System;

/// Linux: `syscall`, which answers [`linux::ALLOWED`] alone; `dlsym`, which answers glibc's
/// `getrandom` alone (the lookup of `getrandom`'s Linux backend); `sched_getaffinity`, which
/// answers the calling process and thread alone (num_cpus, faer: how many processors this
/// process may use, as std's `available_parallelism`). Only names whose argument decides what
/// they reach are bounded: a name that says what it reaches by itself (`open`, `read`: a file
/// or a descriptor) has its class in the table of `caps`, and the node asks for it at load.
pub const LINUX: &[&str] = &["syscall", "dlsym", "sched_getaffinity"];

/// Windows: the lookup of a module and of an export by name, which answer the modules and
/// exports of [`MODULES`] alone.
pub const WINDOWS: &[&str] = &["GetModuleHandleA", "GetProcAddress"];

/// Windows: the modules the checked `GetModuleHandleA` answers, and the exports the checked
/// `GetProcAddress` answers in each. `WaitOnAddress` and the two wakes are on the base list
/// (`caps`): what `std::sync` calls on Windows. parking_lot_core looks them up by name in the
/// API set of synchronization so that it also runs on Windows 7, where its keyed-event fallback
/// (`ntdll.dll`, which is not on this list) is taken.
pub const MODULES: &[(&str, &[&str])] = &[("api-ms-win-core-synch-l1-2-0.dll", &["WaitOnAddress", "WakeByAddressSingle", "WakeByAddressAll"])];

/// Is `name` (decoration removed) a C name that the loader binds to a checked version on
/// `system`.
pub fn is_bounded(name: &str, system: System) -> bool {
    match system {
        System::Linux => LINUX.contains(&name),
        System::Windows => WINDOWS.contains(&name),
        System::Macos => false,
    }
}

/// The refusals of the checked versions in this process so far, each with its count.
pub fn refusals() -> Vec<(String, u64)> {
    crate::os::refusals()
}

/// The address of goofi's checked version of the bounded name `name` in this process.
pub fn address(name: &str) -> Option<u64> {
    crate::os::checked(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert!(is_bounded("syscall", System::Linux));
        assert!(!is_bounded("syscall", System::Macos));
        assert!(is_bounded("GetProcAddress", System::Windows));
        assert!(!is_bounded("GetModuleHandleW", System::Windows));
        assert!(!is_bounded("dlopen", System::Linux));
        assert!(!is_bounded("open", System::Linux));
        assert!(!is_bounded("read", System::Linux));
    }
}
