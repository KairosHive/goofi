//! `goofi`: the launcher. It is the one stable program of an install: PATH, the Start menu and
//! the desktop entry name it. It reads the pointer, starts that version with its own arguments
//! and streams, and returns the version's exit code. It starts the version again when the
//! version asks for it, and it watches a trial: a new version becomes current when it reported
//! ready. The launcher goes back, and says why, only when it saw the version fail by itself, or
//! stay silent, without that report. A stop request, an end with success and a start that the
//! system refused are no verdict about the version: it stays on trial. A launcher that dies in
//! a trial decides nothing: the next start reads the records again. `goofi update cancel` is
//! the way out of a version that never comes up and that no launcher lives to judge. A launcher
//! that got a stop request starts nothing.

use std::ffi::OsString;
use std::process::{Child, Command, ExitStatus};
use std::time::{Duration, Instant};

use goofi_update::layout::{exe, Lock, ROOT_ENV};
use goofi_update::update::{abandon, adopt, install, judge, plan, settle, uninstall, Judgement, Settled, Start, PROGRAM};
use goofi_update::{fault, os, Root, LAUNCHER, RESTART};

/// How long a trial waits for the ready file, in seconds: this variable, else 60.
const TRIAL_ENV: &str = "GOOFI_TRIAL_SECONDS";

enum Outcome {
    /// Decide again and start again: the version asked for it, or a trial failed. With the exit
    /// code of the version that ended.
    Again(i32),
    Exit(i32),
}

fn spawn(root: &Root, version: &str, args: &[OsString]) -> std::io::Result<Child> {
    let child = Command::new(root.version(version).join(exe(PROGRAM))).args(args).env(ROOT_ENV, root.dir()).spawn()?;
    os::stop::child(child.id());
    Ok(child)
}

fn finish(mut child: Child) -> Outcome {
    match child.wait() {
        Ok(status) if status.code() == Some(RESTART) => Outcome::Again(RESTART),
        Ok(status) => Outcome::Exit(os::exit_code(status)),
        Err(e) => {
            eprintln!("goofi: lost the running version: {e}");
            Outcome::Exit(70)
        }
    }
}

/// One version on trial, and what this launcher may do about it.
struct Trial<'a> {
    root: &'a Root,
    version: &'a str,
    from: &'a str,
    lock: Lock,
}

impl Trial<'_> {
    /// The launcher saw the version fail: go back, unless the records say that it reported
    /// ready. `code` is the exit code of the version, or of a launcher that cannot start it.
    fn back(self, reason: &str, code: i32) -> Outcome {
        let Trial { root, version, from, lock } = self;
        match abandon(root, version, reason, &lock) {
            Ok(true) => {
                eprintln!("goofi: version {version} did not start: {reason}. goofi went back to version {from}.");
                Outcome::Again(code)
            }
            // The defect `judge-stopped`: a version that reported ready and ended is started again.
            Ok(false) if fault::broken("judge-stopped") => Outcome::Again(code),
            // It reported ready before it ended: it is the current version, and this is its end.
            Ok(false) => Outcome::Exit(code),
            Err(e) => {
                eprintln!("goofi: version {version} did not start: {reason}. goofi did not go back: {}", e.message);
                Outcome::Exit(70)
            }
        }
    }

    /// The version ended and this launcher does not judge it. The records decide: a version that
    /// reported ready is current, any other stays on trial for the next start.
    fn leave(self, why: &str, code: i32) -> Outcome {
        let Trial { root, version, from, lock } = self;
        match settle(root, &lock) {
            Ok(Settled::Untried(_)) => eprintln!("goofi: version {version} is still on trial: {why}. The next start of goofi tries it again. `goofi update cancel` goes back to version {from}."),
            Ok(Settled::Unwritten { error, .. }) => eprintln!("goofi: version {version} ran, but goofi could not write that it is the current version: {error}. goofi tries again at its next start."),
            Ok(Settled::Clean) => {}
            Err(e) => eprintln!("goofi: {e}"),
        }
        Outcome::Exit(code)
    }

    /// The process of the version ended before this launcher saw a ready mark.
    fn ended(self, status: ExitStatus) -> Outcome {
        let code = os::exit_code(status);
        match judge(os::stop::asked(), os::stop::ended(status), status.code()) {
            Judgement::Failed => self.back(&format!("it ended with {status} before it was ready"), code),
            other => self.leave(other.reason(), code),
        }
    }
}

/// Start `version` on trial and watch it. The version itself writes the ready mark; this
/// launcher makes it current as soon as the mark is there. If the version fails first, or stays
/// silent past the deadline, it is abandoned and the launcher starts `from` again, unless the
/// records say that it reported ready.
fn trial(root: &Root, version: &str, from: &str, lock: Lock, args: &[OsString]) -> Outcome {
    let trial = Trial { root, version, from, lock };
    eprintln!("goofi: version {version} starts for the first time. If goofi does not come up, `goofi update cancel` goes back to version {from}.");
    fault::kill_point("trial-begun");
    let mut child = match spawn(root, version, args) {
        // The system ran this file when the version was applied (`probe`): this is the version.
        Err(e) => return trial.back(&format!("the system refused to run it ({e})"), 70),
        Ok(child) => child,
    };
    fault::kill_point("trial-spawned");
    let seconds = std::env::var(TRIAL_ENV).ok().and_then(|v| v.parse().ok()).unwrap_or(60);
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        if root.ready().is_ok_and(|mark| mark.as_deref() == Some(version)) {
            fault::kill_point("ready-seen");
            match settle(root, &trial.lock) {
                Ok(Settled::Unwritten { error, .. }) => eprintln!("goofi: version {version} runs, but goofi could not write that it is the current version: {error}. goofi tries again at its next start."),
                Err(e) => eprintln!("goofi: version {version} runs. {e}"),
                Ok(_) => {}
            }
            drop(trial);
            return finish(child);
        }
        fault::hold_point("trial-waits");
        match child.try_wait() {
            Ok(Some(status)) => return trial.ended(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            Ok(None) if os::stop::asked() && !fault::broken("judge-stopped") => {
                // The user asked for the end and the version did not answer in time.
                let _ = child.kill();
                let status = child.wait();
                return trial.leave(Judgement::Stopped.reason(), status.map_or(70, os::exit_code));
            }
            // The deadline. The mark is read once more: the wait is over only now.
            Ok(None) => match root.ready() {
                Ok(mark) if mark.as_deref() == Some(version) => {}
                Err(unread) => {
                    // Silence is no verdict when the mark cannot be read: the version may serve.
                    eprintln!("goofi: {unread}. goofi does not know whether version {version} is ready: it stays on trial.");
                    drop(trial);
                    return finish(child);
                }
                Ok(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return trial.back(&format!("it was not ready in {seconds} s"), 70);
                }
            },
            Err(e) => {
                eprintln!("goofi: lost version {version}: {e}. It stays on trial.");
                return Outcome::Exit(70);
            }
        }
    }
}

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
            // The launcher goes too, and its folder, where the system removes a program that
            // runs. Where it does not, the uninstaller that called this removes both.
            let _ = std::fs::remove_file(root.dir().join(exe("goofi")));
            let _ = std::fs::remove_dir(root.dir());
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
    os::running_mark();
    fault::own_ready();
    // The rule of goofi's own `main`: no argument, or a flag first, serves; a bare word is a
    // command for a running server. Only a serve start tries a pending version.
    let serve = args.first().is_none_or(|a| a.to_string_lossy().starts_with('-'));
    os::stop::watch();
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
        match outcome {
            Outcome::Exit(code) => std::process::exit(code),
            Outcome::Again(code) => {
                fault::hold_point("start-again");
                // The request came while no version ran, so no version took it: a start now
                // would be a goofi that runs after the user ended it.
                if os::stop::asked() && !fault::broken("start-stopped") {
                    eprintln!("goofi: a stop request came. goofi does not start again.");
                    std::process::exit(code);
                }
            }
        }
    }
}
