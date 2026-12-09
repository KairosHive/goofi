//! A probe node that brings its own device code: crates that call the system's own libraries,
//! as a node for a device goofi does not know would. The first input value picks a test. A
//! device that is absent answers its error as a panic message, so both forms (today's library
//! and objects linked in memory) can be compared word for word.
//!   0: the serial ports the system lists
//!   1: a serial round trip through a pseudo-terminal pair (Unix) or the ports again (Windows)
//!   2: a UDP and a TCP round trip on the loopback (socket2)
//!   3: the MIDI input ports (midir)
//!   4: Bluetooth LE: the adapters (btleplug on Linux), the default adapter (WinRT on Windows), the
//!      state of a new central manager (CoreBluetooth on macOS)
//!   5: the system's own answers through libc (nix): the process id is positive, the kernel name
//!   6: a library opened by the dependency itself (libloading): the C math library, `cos(0)`
//!   7: the same with the library named by `OBJSYS_LIB` (the broken variant: a library file
//!      outside the system's directories)
//!   8: a tight loop of one cheap system call, nanoseconds per call (input[1] calls)
use probe_sdk::Node;
use std::io::{Read, Write};

#[derive(Default)]
pub struct Sys;

impl Node for Sys {
    fn process(&mut self, input: &[f32]) -> Vec<f32> {
        let answer = match input.first().copied().unwrap_or(0.0) as u32 {
            0 => serial_list(),
            1 => serial_pair(),
            2 => sockets(),
            3 => midi(),
            4 => bluetooth(),
            5 => system(),
            6 => sysdep::cos_from(MATH).map(|v| vec![v as f32]),
            7 => std::env::var("OBJSYS_LIB").map_err(|e| e.to_string()).and_then(|l| sysdep::cos_from(&l)).map(|v| vec![v as f32]),
            _ => Ok(vec![clock_loop(input.get(1).copied().unwrap_or(1e6) as u32)]),
        };
        answer.unwrap_or_else(|e| panic!("{e}"))
    }
}

#[cfg(target_os = "linux")]
const MATH: &str = "libm.so.6";
#[cfg(windows)]
const MATH: &str = "ucrtbase.dll";
#[cfg(target_os = "macos")]
const MATH: &str = "/usr/lib/libSystem.B.dylib";

fn serial_list() -> Result<Vec<f32>, String> {
    let ports = serialport::available_ports().map_err(|e| format!("serialport: {e}"))?;
    Ok(vec![ports.len() as f32])
}

#[cfg(unix)]
fn serial_pair() -> Result<Vec<f32>, String> {
    let (mut a, mut b) = serialport::TTYPort::pair().map_err(|e| format!("serialport pair: {e}"))?;
    a.write_all(b"goofi").map_err(|e| e.to_string())?;
    let mut got = [0u8; 5];
    b.read_exact(&mut got).map_err(|e| e.to_string())?;
    b.write_all(&got).map_err(|e| e.to_string())?;
    let mut back = [0u8; 5];
    a.read_exact(&mut back).map_err(|e| e.to_string())?;
    Ok(back.iter().map(|c| *c as f32).collect())
}

#[cfg(windows)]
fn serial_pair() -> Result<Vec<f32>, String> {
    serial_list()
}

fn sockets() -> Result<Vec<f32>, String> {
    use socket2::{Domain, Protocol, SockAddr, Socket, Type};
    let e = |e: std::io::Error| e.to_string();
    let local: SockAddr = std::net::SocketAddr::from(([127, 0, 0, 1], 0)).into();
    let rx = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)).map_err(e)?;
    rx.bind(&local).map_err(e)?;
    let tx = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)).map_err(e)?;
    tx.send_to(b"udp", &rx.local_addr().map_err(e)?).map_err(e)?;
    let mut udp = [0u8; 8];
    let n = (&rx).read(&mut udp).map_err(e)?;
    let listener = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP)).map_err(e)?;
    listener.bind(&local).map_err(e)?;
    listener.listen(1).map_err(e)?;
    let client = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP)).map_err(e)?;
    client.connect(&listener.local_addr().map_err(e)?).map_err(e)?;
    let (server, _) = listener.accept().map_err(e)?;
    (&client).write_all(b"tcp!").map_err(e)?;
    let mut tcp = [0u8; 4];
    (&server).read_exact(&mut tcp).map_err(e)?;
    Ok(vec![n as f32, (&udp[..n] == b"udp") as u8 as f32, (&tcp == b"tcp!") as u8 as f32])
}

fn midi() -> Result<Vec<f32>, String> {
    let input = midir::MidiInput::new("goofi probe").map_err(|e| format!("midir: {e}"))?;
    Ok(vec![input.ports().len() as f32])
}

#[cfg(target_os = "linux")]
fn bluetooth() -> Result<Vec<f32>, String> {
    use btleplug::api::Manager as _;
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    rt.block_on(async {
        let manager = btleplug::platform::Manager::new().await.map_err(|e| format!("btleplug: {e}"))?;
        let adapters = manager.adapters().await.map_err(|e| format!("btleplug adapters: {e}"))?;
        Ok(vec![adapters.len() as f32])
    })
}

#[cfg(windows)]
fn bluetooth() -> Result<Vec<f32>, String> {
    let adapter = windows::Devices::Bluetooth::BluetoothAdapter::GetDefaultAsync().and_then(|op| op.join()).map_err(|e| format!("WinRT BluetoothAdapter: {}", e.message()))?;
    Ok(vec![adapter.IsLowEnergySupported().map_err(|e| e.message().to_string())? as u8 as f32])
}

#[cfg(target_os = "macos")]
fn bluetooth() -> Result<Vec<f32>, String> {
    Ok(vec![sysdep::ble_state() as f32])
}

#[cfg(unix)]
fn system() -> Result<Vec<f32>, String> {
    let pid = nix::unistd::getpid().as_raw();
    let uname = nix::sys::utsname::uname().map_err(|e| e.to_string())?;
    let kernel = uname.sysname().to_string_lossy().into_owned();
    Ok(vec![(pid > 0) as u8 as f32, kernel.len() as f32, kernel.bytes().map(|b| b as f32).sum()])
}

#[cfg(windows)]
fn system() -> Result<Vec<f32>, String> {
    Ok(vec![std::process::id().min(1) as f32])
}

/// `calls` reads of the monotonic clock through the C library (the vDSO on Linux): nanoseconds
/// for each, read by `Instant`.
#[cfg(unix)]
fn clock_loop(calls: u32) -> f32 {
    let start = std::time::Instant::now();
    let mut sum = 0i64;
    for _ in 0..calls {
        sum = sum.wrapping_add(nix::time::clock_gettime(nix::time::ClockId::CLOCK_MONOTONIC).map_or(0, |t| t.tv_nsec()));
    }
    std::hint::black_box(sum);
    start.elapsed().as_nanos() as f32 / calls.max(1) as f32
}

#[cfg(windows)]
fn clock_loop(calls: u32) -> f32 {
    let start = std::time::Instant::now();
    for _ in 0..calls {
        std::hint::black_box(std::process::id());
    }
    start.elapsed().as_nanos() as f32 / calls.max(1) as f32
}
