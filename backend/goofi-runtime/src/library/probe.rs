//! A `.py` node file: one probe imports it in the interpreter that will run it and answers its
//! declaration, the engine base its class derives included.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use goofi_core::probe::Introspection;
use goofi_supervisor::sync::Mutex;

/// The interpreter a file is probed and run with: the nodes' environment's.
#[derive(Clone, Debug)]
pub struct Python {
    pub interpreter: String,
    /// Where a probe's answer outlives the process: in the build dir, beside the built nodes.
    pub memo: PathBuf,
}

impl Python {
    pub fn new(interpreter: String) -> Python {
        let memo = goofi_supervisor::layout::runtime().build().join("probes");
        Python { interpreter, memo }
    }

    pub(crate) fn probe(&self, path: &Path) -> Result<Introspection, super::Failed> {
        introspect_memoised(path, &self.interpreter, &self.memo)
    }
}

/// Why a node file could not be introspected, phrased for the palette tooltip.
fn probe_reason(stderr: &str) -> String {
    if let Some(rest) = stderr.split("No module named ").nth(1) {
        let name: String = rest.trim_start().trim_matches(['\'', '"']).chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '.')
            .collect();
        if !name.is_empty() {
            return name;
        }
    }
    stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("probe failed").trim().to_string()
}

/// How long one probe may take: an import of a deep learning stack is tens of seconds on a
/// cold cache, never minutes.
const PROBE_WAIT: Duration = Duration::from_secs(300);

/// Run `goofi.introspect(path)` in `python` and parse the result. A file whose import fails
/// still answers the engine its class names, read from its text.
fn introspect(path: &Path, python: &str) -> Result<Introspection, super::Failed> {
    goofi_supervisor::progress::show(goofi_supervisor::progress::Progress::Reading(path.to_path_buf()));
    // The payload is a dup of fd 1 taken before fd 1 is rerouted to stderr, so anything an
    // import prints to stdout — even from a C extension — cannot corrupt the JSON.
    const PROBE: &str = "\
import goofi, json, os, sys
payload = os.fdopen(os.dup(1), 'wb')
os.dup2(2, 1)
sys.stdout = sys.stderr
try:
    payload.write(goofi.introspect(sys.argv[1]).encode())
except BaseException:
    try:
        payload.write(json.dumps({'engine': goofi.declared_engine(sys.argv[1])}).encode())
    except Exception:
        pass
    raise
finally:
    payload.close()
";
    let out = goofi_supervisor::child::output(
        format!("python probe {}", path.file_name().unwrap_or_default().to_string_lossy()),
        Command::new(python)
            .arg("-c")
            .arg(PROBE)
            .arg(path),
        PROBE_WAIT,
    )
    .map_err(|e| (format!("could not run `{python}`: {e}"), None))?;
    if !out.status.success() {
        let named = serde_json::from_slice::<serde_json::Value>(&out.stdout).ok();
        let engine = named.and_then(|v| v["engine"].as_str().map(str::to_string));
        return Err((probe_reason(&String::from_utf8_lossy(&out.stderr)), engine));
    }
    let json = String::from_utf8(out.stdout).map_err(|_| ("probe emitted non-UTF-8".to_string(), None))?;
    goofi_core::node::parse_introspection(&json).map_err(|e| (format!("malformed introspection: {e}"), None))
}

/// What decides a probe's answer, hashed: goofi's version, the file's bytes, and the interpreter
/// with what it has installed — the names of the distributions in its site-packages, so an
/// installed dependency re-probes the file that lacked it, while an environment provisioned
/// again from the same requirements answers from the memo. `None` only for a file that cannot
/// be read.
pub fn probe_key(path: &Path, python: &str) -> Option<String> {
    let file = std::fs::read(path).ok()?;
    let held = installed(Path::new(python));
    Some(goofi_build::digest([env!("CARGO_PKG_VERSION").as_bytes(), file.as_slice(), python.as_bytes(), held.as_bytes()]))
}

/// What `python`'s environment holds, as one string: its `pyvenv.cfg` (the interpreter's version
/// and base) and the sorted `.dist-info` names of its site-packages. A scan asks it for every
/// file, so a read is kept per interpreter until the site-packages changes.
fn installed(python: &Path) -> String {
    /// A listing, with the modification time of the site-packages it was read from.
    type Listing = (Option<std::time::SystemTime>, String);
    static READ: LazyLock<Mutex<HashMap<PathBuf, Listing>>> = LazyLock::new(Default::default);
    let venv = python.parent().and_then(Path::parent);
    let site = venv.and_then(goofi_supervisor::layout::site_packages);
    let changed = site.as_ref().and_then(|site| std::fs::metadata(site).and_then(|m| m.modified()).ok());
    if let Some((_, known)) = READ.lock().get(python).filter(|(at, _)| *at == changed) {
        return known.clone();
    }
    let config = venv.and_then(|v| std::fs::read_to_string(v.join("pyvenv.cfg")).ok()).unwrap_or_default();
    let mut dists: Vec<String> = site
        .and_then(|site| std::fs::read_dir(site).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".dist-info"))
        .collect();
    dists.sort();
    let answer = format!("{config}\n{}", dists.join("\n"));
    // A change in the instant of this read would not move the date: the listing is kept once
    // its date is older than any file system counts an instant.
    if changed.is_some_and(|at| at.elapsed().is_ok_and(|age| age > std::time::Duration::from_secs(2))) {
        READ.lock().insert(python.to_path_buf(), (changed, answer.clone()));
    }
    answer
}

/// The probe under `memo`, where its answer outlives the process: an import-heavy node costs
/// seconds to probe, and no boot should pay that twice for one file under one interpreter.
/// A FAILURE is never kept: it is as often the environment as the file — a half-installed wheel, a
/// basename shared with another bundle — and a memo of one outlives its cause silently. Failing is
/// also the cheap case, since an import that is going to raise raises on the first module.
fn introspect_memoised(path: &Path, python: &str, memo: &Path) -> Result<Introspection, super::Failed> {
    let Some(key) = probe_key(path, python) else { return introspect(path, python) };
    let entry = memo.join(format!("{key}.json"));
    // A memo from before a declaration named its engine is not an answer.
    let kept = std::fs::read_to_string(&entry).ok().and_then(|s| serde_json::from_str::<Introspection>(&s).ok());
    if let Some(hit) = kept.filter(|intro| !intro.engine.is_empty()) {
        goofi_supervisor::session::used(&entry);
        return Ok(hit);
    }
    let answer = introspect(path, python);
    if let Some(json) = answer.as_ref().ok().and_then(|intro| serde_json::to_string(intro).ok()) {
        let _ = goofi_supervisor::session::write_whole(&entry, json);
    }
    answer
}
