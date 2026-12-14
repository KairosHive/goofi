//! Does a start that the system refuses leave the update lock held for a moment? (round 16)
//!
//! `spawnlock <dir> <rounds>`: in each round the program locks a file (`flock`, as the update
//! lock), asks the system to start a file that has no right to execute, lets the lock go when
//! the start is refused, and at once asks for the lock again through a new open of the file.
//! It counts the rounds in which the lock was still busy, and how long the longest one stayed
//! busy. Two control rows: the lock file opened and locked only after the refused start must
//! count 0, and the first open kept open over the second ask must count every round (the count
//! can see a hold). A `flock` lock belongs to the open file, so a child that the start made and
//! that still lives holds the lock of every file that was open when it was made.
//! Each round first waits until the lock is free, so a hold of one round does not count in the
//! next.
//!
//! Built by the workflow with `rustc -O`; the standard library only.

use std::fs::{File, TryLockError};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

fn open(path: &Path) -> File {
    File::options().read(true).write(true).create(true).truncate(false).open(path).expect("open the lock file")
}

#[derive(Clone, Copy, PartialEq)]
enum Form {
    /// The lock is held over the refused start, as the launcher holds it in a trial.
    Held,
    /// The lock file is opened and locked after the refused start.
    After,
    /// The first open stays open over the second ask.
    Kept,
}

/// One row. Answers the busy rounds, the longest wait, and the errors of the refused starts.
fn row(dir: &Path, rounds: u32, form: Form) -> (u32, Duration, Vec<String>) {
    let (lock, program) = (dir.join("update.lock"), dir.join("not-a-program"));
    let (mut busy, mut longest, mut errors) = (0, Duration::ZERO, Vec::new());
    let take = |file: &File| {
        let start = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return,
                Err(TryLockError::WouldBlock) if start.elapsed() < Duration::from_secs(10) => std::thread::yield_now(),
                Err(e) => panic!("the first lock: {e:?}"),
            }
        }
    };
    for _ in 0..rounds {
        let first = (form != Form::After).then(|| {
            let file = open(&lock);
            take(&file);
            file
        });
        match Command::new(&program).spawn() {
            Ok(mut child) => {
                let _ = child.wait();
                errors.push("started".into());
            }
            Err(e) => {
                let text = e.to_string();
                if !errors.contains(&text) {
                    errors.push(text);
                }
            }
        }
        let first = first.unwrap_or_else(|| {
            let file = open(&lock);
            take(&file);
            file
        });
        let kept = (form == Form::Kept).then_some(first);
        let second = open(&lock);
        let start = Instant::now();
        match second.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) if kept.is_some() => busy += 1,
            Err(TryLockError::WouldBlock) => {
                busy += 1;
                loop {
                    match second.try_lock() {
                        Ok(()) => break,
                        Err(TryLockError::WouldBlock) if start.elapsed() < Duration::from_secs(10) => std::thread::yield_now(),
                        Err(e) => panic!("the lock stays busy: {e:?}"),
                    }
                }
                longest = longest.max(start.elapsed());
            }
            Err(TryLockError::Error(e)) => panic!("lock: {e}"),
        }
    }
    (busy, longest, errors)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = Path::new(args.first().expect("spawnlock <dir> <rounds>"));
    let rounds: u32 = args.get(1).and_then(|n| n.parse().ok()).unwrap_or(200);
    std::fs::create_dir_all(dir).expect("the folder");
    std::fs::write(dir.join("not-a-program"), "#!/bin/sh\nexit 0\n").expect("the file");
    for (form, name) in [(Form::Held, "the lock held over the refused start"), (Form::After, "CONTROL: the lock file opened after the refused start (must be 0)"), (Form::Kept, "CONTROL: the first open kept (must be every round)")] {
        let (busy, longest, errors) = row(dir, rounds, form);
        println!("[spawnlock] {} {}: {name}: busy right after the refusal in {busy} of {rounds} rounds, longest busy {} us; the start said {errors:?}", std::env::consts::OS, std::env::consts::ARCH, longest.as_micros());
    }
}
