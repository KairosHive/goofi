//! `goofi-open`: the entry that an icon starts. It starts the launcher beside it as
//! `goofi open`, with its own arguments after `open`, with no terminal and no console window
//! (`os::detach`), and ends: the launcher serves, opens the page and says why it did not.
//!
//! The launcher is a program of the console subsystem on Windows, so that a terminal waits for
//! it and shows what it writes. A start of such a program from an icon gets a console window
//! from the system. This entry is of the GUI subsystem: the system gives it no console, and it
//! gives the launcher a console with no window, which the version shares. On the other systems
//! the attribute below does nothing, and the entry is the same program.
#![windows_subsystem = "windows"]

use std::process::Command;

use goofi_update::layout::exe;
use goofi_update::{fault, os, page};

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let here = std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf())).unwrap_or_default();
    let launcher = here.join(exe("goofi"));
    // The defect `one-program`: the entry is the program of a terminal too, as one program of
    // the GUI subsystem that takes the console of its parent and runs the launcher in it.
    if fault::broken("one-program") {
        os::attach_parent();
        let code = Command::new(&launcher).args(&args).status().map_or(70, os::exit_code);
        std::process::exit(code);
    }
    let mut command = Command::new(&launcher);
    command.arg(page::OPEN).args(&args);
    // The defect `entry-console`: the launcher gets what the system gives a program of a
    // parent with no console.
    if !fault::broken("entry-console") {
        os::detach(&mut command);
    }
    if let Err(e) = command.spawn() {
        page::tell(&format!("goofi did not start: the system refused to run {} ({e}). Install goofi again to repair it; your files in ~/.goofi stay.", launcher.display()));
        std::process::exit(70);
    }
}
