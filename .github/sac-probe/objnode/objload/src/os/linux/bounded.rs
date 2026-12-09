//! Linux: the checked `syscall`.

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
            super::tally::refuse(format!(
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
    super::tally::refuse(format!("the checked `dlsym` of a node without the system grant answers glibc's `getrandom` alone; it refused `{text}` (grant `system` to this node to allow it)"));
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
    super::tally::refuse(format!("the checked `sched_getaffinity` of a node without the system grant answers the calling process alone; it refused process {pid} (grant `system` to this node to allow it)"));
    *libc::__errno_location() = libc::EPERM;
    -1
}

/// The address of goofi's checked version of the bounded name `name`.
pub(crate) fn checked(name: &str) -> Option<u64> {
    match name {
        "syscall" => Some(syscall as *const () as u64),
        "dlsym" => Some(dlsym as *const () as u64),
        "sched_getaffinity" => Some(sched_getaffinity as *const () as u64),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    /// The checked `syscall` answers its list and refuses the rest with `ENOSYS`, and says why.
    #[test]
    fn checked_syscall() {
        use libc::c_long;
        // SAFETY: each call names memory of this test or no memory at all.
        unsafe {
            let call = |n: c_long, a: c_long, b: c_long, c: c_long| super::syscall(n, a, b, c, 0, 0, 0);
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
        let said = super::super::tally::refusals();
        assert!(said.iter().any(|(w, _)| w.contains("refused system call") && w.contains("grant `system`")), "{said:?}");
        assert!(said.iter().any(|(w, _)| w.contains("not private")), "{said:?}");
    }

    /// The checked `dlsym` answers glibc's `getrandom` alone; the checked `sched_getaffinity` the
    /// calling process alone.
    #[test]
    fn checked_lookup_and_affinity() {
        // SAFETY: each call names memory of this test.
        unsafe {
            assert!(!super::dlsym(libc::RTLD_DEFAULT, c"getrandom".as_ptr()).is_null());
            assert!(super::dlsym(libc::RTLD_DEFAULT, c"system".as_ptr()).is_null());
            let mut set: libc::cpu_set_t = std::mem::zeroed();
            assert_eq!(super::sched_getaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &mut set), 0);
            assert_eq!(super::sched_getaffinity(1, std::mem::size_of::<libc::cpu_set_t>(), &mut set), -1);
        }
    }
}
