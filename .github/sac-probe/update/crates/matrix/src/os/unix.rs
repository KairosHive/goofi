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
