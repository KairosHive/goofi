//! buildstep: compile one node file to objects, refused when it read outside its directory and
//! the SDK, or read the environment.
//!
//!   buildstep <rustc> <wrapper.rs> <node dir> <sdk dir>[,<sdk dir>...] <out dir> -- <rustc args>

use std::ffi::OsString;
use std::path::{Path, PathBuf};

fn main() {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let Some(split) = args.iter().position(|a| a == "--").filter(|i| *i == 5) else {
        eprintln!("usage: buildstep <rustc> <wrapper.rs> <node dir> <sdk dir>[,<sdk dir>...] <out dir> -- <rustc args>");
        std::process::exit(2);
    };
    let sdk: Vec<PathBuf> = std::env::split_paths(&args[3].to_string_lossy().replace(',', if cfg!(windows) { ";" } else { ":" })).collect();
    let sdk: Vec<&Path> = sdk.iter().map(PathBuf::as_path).collect();
    match buildstep::compile(Path::new(&args[0]), Path::new(&args[1]), Path::new(&args[2]), &sdk, &args[split + 1..], Path::new(&args[4])) {
        Ok(objects) => println!("{} object files", objects.len()),
        Err(why) => {
            println!("REFUSED: {why}");
            std::process::exit(1);
        }
    }
}
