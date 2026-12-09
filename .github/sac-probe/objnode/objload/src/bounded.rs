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

/// The refusals of the checked versions so far, each with the number of times it happened, in
/// the order of the first time.
static REFUSALS: std::sync::Mutex<Vec<(String, u64)>> = std::sync::Mutex::new(Vec::new());

/// The refusals of the checked versions in this process so far, each with its count.
pub fn refusals() -> Vec<(String, u64)> {
    REFUSALS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The most refusals with different texts that are kept: a node decides the text (a name it
/// looks up, a call number), so the list has a bound.
#[cfg(any(target_os = "linux", windows))]
const KEPT: usize = 64;

/// Record a refusal; write it to the standard error the first time. After [`KEPT`] different
/// refusals a new one is counted in the last entry and not written.
#[cfg(any(target_os = "linux", windows))]
fn refuse(why: String) {
    let mut list = REFUSALS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(at) = list.iter().position(|(w, _)| *w == why) {
        list[at].1 += 1;
    } else if list.len() < KEPT {
        eprintln!("goofi: {why}");
        list.push((why, 1));
    } else if list.len() == KEPT {
        eprintln!("goofi: more refusals of the checked names follow; they are counted and not written");
        list.push(("more refusals of the checked names".into(), 1));
    } else {
        list[KEPT].1 += 1;
    }
}

/// The address of goofi's checked version of the bounded name `name` in this process.
pub fn address(name: &str) -> Option<u64> {
    #[cfg(target_os = "linux")]
    return match name {
        "syscall" => Some(linux::syscall as *const () as u64),
        "dlsym" => Some(linux::dlsym as *const () as u64),
        "sched_getaffinity" => Some(linux::sched_getaffinity as *const () as u64),
        _ => None,
    };
    #[cfg(windows)]
    return match name {
        "GetModuleHandleA" => Some(win::get_module_handle_a as *const () as u64),
        "GetProcAddress" => Some(win::get_proc_address as *const () as u64),
        _ => None,
    };
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = name;
        None
    }
}

/// Linux: the checked `syscall`.
#[cfg(target_os = "linux")]
pub mod linux {
    use libc::c_long;

    /// The system calls the checked `syscall` answers, by the number of this architecture
    /// (x86-64 and AArch64 have their own numbers; the `libc` constants follow the target):
    /// - `futex`, private (`FUTEX_PRIVATE_FLAG`) wait and wake, plain or with a bit set: a wait
    ///   on a word of this process and the wake of its waiters, as `std::sync` and the thread
    ///   parker do;
    /// - `gettid`: the id of the calling thread;
    /// - `getrandom`, with the flags `GRND_NONBLOCK`, `GRND_RANDOM`, `GRND_INSECURE`: random bytes
    ///   of the kernel into the caller's buffer.
    pub const ALLOWED: &[(c_long, &str)] = &[(libc::SYS_futex, "futex"), (libc::SYS_gettid, "gettid"), (libc::SYS_getrandom, "getrandom")];

    /// Why the call `n` with the first three arguments `a`, `b`, `c` is outside the list, or Ok.
    pub fn check(n: c_long, _a: c_long, b: c_long, c: c_long) -> Result<(), String> {
        if n == libc::SYS_gettid {
            return Ok(());
        }
        if n == libc::SYS_getrandom {
            let flags = libc::GRND_NONBLOCK | libc::GRND_RANDOM | libc::GRND_INSECURE;
            return match c as libc::c_uint & !flags {
                0 => Ok(()),
                other => Err(format!("getrandom with the flags {other:#x}")),
            };
        }
        if n == libc::SYS_futex {
            let op = b as libc::c_int;
            if op & libc::FUTEX_PRIVATE_FLAG == 0 {
                return Err(format!("futex operation {op:#x}, which is not private to this process (no FUTEX_PRIVATE_FLAG)"));
            }
            let cmd = op & !(libc::FUTEX_PRIVATE_FLAG | libc::FUTEX_CLOCK_REALTIME);
            return match [libc::FUTEX_WAIT, libc::FUTEX_WAKE, libc::FUTEX_WAIT_BITSET, libc::FUTEX_WAKE_BITSET].contains(&cmd) {
                true => Ok(()),
                false => Err(format!("futex operation {op:#x} (only wait and wake)")),
            };
        }
        Err(format!("system call {n} of {}", std::env::consts::ARCH))
    }

    /// The `syscall` a node without the system grant calls. A refusal answers -1 with `errno`
    /// `ENOSYS`, as the kernel answers a call it does not have.
    ///
    /// The C function is variadic. On x86-64 and AArch64 Linux a variadic integer argument goes
    /// where a named one goes (registers, then the stack), so seven named `long` arguments read
    /// what the caller passed; an argument the caller did not pass is read and never used, as
    /// glibc's own `syscall` does.
    ///
    /// # Safety
    /// As for the system's `syscall`: a permitted call reads and writes the addresses its
    /// arguments name.
    pub unsafe extern "C" fn syscall(n: c_long, a: c_long, b: c_long, c: c_long, d: c_long, e: c_long, f: c_long) -> c_long {
        match check(n, a, b, c) {
            Ok(()) => libc::syscall(n, a, b, c, d, e, f),
            Err(what) => {
                let list: Vec<&str> = ALLOWED.iter().map(|(_, name)| *name).collect();
                super::refuse(format!(
                    "the checked `syscall` of a node without the system grant answers {} alone; it refused {what} (grant `system` to this node to allow it)",
                    list.join(", ")
                ));
                *libc::__errno_location() = libc::ENOSYS;
                -1
            }
        }
    }

    /// The `dlsym` a node without the system grant calls: glibc's `getrandom`, looked up in the
    /// default scope, alone (getrandom 0.3 and 0.4 find it so). A refusal answers null.
    ///
    /// # Safety
    /// `name` is a NUL-terminated string, as for the system's `dlsym`.
    pub unsafe extern "C" fn dlsym(handle: *mut libc::c_void, name: *const libc::c_char) -> *mut libc::c_void {
        let text = if name.is_null() { String::new() } else { std::ffi::CStr::from_ptr(name).to_string_lossy().into_owned() };
        if handle == libc::RTLD_DEFAULT && text == "getrandom" {
            return libc::dlsym(handle, name);
        }
        super::refuse(format!("the checked `dlsym` of a node without the system grant answers glibc's `getrandom` alone; it refused `{text}` (grant `system` to this node to allow it)"));
        std::ptr::null_mut()
    }

    /// The `sched_getaffinity` a node without the system grant calls: the processors of the
    /// calling process or thread alone (`pid` 0, its own process id or thread id). A refusal
    /// answers -1 with `EPERM`.
    ///
    /// # Safety
    /// `mask` points to `size` bytes, as for the system's function.
    pub unsafe extern "C" fn sched_getaffinity(pid: libc::pid_t, size: libc::size_t, mask: *mut libc::cpu_set_t) -> libc::c_int {
        if pid == 0 || pid == libc::getpid() || pid == libc::gettid() {
            return libc::sched_getaffinity(pid, size, mask);
        }
        super::refuse(format!("the checked `sched_getaffinity` of a node without the system grant answers the calling process alone; it refused process {pid} (grant `system` to this node to allow it)"));
        *libc::__errno_location() = libc::EPERM;
        -1
    }
}

/// Windows: the checked `GetModuleHandleA` and `GetProcAddress`.
#[cfg(windows)]
pub mod win {
    use std::ffi::{c_void, CStr, CString};

    const ERROR_ACCESS_DENIED: u32 = 5;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleA(name: *const u8) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
        fn SetLastError(code: u32);
    }

    fn refused(what: String) -> *mut c_void {
        let modules: Vec<String> = super::MODULES.iter().map(|(m, names)| format!("{m} ({})", names.join(", "))).collect();
        super::refuse(format!(
            "the checked module lookup of a node without the system grant answers {} alone; it refused {what} (grant `system` to this node to allow it)",
            modules.join("; ")
        ));
        // SAFETY: sets this thread's last error.
        unsafe { SetLastError(ERROR_ACCESS_DENIED) };
        std::ptr::null_mut()
    }

    /// The `GetModuleHandleA` a node without the system grant calls: a module of
    /// [`super::MODULES`], by its name in any case. A refusal answers null with error 5.
    ///
    /// # Safety
    /// `name` is null or a NUL-terminated string, as for the system's function.
    pub unsafe extern "system" fn get_module_handle_a(name: *const u8) -> *mut c_void {
        if name.is_null() {
            return refused("the module of the program (a null name)".into());
        }
        let text = CStr::from_ptr(name.cast()).to_string_lossy();
        match super::MODULES.iter().any(|(m, _)| m.eq_ignore_ascii_case(&text)) {
            true => GetModuleHandleA(name),
            false => refused(format!("the module `{text}`")),
        }
    }

    /// The `GetProcAddress` a node without the system grant calls: an export of
    /// [`super::MODULES`] by name, from the handle the checked `GetModuleHandleA` answers for its
    /// module. A refusal answers null with error 5.
    ///
    /// # Safety
    /// `name` is a NUL-terminated string or an ordinal in its low word, as for the system's
    /// function.
    pub unsafe extern "system" fn get_proc_address(module: *mut c_void, name: *const u8) -> *mut c_void {
        if (name as usize) >> 16 == 0 {
            return refused(format!("the export with the ordinal {} (by name only)", name as usize));
        }
        let text = CStr::from_ptr(name.cast()).to_string_lossy();
        for (m, names) in super::MODULES {
            let Ok(c) = CString::new(*m) else { continue };
            let handle = GetModuleHandleA(c.as_ptr().cast());
            if !handle.is_null() && handle == module && names.contains(&&*text) {
                return GetProcAddress(module, name);
            }
        }
        refused(format!("the export `{text}` of the module at {module:p}"))
    }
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

    /// The checked `syscall` answers its list and refuses the rest with `ENOSYS`, and says why.
    #[cfg(target_os = "linux")]
    #[test]
    fn checked_syscall() {
        use libc::c_long;
        // SAFETY: each call names memory of this test or no memory at all.
        unsafe {
            let call = |n: c_long, a: c_long, b: c_long, c: c_long| linux::syscall(n, a, b, c, 0, 0, 0);
            assert!(call(libc::SYS_gettid, 0, 0, 0) > 0);
            let word = 0i32;
            let private_wake = (libc::FUTEX_WAKE | libc::FUTEX_PRIVATE_FLAG) as c_long;
            assert_eq!(call(libc::SYS_futex, &word as *const i32 as c_long, private_wake, 1), 0);
            let mut buf = [0u8; 16];
            assert_eq!(call(libc::SYS_getrandom, buf.as_mut_ptr() as c_long, 16, 0), 16);
            for (n, a, b, c) in [(libc::SYS_getpid, 0, 0, 0), (libc::SYS_futex, &word as *const i32 as c_long, libc::FUTEX_WAKE as c_long, 1), (libc::SYS_futex, 0, (libc::FUTEX_CMP_REQUEUE | libc::FUTEX_PRIVATE_FLAG) as c_long, 0), (libc::SYS_getrandom, buf.as_mut_ptr() as c_long, 16, 0x40)] {
                *libc::__errno_location() = 0;
                assert_eq!(call(n, a, b, c), -1, "call {n} {b:#x}");
                assert_eq!(*libc::__errno_location(), libc::ENOSYS);
            }
        }
        let said = refusals();
        assert!(said.iter().any(|(w, _)| w.contains("refused system call") && w.contains("grant `system`")), "{said:?}");
        assert!(said.iter().any(|(w, _)| w.contains("not private")), "{said:?}");
    }

    /// The checked `dlsym` answers glibc's `getrandom` alone; the checked `sched_getaffinity` the
    /// calling process alone.
    #[cfg(target_os = "linux")]
    #[test]
    fn checked_lookup_and_affinity() {
        // SAFETY: each call names memory of this test.
        unsafe {
            assert!(!linux::dlsym(libc::RTLD_DEFAULT, c"getrandom".as_ptr()).is_null());
            assert!(linux::dlsym(libc::RTLD_DEFAULT, c"system".as_ptr()).is_null());
            let mut set: libc::cpu_set_t = std::mem::zeroed();
            assert_eq!(linux::sched_getaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &mut set), 0);
            assert_eq!(linux::sched_getaffinity(1, std::mem::size_of::<libc::cpu_set_t>(), &mut set), -1);
        }
    }
}
