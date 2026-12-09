//! What the test program must do in a different way on each system: end another process, start
//! a launcher where a stop request reaches it and its version and nothing else, and give that
//! stop request as the system gives it. The product has its own such module
//! (`goofi_update::os`); nothing here is in a product path.

#[cfg(unix)]
#[path = "unix.rs"]
mod system;
#[cfg(windows)]
#[path = "windows.rs"]
mod system;

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::OnceLock;

/// The `update-matrix` program: on Windows it gives a console event in a process of its own.
static HELPER: OnceLock<PathBuf> = OnceLock::new();

/// A stop request, as a user gives it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Stop {
    /// The interrupt key: Ctrl-C.
    Interrupt,
    /// The quit key: Ctrl-\ on Unix, Ctrl-Break on Windows.
    Quit,
    /// The end of the terminal: the hangup on Unix; on Windows the close of the console, as a
    /// terminal program closes the pseudoconsole of a tab.
    Close,
}

impl Stop {
    pub fn name(self) -> &'static str {
        match self {
            Stop::Interrupt => "the interrupt key",
            Stop::Quit => "the quit key",
            Stop::Close => "the close of the terminal",
        }
    }

    /// Whether this request ends a launcher that takes no stop request (the system's own answer
    /// to it), so that such a launcher cannot judge.
    pub fn ends_a_plain_launcher(self) -> bool {
        system::ends_a_plain_launcher(self)
    }
}

/// Call this first in the test program, with the path of `update-matrix`: it makes the
/// children of this process take the interrupt key.
pub fn prepare(helper: &Path) {
    let _ = HELPER.set(helper.to_path_buf());
    system::prepare()
}

/// Change the program file at `path` so that the system refuses to start it, with an error of
/// the start and no process.
pub fn unrunnable(path: &Path) -> std::io::Result<()> {
    system::unrunnable(path)
}

/// The `update-matrix` program that `prepare` named.
pub fn helper() -> Option<&'static Path> {
    HELPER.get().map(PathBuf::as_path)
}

/// End the process `pid` at once.
pub fn kill(pid: u32) {
    system::kill(pid)
}

/// A command that starts `program` in a terminal session of its own, one that can take `takes`:
/// a process group on Unix; on Windows a console, and for the close a pseudoconsole that a
/// second process of this program holds. A stop request to it reaches the children of `program`
/// and not this program.
pub fn terminal(program: &Path, takes: Stop) -> Command {
    system::terminal(program, takes)
}

/// A command that starts `program` as an icon does: in a session of its own with no terminal
/// on Unix, with no console on Windows. The caller gives it no output stream.
pub fn detached(program: &Path) -> Command {
    system::detached(program)
}

/// Whether the handler of a stop request runs in a thread of its own, so that the main thread
/// of a launcher can see its version end before the handler ran.
pub fn handler_is_a_thread() -> bool {
    system::handler_is_a_thread()
}

/// Whether this machine can give `stop` to a terminal session at all: the test of the means of
/// a case, made once, on a process that only waits.
pub fn can(stop: Stop) -> Result<(), String> {
    static CLOSE: OnceLock<Result<(), String>> = OnceLock::new();
    match stop {
        Stop::Close => CLOSE.get_or_init(system::can_close).clone(),
        _ => Ok(()),
    }
}

/// Give `stop` to the session of `launcher`, which `terminal` started for that request.
pub fn ask(launcher: &Child, stop: Stop) -> Result<(), String> {
    system::ask(launcher, stop)
}

/// A helper mode of the test program on Windows: join the console of `pid` and give it
/// `event`; with the event `wait`, say `waits` and only stay for some seconds. Answers the exit
/// code.
pub fn console_event(pid: u32, event: &str) -> u8 {
    system::console_event(pid, event)
}

/// A helper mode of the test program on Windows: start the command `words` on a pseudoconsole,
/// close that console when a line comes on the standard input, and answer the exit code of the
/// command.
pub fn console_host(words: &[String]) -> i32 {
    system::console_host(words)
}

/// Every process on this machine, where the system tells: its id and its program file.
pub fn programs() -> Vec<(u32, String)> {
    let named = |line: &str| {
        let (pid, program) = line.trim().split_once(' ')?;
        Some((pid.parse().ok()?, program.trim().to_string()))
    };
    system::programs().lines().filter_map(named).collect()
}
