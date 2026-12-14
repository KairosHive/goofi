//! The Unix side of [`super`]: Linux and macOS.

use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};

use super::Stop;

pub fn prepare() {}

pub fn kill(pid: u32) {
    let _ = Command::new("kill").args(["-9", &pid.to_string()]).output();
}

pub fn terminal(program: &Path, _takes: Stop) -> Command {
    let mut command = Command::new(program);
    command.process_group(0).stdin(Stdio::null());
    command
}

/// No right to execute: `EACCES` at the start. A file that is not a program is no refusal on
/// every Unix: macOS runs it with `sh`, which ends with 126.
pub fn unrunnable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644))
}

/// The bundle of macOS names the entry as its main program; the desktop entry of Linux names
/// `goofi open`.
pub fn icon_is_the_entry() -> bool {
    cfg!(target_os = "macos")
}

pub fn console_windows() -> bool {
    false
}

/// No list of windows that this test can read without a dependency.
pub fn windows() -> Vec<String> {
    Vec::new()
}

pub fn sees_messages() -> bool {
    false
}

pub fn close_message(_title: &str) -> Option<String> {
    None
}

pub fn quoted(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', r"'\''"))
}

pub const ENTER: &str = "\n";

/// `sh -i` with a pseudo-terminal as its controlling terminal.
pub struct Shell {
    master: std::fs::File,
    child: Child,
    shown: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
}

impl Shell {
    pub fn start(env: &[(String, String)]) -> Result<Shell, String> {
        use std::ffi::{CStr, CString};
        use std::os::fd::FromRawFd;
        let failed = |what: &str| format!("{what}: {}", std::io::Error::last_os_error());
        let master = unsafe { libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY) };
        if master < 0 {
            return Err(failed("posix_openpt"));
        }
        let master = unsafe { std::fs::File::from_raw_fd(master) };
        use std::os::fd::AsRawFd;
        let fd = master.as_raw_fd();
        if unsafe { libc::grantpt(fd) } != 0 || unsafe { libc::unlockpt(fd) } != 0 {
            return Err(failed("grantpt"));
        }
        let name = unsafe { libc::ptsname(fd) };
        if name.is_null() {
            return Err(failed("ptsname"));
        }
        let name: CString = unsafe { CStr::from_ptr(name) }.to_owned();
        let mut command = Command::new("/bin/sh");
        command.arg("-i").envs(env.iter().map(|(k, v)| (k, v))).env("PS1", format!("{} ", super::PROMPT)).env("TERM", "dumb").env_remove("ENV");
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        // After the fork: a new session, whose controlling terminal is the pseudo-terminal, on
        // the three standard streams. Each call is async-signal-safe.
        unsafe {
            command.pre_exec(move || {
                if libc::setsid() < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                let terminal = libc::open(name.as_ptr(), libc::O_RDWR);
                if terminal < 0 || libc::ioctl(terminal, libc::TIOCSCTTY as _, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                // A wide screen: the line editor of the shell on macOS (bash) shows a line longer
                // than the screen scrolled, and then the screen never holds the typed line whole.
                // macOS refuses the size on the other end before this end is open.
                let size = libc::winsize { ws_row: 50, ws_col: 1000, ws_xpixel: 0, ws_ypixel: 0 };
                if libc::ioctl(terminal, libc::TIOCSWINSZ, &size) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                for stream in 0..3 {
                    libc::dup2(terminal, stream);
                }
                if terminal > 2 {
                    libc::close(terminal);
                }
                Ok(())
            });
        }
        let child = command.spawn().map_err(|e| format!("start sh: {e}"))?;
        let shown = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut reader = master.try_clone().map_err(|e| format!("the pseudo-terminal: {e}"))?;
        let kept = shown.clone();
        std::thread::spawn(move || {
            use std::io::Read;
            let mut buffer = [0u8; 4096];
            // The end of the shell ends the reads with an error.
            while let Ok(read @ 1..) = reader.read(&mut buffer) {
                kept.lock().expect("the screen").extend_from_slice(&buffer[..read]);
            }
        });
        Ok(Shell { master, child, shown })
    }

    pub fn write(&mut self, text: &str) -> Result<(), String> {
        use std::io::Write;
        self.master.write_all(text.as_bytes()).map_err(|e| format!("type on the pseudo-terminal: {e}"))
    }

    pub fn shown(&self) -> Vec<u8> {
        self.shown.lock().expect("the screen").clone()
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A signal handler runs on the thread that it interrupts: the launcher has one thread.
pub fn handler_is_a_thread() -> bool {
    false
}

/// The terminal gives its signals to every process of the foreground group: so does this.
pub fn ask(launcher: &Child, stop: Stop) -> Result<(), String> {
    let signal = match stop {
        Stop::Interrupt => "-INT",
        Stop::Quit => "-QUIT",
        Stop::Close => "-HUP",
    };
    let done = Command::new("kill").args([signal, "--", &format!("-{}", launcher.id())]).output().map_err(|e| format!("start kill: {e}"))?;
    match done.status.success() {
        true => Ok(()),
        false => Err(format!("kill {signal} to the group {}: {}", launcher.id(), String::from_utf8_lossy(&done.stderr).trim())),
    }
}

/// The quit key ends a process that has no handler for it. The interrupt and the hangup of a
/// launcher that only passes them on do not end it.
pub fn ends_a_plain_launcher(stop: Stop) -> bool {
    stop == Stop::Quit
}

pub fn can_close() -> Result<(), String> {
    Ok(())
}

pub fn console_event(_pid: u32, _event: &str) -> u8 {
    eprintln!("update-matrix: --console-event is for Windows");
    2
}

pub fn console_host(_words: &[String]) -> i32 {
    eprintln!("update-matrix: --console-host is for Windows");
    2
}

/// One line for each process: its id, then its command line.
pub fn programs() -> String {
    let done = Command::new("ps").args(["-axo", "pid=,args="]).output();
    done.map(|out| String::from_utf8_lossy(&out.stdout).into_owned()).unwrap_or_default()
}
