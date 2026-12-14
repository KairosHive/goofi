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

/// The defect `private-ready`: the ready mark belongs to one launcher, under a name with its
/// process id, which its children read from `GOOFI_UPDATE_READY_OWNER`. A launcher that did not
/// start the version never sees the mark. This was the protocol until round 11.
#[cfg(feature = "faults")]
pub fn private_ready(root: &crate::Root) -> Option<std::path::PathBuf> {
    let owner = std::env::var("GOOFI_UPDATE_READY_OWNER").ok().filter(|_| broken("private-ready"))?;
    Some(root.run().join(format!("ready.{owner}")))
}

#[cfg(not(feature = "faults"))]
pub fn private_ready(_root: &crate::Root) -> Option<std::path::PathBuf> {
    None
}

/// The launcher calls this first: under the defect `private-ready` it names itself as the owner
/// of the ready mark, for itself and for the versions it starts.
#[cfg(feature = "faults")]
pub fn own_ready() {
    if broken("private-ready") {
        std::env::set_var("GOOFI_UPDATE_READY_OWNER", std::process::id().to_string());
    }
}

#[cfg(not(feature = "faults"))]
pub fn own_ready() {}

/// The defect `count-starts`: every trial start counts against the version, also one whose
/// launcher was killed before the version could answer. Answers how many starts were counted
/// before this one. This was the protocol until round 11.
#[cfg(feature = "faults")]
pub fn count_start(root: &crate::Root) -> u32 {
    if !broken("count-starts") {
        return 0;
    }
    let file = root.dir().join("next.starts");
    let before = std::fs::read_to_string(&file).ok().and_then(|n| n.trim().parse().ok()).unwrap_or(0);
    let _ = std::fs::write(&file, (before + 1).to_string());
    before
}

#[cfg(not(feature = "faults"))]
pub fn count_start(_root: &crate::Root) -> u32 {
    0
}

/// Die here, with no cleanup, when `GOOFI_UPDATE_KILL_AT` names this point (`a,b` names two: a
/// version and its launcher each die at their own). This stands for a crash or a kill from
/// outside. It does not stand for a power loss: the page cache survives.
#[cfg(feature = "faults")]
pub fn kill_point(name: &str) {
    if std::env::var("GOOFI_UPDATE_KILL_AT").is_ok_and(|v| v.split(',').any(|point| point == name)) {
        eprintln!("fault: killed at {name}");
        crate::os::die();
    }
}

#[cfg(not(feature = "faults"))]
pub fn kill_point(_name: &str) {}

/// Fail here with an I/O error when `GOOFI_UPDATE_FAIL_AT` names this point. This stands for a
/// write that the system refuses: a full disk, a folder that lost its write right, a file that
/// another program holds.
#[cfg(feature = "faults")]
pub fn fail_point(name: &str) -> std::io::Result<()> {
    if std::env::var("GOOFI_UPDATE_FAIL_AT").is_ok_and(|v| v == name) {
        return Err(std::io::Error::other(format!("the test refused the write at {name}")));
    }
    Ok(())
}

#[cfg(not(feature = "faults"))]
pub fn fail_point(_name: &str) -> std::io::Result<()> {
    Ok(())
}

/// Wait here when `GOOFI_UPDATE_HOLD_AT` names this point: write `<file>.at`, then wait until
/// `GOOFI_UPDATE_HOLD_FILE` (`<file>`) is there, a minute at most. A test puts two processes in
/// one order with this.
#[cfg(feature = "faults")]
pub fn hold_point(name: &str) {
    if std::env::var("GOOFI_UPDATE_HOLD_AT").is_ok_and(|v| v == name) {
        let Some(file) = std::env::var_os("GOOFI_UPDATE_HOLD_FILE").map(std::path::PathBuf::from) else { return };
        let mut at = file.clone().into_os_string();
        at.push(".at");
        let _ = std::fs::write(at, name);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !file.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

#[cfg(not(feature = "faults"))]
pub fn hold_point(_name: &str) {}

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

/// One line to the file that `GOOFI_UPDATE_TRACE` names: the time in microseconds, the process,
/// the event. A test reads from it in which order the steps of an update reached the disk, and
/// how long a step took.
#[cfg(feature = "faults")]
pub fn trace(event: &str) {
    use std::io::Write;
    // One open file for the process: a trace of every file of a large tree must not cost an
    // open for each line.
    static FILE: std::sync::OnceLock<Option<std::fs::File>> = std::sync::OnceLock::new();
    let file = FILE.get_or_init(|| std::fs::File::options().append(true).create(true).open(std::env::var_os("GOOFI_UPDATE_TRACE")?).ok());
    let micros = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_micros());
    if let Some(mut file) = file.as_ref() {
        let _ = file.write_all(format!("{micros} {} {event}\n", std::process::id()).as_bytes());
    }
}

#[cfg(not(feature = "faults"))]
pub fn trace(_event: &str) {}

/// How long a version waits for its port: `wait`, or the milliseconds of `GOOFI_PORT_WAIT_MS`,
/// so that a case in which the port stays taken does not take ten seconds.
#[cfg(feature = "faults")]
pub fn port_wait(wait: std::time::Duration) -> std::time::Duration {
    std::env::var("GOOFI_PORT_WAIT_MS").ok().and_then(|ms| ms.parse().ok()).map_or(wait, std::time::Duration::from_millis)
}

#[cfg(not(feature = "faults"))]
pub fn port_wait(wait: std::time::Duration) -> std::time::Duration {
    wait
}

/// The program that stands for the default browser in a test: `GOOFI_OPEN_WITH` names it, and it
/// is started with `--opened <url>`. Answers whether it started; `None` when no test names one.
#[cfg(feature = "faults")]
pub fn opened(url: &str) -> Option<std::io::Result<()>> {
    let with = std::env::var_os("GOOFI_OPEN_WITH")?;
    let started = std::process::Command::new(with).arg("--opened").arg(url).stdin(std::process::Stdio::null()).spawn();
    Some(started.and_then(crate::os::opener_answer))
}

#[cfg(not(feature = "faults"))]
pub fn opened(_url: &str) -> Option<std::io::Result<()>> {
    None
}

/// One line to the file that `GOOFI_TELL_LOG` names: the text that goofi told the user in the
/// native way, and what the system answered. A test reads it on every system, also where it
/// cannot see the message itself.
#[cfg(feature = "faults")]
pub fn told(text: &str, answer: &str) {
    use std::io::Write;
    let Some(log) = std::env::var_os("GOOFI_TELL_LOG") else { return };
    let line = serde_json::json!({ "text": text, "answer": answer }).to_string();
    if let Ok(mut file) = std::fs::File::options().append(true).create(true).open(log) {
        let _ = file.write_all(format!("{line}\n").as_bytes());
    }
}

#[cfg(not(feature = "faults"))]
pub fn told(_text: &str, _answer: &str) {}

/// After how many seconds a native message closes by itself where the system can do that
/// (`GOOFI_TELL_SECONDS`, a test); 0 waits for the user.
#[cfg(feature = "faults")]
pub fn tell_seconds() -> f64 {
    std::env::var("GOOFI_TELL_SECONDS").ok().and_then(|s| s.parse().ok()).unwrap_or(0.0)
}

#[cfg(not(feature = "faults"))]
pub fn tell_seconds() -> f64 {
    0.0
}
