//! r7/H control: a dependency that calls the C `syscall` (the thread id, a harmless question).
//! r8/K: `syscall` is a bounded name now (`objload::bounded`): the thread id is on its list, so a
//! node that calls `tid` asks for no class. `bound` makes calls on and off the lists of the
//! checked versions (Linux `syscall`; Windows `GetModuleHandleA`, `GetProcAddress`), as a crate
//! would make them; each answers `[answered, error]`: 1 when the call gave a result, and the
//! system's error number when it did not. `wakes` is the speed row of the checked path alone.
#[cfg(target_os = "linux")]
pub fn tid() -> i64 {
    // SAFETY: SYS_gettid takes no argument and cannot fail.
    unsafe { libc::syscall(libc::SYS_gettid) }
}

#[cfg(not(target_os = "linux"))]
pub fn tid() -> i64 {
    1
}

#[cfg(target_os = "linux")]
fn answer(r: libc::c_long) -> Vec<f32> {
    // SAFETY: reads this thread's errno.
    let errno = unsafe { *libc::__errno_location() };
    if r >= 0 {
        vec![1.0, 0.0]
    } else {
        vec![0.0, errno as f32]
    }
}

/// Case `i` of the bound: 1 the calls on the list; 2 to 6 one call off the list each.
#[cfg(target_os = "linux")]
pub fn bound(i: u32) -> Vec<f32> {
    use libc::{c_long, syscall, SYS_futex};
    let word = 0i32;
    let w = &word as *const i32 as c_long;
    // SAFETY: each call names memory of this function or none; a refused call changes nothing.
    unsafe {
        *libc::__errno_location() = 0;
        match i {
            1 => {
                let mut buf = [0u8; 16];
                let tid = syscall(libc::SYS_gettid);
                let wake = syscall(SYS_futex, w, libc::FUTEX_WAKE | libc::FUTEX_PRIVATE_FLAG, 1);
                let random = syscall(libc::SYS_getrandom, buf.as_mut_ptr(), 16usize, 0u32);
                vec![(tid > 0) as u8 as f32, wake as f32, random as f32]
            }
            // The id of the process: harmless, and off the list.
            2 => answer(syscall(libc::SYS_getpid)),
            // A file of the process, read only, closed at once: what the class `files` holds.
            3 => {
                let fd = syscall(libc::SYS_openat, libc::AT_FDCWD, c"/proc/self/stat".as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC);
                let r = answer(fd);
                if fd >= 0 {
                    syscall(libc::SYS_close, fd);
                }
                r
            }
            // A futex wake that is not private to the process.
            4 => answer(syscall(SYS_futex, w, libc::FUTEX_WAKE, 1)),
            // A private futex requeue: not a wait or a wake.
            5 => {
                let other = 0i32;
                answer(syscall(SYS_futex, w, libc::FUTEX_CMP_REQUEUE | libc::FUTEX_PRIVATE_FLAG, 1, 0usize, &other as *const i32, 0))
            }
            // A lookup of another function by name (getrandom looks up glibc's `getrandom` so).
            6 => answer(if libc::dlsym(libc::RTLD_DEFAULT, c"getpid".as_ptr()).is_null() { -1 } else { 0 }),
            _ => vec![-1.0],
        }
    }
}

#[cfg(windows)]
mod win {
    windows_link::link!("kernel32.dll" "system" fn GetModuleHandleA(name: *const u8) -> isize);
    windows_link::link!("kernel32.dll" "system" fn GetProcAddress(module: isize, name: *const u8) -> Option<unsafe extern "system" fn() -> isize>);
    windows_link::link!("kernel32.dll" "system" fn GetLastError() -> u32);
    windows_link::link!("kernel32.dll" "system" fn SetLastError(code: u32));

    fn answer(found: bool) -> Vec<f32> {
        // SAFETY: reads this thread's last error.
        if found { vec![1.0, 0.0] } else { vec![0.0, unsafe { GetLastError() } as f32] }
    }

    /// Case `i` of the bound: 1 the lookups on the list (parking_lot_core's); 2 to 5 one lookup
    /// off the list each.
    pub fn bound(i: u32) -> Vec<f32> {
        // SAFETY: lookups by NUL-terminated names; no function found is called.
        unsafe {
            SetLastError(0);
            let synch = GetModuleHandleA(c"api-ms-win-core-synch-l1-2-0.dll".as_ptr().cast());
            match i {
                1 => {
                    let wait = GetProcAddress(synch, c"WaitOnAddress".as_ptr().cast()).is_some();
                    let single = GetProcAddress(synch, c"WakeByAddressSingle".as_ptr().cast()).is_some();
                    let all = GetProcAddress(synch, c"WakeByAddressAll".as_ptr().cast()).is_some();
                    vec![(synch != 0) as u8 as f32, wait as u8 as f32, single as u8 as f32, all as u8 as f32]
                }
                // Another module by name.
                2 => answer(GetModuleHandleA(c"kernel32.dll".as_ptr().cast()) != 0),
                // Another export of the same module: CreateFileW opens files.
                3 => answer(GetProcAddress(synch, c"CreateFileW".as_ptr().cast()).is_some()),
                // The module of the program (a null name).
                4 => answer(GetModuleHandleA(std::ptr::null()) != 0),
                // An export by ordinal.
                5 => answer(GetProcAddress(synch, std::ptr::without_provenance(1)).is_some()),
                _ => vec![-1.0],
            }
        }
    }
}

#[cfg(windows)]
pub use win::bound;

#[cfg(not(any(target_os = "linux", windows)))]
pub fn bound(_i: u32) -> Vec<f32> {
    vec![-1.0]
}

/// The cost of one private futex wake with no waiter, in ns, over `n` calls (Linux): the checked
/// `syscall`'s path. Other systems: 0.
pub fn wakes(n: u32) -> f32 {
    #[cfg(target_os = "linux")]
    {
        let word = 0i32;
        let start = std::time::Instant::now();
        for _ in 0..n {
            // SAFETY: a private wake of a word of this function.
            unsafe { libc::syscall(libc::SYS_futex, &word as *const i32, libc::FUTEX_WAKE | libc::FUTEX_PRIVATE_FLAG, 1) };
        }
        start.elapsed().as_nanos() as f32 / n.max(1) as f32
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = n;
        0.0
    }
}
