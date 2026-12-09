//! The capability controls of the probe: one node file, one capability for each build with
//! `--cfg uses_<class>`. The loader must refuse each without its grant and run it with it; the
//! last three use what no grant holds, behind a branch that never runs.
use probe_sdk::Node;

#[derive(Default)]
pub struct Uses;

impl Node for Uses {
    fn process(&mut self, _input: &[f32]) -> Vec<f32> {
        vec![uses()]
    }
}

/// The entries of the working directory.
#[cfg(uses_files)]
fn uses() -> f32 {
    std::fs::read_dir(".").map_or(-1.0, |d| d.count() as f32)
}

/// A UDP socket on the loopback: 1 when the system gave it a port.
#[cfg(uses_network)]
fn uses() -> f32 {
    std::net::UdpSocket::bind("127.0.0.1:0").map_or(-1.0, |s| s.local_addr().map_or(-2.0, |a| (a.port() > 0) as u8 as f32))
}

/// The exit code of a shell that exits with 3.
#[cfg(uses_processes)]
fn uses() -> f32 {
    let status = if cfg!(windows) { std::process::Command::new("cmd").args(["/C", "exit 3"]).status() } else { std::process::Command::new("sh").args(["-c", "exit 3"]).status() };
    status.map_or(-1.0, |s| s.code().unwrap_or(-2) as f32)
}

/// 1 when the process has a PATH variable.
#[cfg(uses_environment)]
fn uses() -> f32 {
    std::env::var_os("PATH").map_or(0.0, |_| 1.0)
}

/// A sum on a thread of std, joined.
#[cfg(uses_threads)]
fn uses() -> f32 {
    std::thread::spawn(|| (1..=100u64).sum::<u64>()).join().map_or(-1.0, |s| s as f32)
}

/// 1 when the wall clock is after 1970.
#[cfg(uses_time)]
fn uses() -> f32 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(-1.0, |d| (d.as_secs() > 0) as u8 as f32)
}

/// A line on standard output.
#[cfg(uses_stdio)]
fn uses() -> f32 {
    println!("uses stdio");
    1.0
}

/// The panic hook of every node (class `hooks`: no grant holds it).
#[cfg(uses_hooks)]
fn uses() -> f32 {
    if std::hint::black_box(false) {
        std::panic::set_hook(Box::new(|_| {}));
    }
    1.0
}

/// The environment of the process (class `global`: no grant holds it).
#[cfg(uses_global)]
fn uses() -> f32 {
    if std::hint::black_box(false) {
        std::env::set_var("GOOFI_PROBE", "1");
    }
    1.0
}

/// The end of the process (class `exit`: no grant holds it).
#[cfg(uses_exit)]
fn uses() -> f32 {
    if std::hint::black_box(false) {
        std::process::exit(3);
    }
    1.0
}
