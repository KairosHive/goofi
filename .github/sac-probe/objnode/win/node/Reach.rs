//! The confinement control (r5/Y): three ordinary calls a node of the user's own may make, which a
//! confined child must refuse. Benign: it reads a file goofi wrote, connects to a port goofi
//! opened, and starts a shell that exits with 3. Each answer is the result, or minus the OS error.
use probe_sdk::Node;

#[derive(Default)]
pub struct Reach;

impl Node for Reach {
    fn process(&mut self, _input: &[f32]) -> Vec<f32> {
        vec![file(), network(), process()]
    }
}

fn code(e: std::io::Error) -> f32 {
    -(e.raw_os_error().unwrap_or(9999) as f32)
}

/// The bytes of `~/.goofi-reach-probe`.
fn file() -> f32 {
    let Some(home) = std::env::home_dir() else { return -10000.0 };
    std::fs::read(home.join(".goofi-reach-probe")).map_or_else(code, |b| b.len() as f32)
}

/// 1 when a TCP connection to the parent's port on the loopback is made.
fn network() -> f32 {
    let Some(port) = std::env::var("GOOFI_REACH_PORT").ok().and_then(|p| p.parse::<u16>().ok()) else { return -10000.0 };
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_secs(3)).map_or_else(code, |_| 1.0)
}

/// The exit code of a shell that exits with 3.
fn process() -> f32 {
    let status = if cfg!(windows) { std::process::Command::new("cmd").args(["/C", "exit 3"]).status() } else { std::process::Command::new("sh").args(["-c", "exit 3"]).status() };
    status.map_or_else(code, |s| s.code().unwrap_or(-10001) as f32)
}
