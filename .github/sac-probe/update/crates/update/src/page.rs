//! What a user sees who started goofi from an icon and has no terminal: the default browser.
//! It shows the page of the goofi that serves, and it is the one place where such a user reads
//! why goofi did not start. A start from an icon needs the browser for the page, so a notice
//! there relies on nothing that the good start does not rely on, and it is one path on every
//! system: no dialog call of one system, and no file that a confined browser cannot read.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

use crate::{fault, os};

/// The first word of a start from an icon: serve if no goofi of this install serves on the
/// port, and show the page. With this word a refusal is also a notice in the browser.
pub const OPEN: &str = "open";

/// The launcher sets this for a version that it starts again after a version served in this
/// run: the page is open in a browser and loads the new version by itself.
pub const SHOWN_ENV: &str = "GOOFI_PAGE_SHOWN";

/// How long a notice waits for the browser to read it, and how long it answers after that (a
/// browser asks more than once).
const NOTICE_WAIT: Duration = Duration::from_secs(30);
const NOTICE_REST: Duration = Duration::from_secs(2);

/// The page of the goofi that serves on `port` of this machine.
pub fn url(port: u16) -> String {
    format!("http://127.0.0.1:{port}/")
}

/// Open `url` in the default browser of the user. Answers when the system took the request,
/// not when the page is shown.
pub fn open(url: &str) -> std::io::Result<()> {
    match fault::opened(url) {
        Some(done) => done,
        None => os::open(url),
    }
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Say `text` to a user who has no terminal: one page in the default browser, which this
/// process serves from the loopback until the browser read it. Answers whether a browser read
/// it. The caller says the same text on the standard error first.
pub fn notice(text: &str) -> bool {
    // The defect `silent-refusal`: a refusal goes to the standard error alone.
    if fault::broken("silent-refusal") {
        return false;
    }
    let Ok(listener) = TcpListener::bind(("127.0.0.1", 0)) else { return false };
    let Ok(address) = listener.local_addr() else { return false };
    if let Err(e) = open(&url(address.port())) {
        eprintln!("goofi: the browser did not open for this text: {e}");
        return false;
    }
    let body = format!("<!doctype html><meta charset=\"utf-8\"><title>goofi did not start</title>\n<h1>goofi did not start</h1><p id=\"why\">{}</p>\n", escaped(text));
    let _ = listener.set_nonblocking(true);
    let (mut read, mut until) = (false, Instant::now() + NOTICE_WAIT);
    while Instant::now() < until {
        let Ok((mut stream, _)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(20));
            continue;
        };
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let (mut head, mut buffer) = (Vec::new(), [0u8; 1024]);
        while !head.windows(4).any(|w| w == b"\r\n\r\n") && head.len() < 8192 {
            match stream.read(&mut buffer) {
                Ok(n) if n > 0 => head.extend_from_slice(&buffer[..n]),
                _ => break,
            }
        }
        let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}", body.len());
        if !read {
            (read, until) = (true, Instant::now() + NOTICE_REST);
        }
    }
    read
}
