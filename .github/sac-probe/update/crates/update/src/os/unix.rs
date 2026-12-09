//! The Unix side of [`super`]: Linux and macOS.

use std::fs::{self, File};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::io::AsRawFd;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

pub fn rename(from: &Path, to: &Path, durable: bool) -> io::Result<()> {
    fs::rename(from, to)?;
    if durable {
        sync_dir(to.parent().unwrap_or(Path::new(".")))?;
    }
    Ok(())
}

/// `sync_all` is `fsync`; on macOS the standard library asks for `F_FULLFSYNC`, which also empties
/// the drive's own cache.
pub fn sync_dir(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}

pub fn sync_file(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

/// `fsync` alone. On Linux this is the whole flush. On macOS the system then gave the file to
/// the drive, and the `F_FULLFSYNC` of any file empties the cache of the drive.
pub fn write_out(path: &Path) -> io::Result<()> {
    let file = File::open(path)?;
    loop {
        match unsafe { libc::fsync(file.as_raw_fd()) } {
            0 => return Ok(()),
            _ => match io::Error::last_os_error() {
                e if e.kind() == io::ErrorKind::Interrupted => continue,
                e => return Err(e),
            },
        }
    }
}

pub fn write_out_dir(dir: &Path) -> io::Result<()> {
    write_out(dir)
}

pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    fs::read(path)
}

pub fn free_space(dir: &Path) -> Option<u64> {
    let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(path.as_ptr(), &mut stat) } != 0 {
        return None;
    }
    Some(stat.f_bavail as u64 * stat.f_frsize as u64)
}

pub fn program() -> io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    Ok(fs::canonicalize(&exe).unwrap_or(exe))
}

pub fn file_url_path(rest: &str) -> &str {
    rest
}

pub fn shown_version(_key: &str, _version: &str) -> Option<String> {
    None
}

pub fn running_mark() {}

/// The program that opens a URL with the application of the user's choice. Its end is not
/// waited for: on a desktop with no rule for the URL, `xdg-open` runs the browser itself.
const OPENER: &str = if cfg!(target_os = "macos") { "/usr/bin/open" } else { "xdg-open" };

pub fn open(url: &str) -> io::Result<()> {
    let mut opener = Command::new(OPENER).arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    std::thread::spawn(move || opener.wait());
    Ok(())
}

pub fn exit_code(status: ExitStatus) -> i32 {
    match status.signal() {
        Some(signal) => 128 + signal,
        None => status.code().unwrap_or(1),
    }
}

#[cfg(feature = "faults")]
pub fn die() -> ! {
    unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
    std::process::abort()
}

pub mod stop {
    use std::os::unix::process::ExitStatusExt;
    use std::process::ExitStatus;
    use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

    static ASKED: AtomicBool = AtomicBool::new(false);
    static CHILD: AtomicI32 = AtomicI32::new(0);

    /// The signals that ask a process to end. The terminal gives the interrupt key (`SIGINT`),
    /// the quit key (`SIGQUIT`) and its own end (`SIGHUP`) to every process of the group, so the
    /// child has them by itself. `SIGTERM` comes to one process.
    const REQUESTS: [libc::c_int; 4] = [libc::SIGINT, libc::SIGQUIT, libc::SIGHUP, libc::SIGTERM];

    extern "C" fn take(signal: libc::c_int) {
        ASKED.store(true, Ordering::SeqCst);
        // An interrupt or a quit from the terminal reached the child by itself: a second one
        // would ask a child that ends in order to end at once.
        let child = CHILD.load(Ordering::SeqCst);
        if child > 0 && (signal == libc::SIGTERM || signal == libc::SIGHUP) {
            unsafe { libc::kill(child, signal) };
        }
    }

    /// Handlers, not `SIG_IGN`: an ignored signal would stay ignored in the child.
    pub fn watch() {
        for signal in REQUESTS {
            unsafe { libc::signal(signal, take as extern "C" fn(libc::c_int) as libc::sighandler_t) };
        }
    }

    pub fn asked() -> bool {
        ASKED.load(Ordering::SeqCst)
    }

    pub fn child(pid: u32) {
        CHILD.store(pid as i32, Ordering::SeqCst);
    }

    pub fn ended(status: ExitStatus) -> bool {
        status.signal().is_some_and(|signal| REQUESTS.contains(&signal))
    }
}
