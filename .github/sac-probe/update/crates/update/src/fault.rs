//! Test hooks: defects that can be switched on, and points at which the process kills itself.
//! Without the `faults` feature every function here is a constant, so the product carries none.

/// Whether the defect `name` is switched on (`GOOFI_UPDATE_BREAK=a,b`).
#[cfg(feature = "faults")]
pub fn broken(name: &str) -> bool {
    std::env::var("GOOFI_UPDATE_BREAK").is_ok_and(|v| v.split(',').any(|b| b == name))
}

#[cfg(not(feature = "faults"))]
pub fn broken(_name: &str) -> bool {
    false
}

/// Die here, with no cleanup, when `GOOFI_UPDATE_KILL_AT` names this point. This stands for a
/// crash or a kill from outside. It does not stand for a power loss: the page cache survives.
#[cfg(feature = "faults")]
pub fn kill_point(name: &str) {
    if std::env::var("GOOFI_UPDATE_KILL_AT").is_ok_and(|v| v == name) {
        eprintln!("fault: killed at {name}");
        #[cfg(unix)]
        unsafe {
            libc::kill(libc::getpid(), libc::SIGKILL);
        }
        std::process::abort();
    }
}

#[cfg(not(feature = "faults"))]
pub fn kill_point(_name: &str) {}

/// Wait here when `GOOFI_UPDATE_SLOW_AT` names this point, for `GOOFI_UPDATE_SLOW_MS`: this
/// makes two updaters overlap for certain.
#[cfg(feature = "faults")]
pub fn slow_point(name: &str) {
    if std::env::var("GOOFI_UPDATE_SLOW_AT").is_ok_and(|v| v == name) {
        let ms = std::env::var("GOOFI_UPDATE_SLOW_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(1000);
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}

#[cfg(not(feature = "faults"))]
pub fn slow_point(_name: &str) {}
