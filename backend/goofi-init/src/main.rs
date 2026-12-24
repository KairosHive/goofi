//! `cargo run -p goofi-init` — the one setup step a fresh clone needs. Idempotent.
//! `cargo run -p goofi-init -- dist <dir>` writes the distribution of the goofi built beside it.
//! It draws on the screen goofi starts on, and ends on the banner and the outcome.

use goofi_init::screen::{banner, say, Color, Screen};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = goofi_supervisor::layout::checkout();
    let screen = Screen::begin();
    let done = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => goofi_init::init(&root).map(|()| ("Welcome to goofi. Set up", "`cargo run` starts goofi; `cargo build` and `cargo test` work too.".to_string())),
        ["dist", out] => goofi_init::dist::dist(&root, out.as_ref()).map(|()| ("The distribution is written", format!("`{out}/goofi` starts goofi on a machine with no tool of its own."))),
        _ => Err("usage: goofi-init [dist <dir>]".to_string()),
    };
    match done {
        Ok((headline, next)) => {
            screen.close(true);
            banner(Color::Green, "");
            screen.ready(headline);
            say(&format!("    {next}"));
        }
        Err(e) => {
            screen.close(false);
            banner(Color::Red, "");
            screen.failed("goofi-init failed", &format!("{e}\nFix the cause and run `cargo run -p goofi-init` again."));
            std::process::exit(1);
        }
    }
}
