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
//! | [`file_url_path`] | A `file://` URL of a Windows path has a slash before the drive letter. |
//! | [`shown_version`] | Windows lists the installed programs from the registry; the other systems read no record that goofi writes. |
//! | [`running_mark`] | The Windows installer asks a named mutex whether goofi runs; the other doors ask the launcher. |
//! | [`open`] | The default browser opens through the program `xdg-open` on the Linux desktops, the program `open` on macOS, and the call `ShellExecuteW` on Windows. |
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
use std::process::ExitStatus;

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
