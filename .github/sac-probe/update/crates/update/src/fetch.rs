//! Reading a URL. The prototype reads `file://` and plain `http://`, which is enough for a test
//! server on loopback. The product reads `https://` with the HTTP client goofi already has; the
//! manifest signature, not the transport, is what makes a download trusted.

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::fault;
use crate::layout::Refusal;
use crate::manifest::hex;

/// The largest manifest or signature this program reads into memory.
const SMALL: u64 = 1 << 20;

/// The URL of `relative`, a sibling of the document at `base`; a full URL stays as it is (a
/// component that did not change is published with the release that first carried it).
pub fn sibling(base: &str, relative: &str) -> String {
    if relative.contains("://") {
        return relative.to_string();
    }
    match base.rfind('/') {
        Some(slash) => format!("{}{relative}", &base[..=slash]),
        None => relative.to_string(),
    }
}

fn open(url: &str) -> Result<Box<dyn Read>, Refusal> {
    let fail = |why: String| Refusal::new("fetch", format!("{url}: {why}"));
    if let Some(path) = url.strip_prefix("file://") {
        // `file:///C:/x` on Windows, `file:///x` elsewhere.
        let path = if cfg!(windows) { path.trim_start_matches('/') } else { path };
        return Ok(Box::new(File::open(path).map_err(|e| fail(e.to_string()))?));
    }
    let rest = url.strip_prefix("http://").ok_or_else(|| fail("only file:// and http:// in this prototype".into()))?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let address = if host.contains(':') { host.to_string() } else { format!("{host}:80") };
    let mut stream = TcpStream::connect(&address).map_err(|e| fail(e.to_string()))?;
    stream.set_read_timeout(Some(Duration::from_secs(30))).map_err(|e| fail(e.to_string()))?;
    write!(stream, "GET /{path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nUser-Agent: goofi-update\r\n\r\n").map_err(|e| fail(e.to_string()))?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).map_err(|e| fail(e.to_string()))?;
    if line.split_whitespace().nth(1) != Some("200") {
        return Err(fail(format!("the server answered `{}`", line.trim())));
    }
    let mut length = None;
    loop {
        line.clear();
        reader.read_line(&mut line).map_err(|e| fail(e.to_string()))?;
        if line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse::<u64>().ok();
            }
        }
    }
    Ok(match length {
        Some(length) => Box::new(reader.take(length)),
        None => Box::new(reader),
    })
}

/// A small document, whole.
pub fn get(url: &str) -> Result<Vec<u8>, Refusal> {
    let mut bytes = Vec::new();
    open(url)?.take(SMALL + 1).read_to_end(&mut bytes).map_err(|e| Refusal::new("fetch", format!("{url}: {e}")))?;
    if bytes.len() as u64 > SMALL {
        return Err(Refusal::new("fetch", format!("{url}: larger than {SMALL} bytes")));
    }
    Ok(bytes)
}

/// Stream `url` into `dest`, at most `limit` bytes, and answer the SHA-256 of what arrived. The
/// file is flushed to the disk before this returns.
pub fn get_to_file(url: &str, dest: &Path, limit: u64) -> Result<String, Refusal> {
    let mut reader = open(url)?;
    let mut file = File::create(dest).map_err(Refusal::io(format!("create {}", dest.display())))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    let mut total = 0u64;
    loop {
        let n = reader.read(&mut buf).map_err(|e| Refusal::new("fetch", format!("{url}: {e}")))?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > limit {
            return Err(Refusal::new("hash", format!("{url} is larger than the {limit} bytes the manifest names")));
        }
        hasher.update(&buf[..n]);
        file.write_all(&buf[..n]).map_err(Refusal::io(format!("write {}", dest.display())))?;
        if total * 2 >= limit {
            fault::kill_point("download-mid");
        }
    }
    file.sync_all().map_err(Refusal::io(format!("write {}", dest.display())))?;
    Ok(hex(&hasher.finalize()))
}
