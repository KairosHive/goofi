//! With `host`, this crate is the lowest of the program that links the interpreter, so its build
//! provisions a checkout: every crate above links after it, against what it made.

fn main() {
    #[cfg(feature = "host")]
    if let Err(why) = goofi_build::provision::build(std::env::var_os("OUT_DIR").unwrap_or_default().as_ref()) {
        // Not `panic!`: its backtrace preamble buries the lines a developer needs to read.
        eprintln!("\n{why}\n");
        std::process::exit(1);
    }
}
