//! `goofi`: the launcher. It is the one stable program of an install: PATH, the Start menu and
//! the desktop entry name it. It reads the pointer, starts that version with its own arguments
//! and streams, and returns the version's exit code. It starts the version again when the
//! version asks for it, and it watches a trial: a new version becomes current when it reported
//! ready. The launcher goes back, and says why, only when it saw the version end or stay silent
//! without that report. A launcher that dies in a trial decides nothing: the next start reads
//! the records again.

use std::ffi::OsString;
use std::process::{Child, Command, ExitStatus};
use std::time::{Duration, Instant};

use goofi_update::layout::{exe, Lock, ROOT_ENV};
use goofi_update::update::{abandon, adopt, install, plan, settle, uninstall, Settled, Start, PROGRAM};
use goofi_update::{fault, Root, LAUNCHER, RESTART};

/// How long a trial waits for the ready file, in seconds: this variable, else 60.
const TRIAL_ENV: &str = "GOOFI_TRIAL_SECONDS";

enum Outcome {
    /// Decide again and start again: the version asked for it, or a trial failed.
    Again,
    Exit(i32),
}

#[cfg(unix)]
mod signals {
    use std::sync::atomic::{AtomicI32, Ordering};

    static CHILD: AtomicI32 = AtomicI32::new(0);

    extern "C" fn forward(signal: libc::c_int) {
        let child = CHILD.load(Ordering::Relaxed);
        if child > 0 {
            unsafe { libc::kill(child, signal) };
        }
    }

    extern "C" fn nothing(_signal: libc::c_int) {}

    /// A stop request to the launcher is a stop request to the version. An interrupt from the
    /// terminal reaches the version by itself; the launcher only has to outlive it. Handlers,
    /// not `SIG_IGN`: an ignored signal would stay ignored in the version.
    pub fn install() {
        unsafe {
            libc::signal(libc::SIGTERM, forward as extern "C" fn(libc::c_int) as libc::sighandler_t);
            libc::signal(libc::SIGHUP, forward as extern "C" fn(libc::c_int) as libc::sighandler_t);
            libc::signal(libc::SIGINT, nothing as extern "C" fn(libc::c_int) as libc::sighandler_t);
        }
    }

    pub fn child(pid: u32) {
        CHILD.store(pid as i32, Ordering::Relaxed);
    }
}

#[cfg(not(unix))]
mod signals {
    pub fn install() {}
    pub fn child(_pid: u32) {}
}

fn spawn(root: &Root, version: &str, args: &[OsString]) -> std::io::Result<Child> {
    let child = Command::new(root.version(version).join(exe(PROGRAM))).args(args).env(ROOT_ENV, root.dir()).spawn()?;
    signals::child(child.id());
    Ok(child)
}

fn code(status: ExitStatus) -> i32 {
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return 128 + signal;
    }
    status.code().unwrap_or(1)
}

fn finish(mut child: Child) -> Outcome {
    match child.wait() {
        Ok(status) if status.code() == Some(RESTART) => Outcome::Again,
        Ok(status) => Outcome::Exit(code(status)),
        Err(e) => {
            eprintln!("goofi: lost the running version: {e}");
            Outcome::Exit(70)
        }
    }
}

/// Start `version` on trial and watch it. The version itself writes the ready mark; this
/// launcher makes it current as soon as the mark is there. If the version ends first, or stays
/// silent past the deadline, it is abandoned and the launcher starts `from` again, unless the
/// records say that it reported ready.
fn trial(root: &Root, version: &str, from: &str, lock: Lock, args: &[OsString]) -> Outcome {
    let back = |reason: &str| match abandon(root, version, reason, &lock) {
        Ok(abandoned) => {
            if abandoned {
                eprintln!("goofi: version {version} did not start: {reason}. goofi went back to version {from}.");
            }
            Outcome::Again
        }
        Err(e) => {
            eprintln!("goofi: version {version} did not start: {reason}. goofi cannot write to its install folder {}: {e}", root.dir().display());
            Outcome::Exit(70)
        }
    };
    fault::kill_point("trial-begun");
    let mut child = match spawn(root, version, args) {
        Ok(child) => child,
        Err(e) => return back(&format!("the system refused to run it ({e})")),
    };
    fault::kill_point("trial-spawned");
    let seconds = std::env::var(TRIAL_ENV).ok().and_then(|v| v.parse().ok()).unwrap_or(60);
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        if root.ready().as_deref() == Some(version) {
            fault::kill_point("ready-seen");
            if let Settled::Unwritten { error, .. } = settle(root, &lock) {
                eprintln!("goofi: version {version} runs, but goofi could not write that it is the current version: {error}. goofi tries again at its next start.");
            }
            drop(lock);
            return finish(child);
        }
        match child.try_wait() {
            Ok(Some(status)) => return back(&format!("it ended with {status} before it was ready")),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return back(&format!("it was not ready in {seconds} s"));
            }
        }
    }
}

/// Windows: the named mutex that says "goofi runs" to the installer and the uninstaller
/// (`AppMutex` in goofi.iss). It lives until this process ends.
#[cfg(windows)]
fn mark_running() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateMutexW(attributes: *const core::ffi::c_void, owner: i32, name: *const u16) -> *mut core::ffi::c_void;
    }
    let name: Vec<u16> = "goofi-is-running\0".encode_utf16().collect();
    unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
}

#[cfg(not(windows))]
fn mark_running() {}

/// The commands of an installer: `--install [--version V]`, `--adopt V`, `--uninstall`.
fn installer(root: &Root, args: &[OsString]) -> Option<i32> {
    let word = |n: usize| args.get(n).map(|a| a.to_string_lossy().into_owned());
    let done = match word(0)?.as_str() {
        "--install" => {
            let pin = (word(1).as_deref() == Some("--version")).then(|| word(2)).flatten();
            install(root, pin.as_deref()).map(|a| format!("goofi {} is installed", a.version))
        }
        "--adopt" => adopt(root, &word(1).unwrap_or_default()).map(|a| format!("goofi {} is in place", a.version)),
        "--uninstall" => uninstall(root).map(|()| {
            // Where a running program may be removed, the launcher goes too, and its folder.
            if cfg!(unix) {
                let _ = std::fs::remove_file(root.dir().join(exe("goofi")));
                let _ = std::fs::remove_dir(root.dir());
            }
            "goofi is removed".to_string()
        }),
        _ => return None,
    };
    Some(match done {
        Ok(text) => {
            println!("goofi: {text}");
            0
        }
        Err(e) => {
            eprintln!("goofi: {} [{}]", e.message, e.kind);
            1
        }
    })
}

fn main() {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == "--launcher-version") {
        println!("{LAUNCHER}");
        return;
    }
    let root = match Root::discover() {
        Ok(root) => root,
        Err(e) => {
            eprintln!("goofi: cannot find the install folder: {e}");
            std::process::exit(70);
        }
    };
    if let Some(code) = installer(&root, &args) {
        std::process::exit(code);
    }
    mark_running();
    fault::own_ready();
    // The rule of goofi's own `main`: no argument, or a flag first, serves; a bare word is a
    // command for a running server. Only a serve start tries a pending version.
    let serve = args.first().is_none_or(|a| a.to_string_lossy().starts_with('-'));
    signals::install();
    loop {
        let outcome = match plan(&root, serve) {
            Ok(Start::Plain { version }) => match spawn(&root, &version, &args) {
                Ok(child) => finish(child),
                Err(e) => {
                    eprintln!("goofi: cannot start version {version}: {e}");
                    Outcome::Exit(70)
                }
            },
            Ok(Start::Trial { version, from, lock }) => trial(&root, &version, &from, lock, &args),
            Err(e) => {
                eprintln!("goofi: {}", e.message);
                Outcome::Exit(70)
            }
        };
        if let Outcome::Exit(code) = outcome {
            std::process::exit(code);
        }
    }
}
