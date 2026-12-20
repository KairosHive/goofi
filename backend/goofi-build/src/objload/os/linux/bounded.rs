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

/// The `syscall` a node calls. A refusal answers -1 with `errno`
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
            super::tally::refuse(format!("the checked `syscall` answers {} alone; it refused {what}", list.join(", ")));
            *libc::__errno_location() = libc::ENOSYS;
            -1
        }
    }
}

/// The `dlsym` a node calls: glibc's `getrandom`, looked up in the
/// default scope, alone (getrandom 0.3 and 0.4 find it so). A refusal answers null.
///
/// # Safety
/// `name` is a NUL-terminated string, as for the system's `dlsym`.
pub unsafe extern "C" fn dlsym(handle: *mut libc::c_void, name: *const libc::c_char) -> *mut libc::c_void {
    let text = if name.is_null() { String::new() } else { std::ffi::CStr::from_ptr(name).to_string_lossy().into_owned() };
    if handle == libc::RTLD_DEFAULT && text == "getrandom" {
        return libc::dlsym(handle, name);
    }
    super::tally::refuse(format!("the checked `dlsym` answers glibc's `getrandom` alone; it refused `{text}`"));
    std::ptr::null_mut()
}

/// The `sched_getaffinity` a node calls: the processors of the
/// calling process or thread alone (`pid` 0, its own process id or thread id). A refusal
/// answers -1 with `EPERM`.
///
/// # Safety
/// `mask` points to `size` bytes, as for the system's function.
pub unsafe extern "C" fn sched_getaffinity(pid: libc::pid_t, size: libc::size_t, mask: *mut libc::cpu_set_t) -> libc::c_int {
    if pid == 0 || pid == libc::getpid() || pid == libc::gettid() {
        return libc::sched_getaffinity(pid, size, mask);
    }
    super::tally::refuse(format!("the checked `sched_getaffinity` answers the calling process alone; it refused process {pid}"));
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
