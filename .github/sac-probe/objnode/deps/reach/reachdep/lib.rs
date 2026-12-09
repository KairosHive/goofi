//! r7/H control: a dependency that really calls the C `syscall` (the thread id, a harmless
//! question), so a node that calls `tid` must still be asked for the `system` grant.
#[cfg(target_os = "linux")]
pub fn tid() -> i64 {
    // SAFETY: SYS_gettid takes no argument and cannot fail.
    unsafe { libc::syscall(libc::SYS_gettid) }
}

#[cfg(not(target_os = "linux"))]
pub fn tid() -> i64 {
    1
}
