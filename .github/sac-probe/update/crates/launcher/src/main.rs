//! `goofi`: the launcher. It is the one stable program of an install: PATH, the Start menu and
//! the desktop entry name it. It reads the pointer, starts that version with its own arguments
//! and streams, and returns the version's exit code. It starts the version again when the
//! version asks for it, and it watches a trial: a new version becomes current when it reported
//! ready. The launcher goes back, and says why, only when it saw the version fail by itself, or
//! stay silent, without that report. A stop request, an end with success and a start that the
//! system refused are no verdict about the version: it stays on trial. A launcher that dies in
//! a trial decides nothing. It wrote that the trial began before it started the version, so the
//! next start knows that a trial ended with no record of its end: that start does not try the
//! version again and does not remove it. It starts the version before, whose page asks the user
//! (`update retry`, `update cancel`). A launcher that got a stop request starts nothing.
//!
//! `goofi open` is the start from an icon: it serves like a start with no word, the version
//! opens its page in the default browser, and a refusal is a notice there, because such a user
//! reads no standard error.

use std::ffi::OsString;
use std::process::{Child, Command, ExitStatus};
use std::time::{Duration, Instant};

use goofi_update::layout::{exe, Lock, ROOT_ENV};
use goofi_update::update::{abandon, adopt, begin, install, judge, plan, postpone, settle, uninstall, Judgement, Settled, Start, PROGRAM};
use goofi_update::{fault, os, page, Refusal, Root, LAUNCHER, REFUSED, RESTART};

/// How long a trial waits for the ready file, in seconds: this variable, else 60.
const TRIAL_ENV: &str = "GOOFI_TRIAL_SECONDS";

enum Outcome {
    /// Decide again and start again: the version asked for it, or a trial failed. With the exit
    /// code of the version that ended, and the lock of a trial: the launcher keeps it to its next
    /// decision, so that no other process decides between the two.
    Again(i32, Option<Lock>),
    Exit(i32),
}

/// One run of the launcher: what it starts, and how it speaks to its user.
struct Run<'a> {
    root: &'a Root,
    args: &'a [OsString],
    /// The start is from an icon: a refusal is a notice in the browser too.
    icon: bool,
    /// A version served in this run and asked for a new start: its page is open.
    shown: bool,
}

impl Run<'_> {
    fn spawn(&self, version: &str) -> std::io::Result<Child> {
        let mut command = Command::new(self.root.version(version).join(exe(PROGRAM)));
        command.args(self.args).env(ROOT_ENV, self.root.dir());
        if self.shown {
            command.env(page::SHOWN_ENV, "1");
        }
        let child = command.spawn()?;
        os::stop::child(child.id());
        Ok(child)
    }

    /// Why goofi does not start, for the user: on the standard error, and for a start from an
    /// icon in the browser.
    fn refuse(&self, text: &str) {
        eprintln!("goofi: {text}");
        if self.icon && !page::notice(text) {
            eprintln!("goofi: no browser read this text");
        }
    }
}

fn finish(mut child: Child) -> Outcome {
    match child.wait() {
        Ok(status) if status.code() == Some(RESTART) => Outcome::Again(RESTART, None),
        Ok(status) => Outcome::Exit(os::exit_code(status)),
        Err(e) => {
            eprintln!("goofi: lost the running version: {e}");
            Outcome::Exit(70)
        }
    }
}

/// One version on trial, and what this launcher may do about it.
struct Trial<'a> {
    run: &'a Run<'a>,
    version: &'a str,
    from: &'a str,
    lock: Lock,
}

impl Trial<'_> {
    /// The launcher saw the version fail: go back, unless the records say that it reported
    /// ready. `code` is the exit code of the version, or of a launcher that cannot start it.
    fn back(self, reason: &str, code: i32) -> Outcome {
        let Trial { run, version, from, lock } = self;
        match abandon(run.root, version, reason, &lock) {
            Ok(true) => {
                eprintln!("goofi: version {version} did not start: {reason}. goofi went back to version {from}.");
                Outcome::Again(code, Some(lock))
            }
            // The defect `judge-stopped`: a version that reported ready and ended is started again.
            Ok(false) if fault::broken("judge-stopped") => Outcome::Again(code, Some(lock)),
            // It reported ready before it ended: it is the current version, and this is its end.
            Ok(false) => Outcome::Exit(code),
            Err(e) => {
                run.refuse(&format!("version {version} did not start: {reason}. goofi did not go back: {}", e.message));
                Outcome::Exit(70)
            }
        }
    }

    /// The version ended and this launcher does not judge it. The records decide: a version that
    /// reported ready is current, any other stays on trial, and the next start tries it with no
    /// question, because this launcher writes the end that it saw.
    fn leave(self, why: &str, code: i32) -> Outcome {
        let Trial { run, version, from, lock } = self;
        match postpone(run.root, &lock) {
            Ok(Settled::Untried(_)) => eprintln!("goofi: version {version} is still on trial: {why}. The next start of goofi tries it again. `goofi update cancel` goes back to version {from}."),
            Ok(Settled::Unwritten { error, .. }) => eprintln!("goofi: version {version} ran, but goofi could not write that it is the current version: {error}. goofi tries again at its next start."),
            Ok(_) => {}
            Err(e) => eprintln!("goofi: {}", e.message),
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

/// Start `version` on trial and watch it. The record that the trial began is on the disk before
/// the version starts. The version itself writes the ready mark; this launcher makes it current
/// as soon as the mark is there. If the version fails first, or stays silent past the deadline,
/// it is abandoned and the launcher starts `from` again, unless the records say that it
/// reported ready.
fn trial(run: &Run, version: &str, from: &str, lock: Lock) -> Outcome {
    let root = run.root;
    let trial = Trial { run, version, from, lock };
    // The defect `begun-late`: the record is written after the version started.
    let late = fault::broken("begun-late");
    if !late {
        if let Err(e) = begin(root, version, from, &trial.lock) {
            run.refuse(&format!("version {version} was not started: {}. It stays on trial", e.message));
            return Outcome::Exit(REFUSED);
        }
    }
    fault::kill_point("trial-begun");
    fault::hold_point("trial-begun");
    let mut child = match run.spawn(version) {
        // The defect `spawn-is-verdict`: the rule before round 13.
        Err(e) if fault::broken("spawn-is-verdict") => return trial.back(&format!("the system refused to run it ({e})"), 70),
        // No process of the version ran, so nothing was seen of the version: no verdict. The
        // record of the begin stays: this run goes on with the version before, and its page
        // asks the user.
        Err(e) => {
            eprintln!("goofi: the system refused to run version {version} ({e}). goofi does not try it again by itself.");
            return Outcome::Again(70, Some(trial.lock));
        }
        Ok(child) => child,
    };
    fault::kill_point("trial-spawned");
    if late {
        let _ = begin(root, version, from, &trial.lock);
    }
    let seconds = std::env::var(TRIAL_ENV).ok().and_then(|v| v.parse().ok()).unwrap_or(60);
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        if root.ready().is_ok_and(|mark| mark.as_deref() == Some(version)) {
            fault::kill_point("ready-seen");
            match settle(root, &trial.lock) {
                Ok(Settled::Unwritten { error, .. }) => eprintln!("goofi: version {version} runs, but goofi could not write that it is the current version: {error}. goofi tries again at its next start."),
                Err(e) => eprintln!("goofi: version {version} runs. {}", e.message),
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
    // command for a running server, but for `open`, which serves and shows the page. Only a
    // serve start tries a pending version.
    let icon = args.first().is_some_and(|a| a == page::OPEN);
    let serve = icon || args.first().is_none_or(|a| a.to_string_lossy().starts_with('-'));
    let mut run = Run { root: &root, args: &args, icon, shown: false };
    // A door that places the launcher alone places no version: the first start installs one.
    if matches!(root.current(), Ok(None)) && !root.versions().is_dir() {
        let placed = std::fs::create_dir_all(root.dir()).map_err(Refusal::io("make the install folder")).and_then(|()| install(&root, None));
        match placed {
            Ok(applied) => eprintln!("goofi: goofi {} is installed in {}", applied.version, root.dir().display()),
            Err(e) => {
                run.refuse(&e.message);
                std::process::exit(70);
            }
        }
    }
    // A launcher that a package manager placed alone (uv's bin folder): its file belongs to that
    // program, which replaces or removes it while goofi runs. The defect `program-held`: the
    // running launcher holds that file.
    let alone = std::env::var_os(ROOT_ENV).is_none() && os::program().is_ok_and(|p| p.parent() != Some(root.dir()));
    if alone && !fault::broken("program-held") {
        if let Err(e) = os::free_program(&root.run()) {
            root.log(&format!("the file of the launcher stays held while it runs: {e}"));
        }
    }
    os::stop::watch();
    let mut kept = None;
    loop {
        let outcome = match plan(&root, serve, kept.take()) {
            Ok(Start::Plain { version, unfinished, unchecked }) => {
                if let Some(pending) = unfinished {
                    eprintln!("goofi: {}: `goofi update retry`, or `goofi update cancel`.", pending.question());
                }
                if let Some(busy) = unchecked {
                    eprintln!("goofi: goofi did not check the update that waits: {}. The next start checks it.", busy.message);
                }
                match run.spawn(&version) {
                    Ok(child) => finish(child),
                    Err(e) => {
                        run.refuse(&format!("the system refused to run version {version} ({e}). Install goofi again to repair it; your files in ~/.goofi stay"));
                        Outcome::Exit(70)
                    }
                }
            }
            Ok(Start::Trial { version, from, lock }) => trial(&run, &version, &from, lock),
            Err(e) => {
                run.refuse(&e.message);
                Outcome::Exit(70)
            }
        };
        match outcome {
            Outcome::Exit(code) => std::process::exit(code),
            Outcome::Again(code, lock) => {
                // A version that asks for a new start served its page, and the page waits for
                // the next version.
                run.shown |= code == RESTART;
                // The defect `relock`: the launcher lets the lock go and asks for it again, so
                // another process can hold it in between (on macOS one row found it busy there
                // once; which process held it is not shown).
                kept = lock.filter(|_| !fault::broken("relock"));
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
