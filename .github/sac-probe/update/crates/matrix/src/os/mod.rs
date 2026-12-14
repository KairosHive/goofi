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

/// A command that starts `program` as the icon entry starts the launcher
/// (`goofi_update::os::detach`): in a session of its own with no terminal on Unix, with a
/// console that has no window on Windows. The caller gives it no output stream.
pub fn detached(program: &Path) -> Command {
    let mut command = Command::new(program);
    goofi_update::os::detach(&mut command);
    command
}

/// Whether the icon of this system starts the entry `goofi-open` (Windows: the Start menu
/// shortcut; macOS: the main program of the bundle), or `goofi open` itself (the desktop entry
/// of Linux).
pub fn icon_is_the_entry() -> bool {
    system::icon_is_the_entry()
}

/// Whether the system gives a program a console window of its own (the console subsystem of
/// Windows). On Unix a program has a terminal only by its session.
pub fn console_windows() -> bool {
    system::console_windows()
}

/// Every visible top-level window on the screen of this session, one line each, where the
/// system lists them (Windows); none elsewhere.
pub fn windows() -> Vec<String> {
    system::windows()
}

/// Whether this test can see a native message of goofi ([`close_message`]).
pub fn sees_messages() -> bool {
    system::sees_messages()
}

/// Close the native message box titled `title`, if one shows, and answer its texts.
pub fn close_message(title: &str) -> Option<String> {
    system::close_message(title)
}

/// `path` as a word of the shell of this system.
pub fn quoted(path: &Path) -> String {
    system::quoted(path)
}

/// The prompt of the shell that [`Shell`] starts.
pub const PROMPT: &str = "GOOFI>";

/// The interactive shell of this system on a terminal of its own (`sh -i` on a pseudo-terminal
/// on Unix, `cmd.exe` on a pseudoconsole on Windows), with its prompt [`PROMPT`] and the
/// environment `env` added. What the terminal shows is kept, as text.
pub struct Shell(system::Shell);

impl Shell {
    pub fn start(env: &[(String, String)]) -> Result<Shell, String> {
        system::Shell::start(env).map(Shell)
    }

    /// Type `text` and the key that ends a line.
    pub fn line(&mut self, text: &str) -> Result<(), String> {
        self.0.write(&format!("{text}{}", system::ENTER))
    }

    /// Type the interrupt key.
    pub fn interrupt(&mut self) -> Result<(), String> {
        self.0.write("\x03")
    }

    /// What the terminal showed until now, with no control sequences.
    pub fn screen(&self) -> String {
        plain(&self.0.shown())
    }
}

/// `bytes` with the control sequences of a terminal and the carriage returns removed.
fn plain(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.next() {
                // A control sequence ends with a byte from `@` to `~`.
                Some('[') => {
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                // An operating system command ends with BEL or with ESC `\`.
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\u{7}' || (c == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\r' => {}
            c => out.push(c),
        }
    }
    out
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
