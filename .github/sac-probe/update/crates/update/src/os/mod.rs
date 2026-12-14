//! What the operating system forces to differ: one small interface, one implementation for each
//! system. Nothing else in the update path (`update`, `launcher`, `app`) is under `cfg`.
//!
//! Each function names the system fact that keeps it from one shared form:
//!
//! | Function | The fact |
//! |---|---|
//! | [`rename`] | A rename is on the disk after `fsync` of the directory on Unix. Windows has no flush of a directory: it has a rename that is written through (`MOVEFILE_WRITE_THROUGH`). A scanner that holds a new file makes a rename fail for a short time on Windows only. |
//! | [`sync_dir`] | The same fact, for a directory that got entries by other means than a rename. |
//! | [`sync_file`] | Windows flushes a file only through a handle that may write. |
//! | [`write_out`] | A flush has two parts: the system writes the file to the drive, and the drive empties its cache. macOS has `fsync` for the first part and `F_FULLFSYNC` for both. Linux has one call for both (`fsync`), and so has Windows (`FlushFileBuffers`). |
//! | [`read`] | On Windows another program can hold a file so that no one else may open it (a sharing violation); the hold is short. Unix has no such refusal. |
//! | [`free_space`] | `statvfs` on Unix, `GetDiskFreeSpaceExW` on Windows; the standard library has no call. |
//! | [`program`] | On Unix the launcher on the PATH is a symbolic link, and the system can name the link as the running program. |
//! | [`home_root`] | Each system has its own folder for the programs of one user. |
//! | [`machine`] | Windows on Arm runs an x64 program emulated, and the program asks the system for the processor; the other systems are measured with the build's own processor. |
//! | [`free_program`] | Windows does not replace or remove the file of a running program, but renames it. Unix replaces it. |
//! | [`file_url_path`] | A `file://` URL of a Windows path has a slash before the drive letter. |
//! | [`shown_version`] | Windows lists the installed programs from the registry; the other systems read no record that goofi writes. |
//! | [`running_mark`] | The Windows installer asks a named mutex whether goofi runs; the other doors ask the launcher. |
//! | [`open`] | The default browser opens through the program `xdg-open` on the Linux desktops, the program `open` on macOS, and the call `ShellExecuteW` on Windows. |
//! | [`detach`] | A program that an icon starts has no terminal and no console window. A Windows program of the console subsystem gets a console window from the system when its parent has no console, unless the parent asks for none (`CREATE_NO_WINDOW`). A Unix program has a terminal only by its session: a new session (`setsid`) has none. |
//! | [`console`] | What this process has to show text in: on Windows a console, with or without a window; on Unix a controlling terminal. |
//! | [`tell`] | A message to a user who has no terminal and no page: a message box of `user32` on Windows, an alert of CoreFoundation (`CFUserNotificationDisplayAlert`) on macOS, and on Linux, which has no such call on every desktop, a notification of the freedesktop specification through the program `gdbus`. |
//! | [`stop`] | A stop request is a signal on Unix and a console control event on Windows. |
//! | [`exit_code`] | A Unix process that a signal ended has no exit code. |
//! | [`die`] | (test hook) The end that a kill from outside makes: `SIGKILL` on Unix, `TerminateProcess` on Windows. |

#[cfg(unix)]
#[path = "unix.rs"]
mod system;
#[cfg(windows)]
#[path = "windows.rs"]
mod system;

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use std::time::{Duration, Instant};

/// How long a start waits for a program that opens a URL to end. One that ends in this time
/// with a failure did not open the page. One that runs longer runs the browser itself
/// (`xdg-open` on a desktop with no rule for the URL): that is the browser, and the page opens.
pub const OPENER_WAIT: Duration = Duration::from_secs(5);

/// Give `from` the name `to`, in place of what has that name. With `durable`, the new name is on
/// the disk when this returns: a power loss after it leaves `to` with the content of `from`.
/// Without it the system writes the name when it will: after a power loss `to` is the old file
/// or the new one, never a mix.
pub fn rename(from: &Path, to: &Path, durable: bool) -> io::Result<()> {
    system::rename(from, to, durable)
}

/// Put the entries of `dir` on the disk.
pub fn sync_dir(dir: &Path) -> io::Result<()> {
    system::sync_dir(dir)
}

/// Put the content of the file at `path` on the disk.
pub fn sync_file(path: &Path) -> io::Result<()> {
    system::sync_file(path)
}

/// Give the content of the file at `path`, and what the file system records of it, to the
/// drive. It is on the disk when the next [`sync_file`] of a file on that drive returns: the
/// drive can hold it in its cache until then.
pub fn write_out(path: &Path) -> io::Result<()> {
    system::write_out(path)
}

/// Give the entries of `dir` to the drive, as [`write_out`] does for a file.
pub fn write_out_dir(dir: &Path) -> io::Result<()> {
    system::write_out_dir(dir)
}

/// The content of the file at `path`.
pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    system::read(path)
}

/// The free bytes of the file system that holds `dir`, where the system says.
pub fn free_space(dir: &Path) -> Option<u64> {
    system::free_space(dir)
}

/// The file of the running program, with no link in its path.
pub fn program() -> io::Result<PathBuf> {
    system::program()
}

/// The install root of this user when no door put the launcher in it.
pub fn home_root() -> Option<PathBuf> {
    system::home_root()
}

/// The processor of the machine, as `std::env::consts::ARCH` spells it: the version that goofi
/// installs runs on it natively, whatever processor the launcher was built for.
pub fn machine() -> &'static str {
    system::machine()
}

/// A launcher whose file another program owns (uv's bin folder) lets that program replace or
/// remove the file while goofi runs. `dir` is a folder of the install root on the same drive.
pub fn free_program(dir: &Path) -> io::Result<()> {
    system::free_program(dir)
}

/// The path that a `file://` URL names: `rest` is the URL after `file://`.
pub fn file_url_path(rest: &str) -> &str {
    system::file_url_path(rest)
}

/// Write the version that the system's list of installed programs shows for the install `key`.
/// Answers what the system said, for the log; `None` where the system has no such list.
pub fn shown_version(key: &str, version: &str) -> Option<String> {
    system::shown_version(key, version)
}

/// Say "goofi runs" to an installer of this system, until this process ends.
pub fn running_mark() {
    system::running_mark()
}

/// Ask the system to open `url` with the program that the user chose for it: the default
/// browser, for a page. Answers when the system took the request.
pub fn open(url: &str) -> io::Result<()> {
    system::open(url)
}

/// What the program `opener`, which was asked to open a URL, answers, by the rule of
/// [`OPENER_WAIT`]. A program that still runs then is left to run.
pub fn opener_answer(mut opener: Child) -> io::Result<()> {
    let deadline = Instant::now() + OPENER_WAIT;
    loop {
        match opener.try_wait()? {
            Some(status) if status.success() => return Ok(()),
            Some(status) => return Err(io::Error::other(format!("the program that opens the page ended with {status}"))),
            None if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            None => {
                std::thread::spawn(move || opener.wait());
                return Ok(());
            }
        }
    }
}

/// Make `command` start its program as an icon does: with no terminal and no console window,
/// and with no standard input.
pub fn detach(command: &mut Command) {
    system::detach(command)
}

/// What this process has to show text in: `window` (a console window, or a terminal),
/// `hidden` (a console with no window that a user sees), or `none`.
pub fn console() -> &'static str {
    system::console()
}

/// Show `text` to the user in the native way of this system, and wait until the user closed
/// it where the system lets a program know that. `seconds` above zero closes it after that
/// time (a test); zero waits for the user. Answers what the system said, for the log.
pub fn tell(text: &str, seconds: f64) -> String {
    system::tell(text, seconds)
}

/// Take the console of the parent process, as a program of the Windows GUI subsystem must do
/// to write to the terminal that started it. Only the defect `one-program` calls it.
pub fn attach_parent() {
    system::attach_parent()
}

/// The exit code that stands for `status`.
pub fn exit_code(status: ExitStatus) -> i32 {
    system::exit_code(status)
}

/// End this process at once, as a kill from outside does. A test hook.
#[cfg(feature = "faults")]
pub fn die() -> ! {
    system::die()
}

/// A stop request to this process: the interrupt key, the quit key, the end of the terminal, a
/// request from a service manager.
pub mod stop {
    use super::system;
    use std::process::ExitStatus;

    /// Take the stop requests of this process from now on. The process lives through a request
    /// where the system lets it, and passes on to its child a request that the system gave to
    /// this process alone.
    pub fn watch() {
        system::stop::watch()
    }

    /// Whether a stop request reached this process since `watch`.
    pub fn asked() -> bool {
        system::stop::asked()
    }

    /// The child that a stop request to this process is also for.
    pub fn child(pid: u32) {
        system::stop::child(pid)
    }

    /// Whether the system says that a stop request ended the process with `status`.
    pub fn ended(status: ExitStatus) -> bool {
        system::stop::ended(status)
    }
}
