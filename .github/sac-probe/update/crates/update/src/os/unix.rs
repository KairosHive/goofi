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

/// The root of install.sh on Linux, the root of the app on macOS.
pub fn home_root() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME").filter(|h| !h.is_empty())?);
    Some(home.join(if cfg!(target_os = "macos") { "Library/Application Support/goofi" } else { ".local/lib/goofi" }))
}

pub fn machine() -> &'static str {
    std::env::consts::ARCH
}

/// A file that a running program was started from can be replaced and removed.
pub fn free_program(_dir: &Path) -> io::Result<()> {
    Ok(())
}

pub fn file_url_path(rest: &str) -> &str {
    rest
}

pub fn shown_version(_key: &str, _version: &str) -> Option<String> {
    None
}

pub fn running_mark() {}

/// The program that opens a URL with the application of the user's choice. On a desktop with
/// no rule for the URL, `xdg-open` runs the browser itself, and its end is the browser's end:
/// [`super::opener_answer`] waits for it only so long.
const OPENER: &str = if cfg!(target_os = "macos") { "/usr/bin/open" } else { "xdg-open" };

pub fn open(url: &str) -> io::Result<()> {
    let opener = Command::new(OPENER).arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    super::opener_answer(opener)
}

/// A new session has no controlling terminal. After the fork and before the exec, `setsid` is
/// the one call: it is async-signal-safe.
pub fn detach(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    command.stdin(Stdio::null());
    unsafe {
        command.pre_exec(|| match libc::setsid() {
            -1 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        });
    }
}

/// The controlling terminal of the process, if it has one, opens as `/dev/tty`.
pub fn console() -> &'static str {
    match File::open("/dev/tty") {
        Ok(_) => "window",
        Err(_) => "none",
    }
}

/// `CFUserNotificationDisplayAlert`: an alert that the system shows for a process with no
/// window of its own, and that answers when the user closed it or the time ended.
#[cfg(target_os = "macos")]
pub fn tell(text: &str, seconds: f64) -> String {
    use std::ffi::c_void;
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithBytes(allocator: *const c_void, bytes: *const u8, length: isize, encoding: u32, external: u8) -> *const c_void;
        fn CFRelease(object: *const c_void);
        #[allow(clippy::too_many_arguments)]
        fn CFUserNotificationDisplayAlert(timeout: f64, flags: usize, icon: *const c_void, sound: *const c_void, localization: *const c_void, header: *const c_void, message: *const c_void, default_button: *const c_void, alternate_button: *const c_void, other_button: *const c_void, response: *mut usize) -> i32;
    }
    const UTF8: u32 = 0x0800_0100;
    const STOP_ALERT: usize = 0;
    let string = |text: &str| unsafe { CFStringCreateWithBytes(std::ptr::null(), text.as_ptr(), text.len() as isize, UTF8, 0) };
    let (header, message) = (string("goofi"), string(text));
    if header.is_null() || message.is_null() {
        return "CFStringCreateWithBytes refused the text".into();
    }
    let mut response = 0usize;
    let null = std::ptr::null();
    let answer = unsafe { CFUserNotificationDisplayAlert(seconds, STOP_ALERT, null, null, null, header, message, null, null, null, &mut response) };
    unsafe {
        CFRelease(header);
        CFRelease(message);
    }
    format!("CFUserNotificationDisplayAlert answered {answer}, response {response}")
}

/// A notification of the freedesktop specification, through the session bus. It stays until
/// the user closes it (`expire_timeout` 0); the call does not wait for that.
#[cfg(not(target_os = "macos"))]
pub fn tell(text: &str, _seconds: f64) -> String {
    let quoted = |text: &str| format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"));
    let method = ["call", "--session", "--dest", "org.freedesktop.Notifications", "--object-path", "/org/freedesktop/Notifications", "--method", "org.freedesktop.Notifications.Notify"];
    let words = [quoted("goofi"), "uint32 0".into(), quoted("dialog-error"), quoted("goofi"), quoted(text), "@as []".into(), "@a{sv} {}".into(), "int32 0".into()];
    match Command::new("gdbus").args(method).args(&words).stdin(Stdio::null()).output() {
        Ok(done) => format!("gdbus Notify: {}: {}", done.status, String::from_utf8_lossy(if done.status.success() { &done.stdout } else { &done.stderr }).trim()),
        Err(e) => format!("gdbus Notify: {e}"),
    }
}

pub fn attach_parent() {}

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
