//! The update steps: `check`, `download`, `apply`, `rollback` and `ready` for the running
//! version, and `plan`, `settle`, `abandon` for the launcher. `apply` never touches the running
//! version: it adds a tree and writes `next.json`. The switch happens at a serve start, as a
//! trial: the new version becomes `current` only after it reported ready.
//!
//! The report is a record, not a message to one process: the version writes the `ready` mark,
//! and `settle` makes a marked version current. Every holder of the lock settles first, so a
//! version that reported ready stays, whichever process dies after the mark is written.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::fault;
use crate::layout::{exe, rename, Failure, FailureKind, Lock, Pending, Refusal, Root, SessionRecord};
use crate::manifest::{self, verify_archive, verify_tree, Artifact, Kind, Manifest};
use crate::{fetch, stage};

/// Env var that names the manifest URL, over the receipt's: for tests and for a mirror.
pub const URL_ENV: &str = "GOOFI_UPDATE_URL";

/// The program inside a version tree that the launcher starts.
pub const PROGRAM: &str = "goofi-app";

/// How long a version waits for its port at a start: the version before it may still hold the
/// port for an instant. After that the version ends.
pub const PORT_WAIT: Duration = Duration::from_secs(10);

/// A manifest that passed its signature and the admission checks, and where it came from.
pub struct Offer {
    pub manifest: Manifest,
    pub url: String,
}

/// What the button shows after `check`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Check {
    UpToDate { installed: String },
    /// A newer version exists. `download_bytes` counts only what is not on disk yet; `staged` says
    /// that it is ready and only a restart is missing.
    Available { installed: String, version: String, download_bytes: u64, staged: bool },
    /// A package manager owns the files: goofi shows its command and writes nothing.
    Managed { installed: String, manager: String, command: String },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Applied {
    pub version: String,
    pub from: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub installed: Option<String>,
    pub previous: Option<String>,
    pub pending: Option<Pending>,
    pub last_failure: Option<Failure>,
    pub manager: String,
    pub sessions: Vec<SessionRecord>,
}

pub fn status(root: &Root) -> Status {
    Status { installed: root.current(), previous: root.previous(), pending: root.pending(), last_failure: root.failure(), manager: root.receipt().manager, sessions: root.sessions() }
}

fn installed(root: &Root) -> Result<String, Refusal> {
    root.current().ok_or_else(|| Refusal::new("install", format!("{} has no current version; run the goofi installer", root.dir().display())))
}

/// Fetch the manifest and its signature, check the signature, and admit it against what is
/// installed.
pub fn offer(root: &Root) -> Result<Offer, Refusal> {
    offer_for(root, &installed(root)?, None)
}

/// `pin`: the one version the user asked for, at a first install.
fn offer_for(root: &Root, installed: &str, pin: Option<&str>) -> Result<Offer, Refusal> {
    let receipt = root.receipt();
    let url = std::env::var(URL_ENV).ok().filter(|v| !v.is_empty()).unwrap_or(receipt.manifest_url);
    if url.is_empty() {
        return Err(Refusal::new("fetch", "this install names no update server"));
    }
    let bytes = fetch::get(&url)?;
    let signature = String::from_utf8(fetch::get(&format!("{url}.minisig"))?).map_err(|_| Refusal::new("signature", "the manifest signature is not text"))?;
    let manifest = manifest::verify(&bytes, &signature)?;
    if let Some(pin) = pin.filter(|pin| *pin != manifest.version) {
        return Err(Refusal::new("version", format!("{url} holds version {}, not the version {pin} that was asked for", manifest.version)));
    }
    manifest.admit(installed, &receipt.channel, pin.is_some())?;
    Ok(Offer { manifest, url })
}

/// Is there a newer version, and may this install take it?
pub fn check(root: &Root) -> Result<Check, Refusal> {
    let installed = installed(root)?;
    let receipt = root.receipt();
    if receipt.manager != "self" {
        return Ok(Check::Managed { installed, manager: receipt.manager, command: receipt.upgrade_command });
    }
    let offer = offer(root)?;
    let version = offer.manifest.version.clone();
    if version == installed {
        return Ok(Check::UpToDate { installed });
    }
    if let Some(failure) = root.failure().filter(|f| f.version == version && f.kind == FailureKind::Abandoned) {
        return Err(Refusal::new("failed_before", format!("version {version} did not start on this machine ({}); goofi stays on {installed} until a newer version is published", failure.reason)));
    }
    let staged = root.pending().is_some_and(|p| p.version == version);
    let download_bytes = offer.manifest.artifacts.iter().filter(|a| !a.home(root).is_dir()).map(|a| a.size).sum();
    Ok(Check::Available { installed, version, download_bytes, staged })
}

/// Everything in staging is dead once the lock is held: downloads and half-unpacked trees.
fn sweep_staging(root: &Root) {
    for entry in fs::read_dir(root.staging()).into_iter().flatten().flatten() {
        let path = entry.path();
        let _ = if path.is_dir() { fs::remove_dir_all(&path) } else { fs::remove_file(&path) };
    }
}

/// Fetch every artifact of `offer` that is not on disk, each checked against the manifest.
/// Answers the artifacts with their archives. The caller holds the lock.
pub fn download(root: &Root, offer: &Offer, _lock: &Lock) -> Result<Vec<(Artifact, PathBuf)>, Refusal> {
    fs::create_dir_all(root.staging()).map_err(Refusal::io(format!("goofi cannot write to its install folder {}", root.dir().display())))?;
    let mut out = Vec::new();
    for artifact in offer.manifest.artifacts.iter().filter(|a| !a.home(root).is_dir()) {
        let part = root.staging().join(format!("{}.{}.part", artifact.sha256, std::process::id()));
        let archive = root.staging().join(format!("{}.archive", artifact.sha256));
        fetch::get_to_file(&fetch::sibling(&offer.url, &artifact.url), &part, artifact.size.max(1) * if fault::broken("nohash") { 1 << 20 } else { 1 })?;
        verify_archive(&part, artifact)?;
        rename(&part, &archive).map_err(Refusal::io("keep the download"))?;
        fault::kill_point("download-done");
        out.push((artifact.clone(), archive));
    }
    Ok(out)
}

/// Start the new version once with `--probe`: it must print its version and end with zero. A
/// program the OS refuses to run (an application control policy, a missing library, the wrong
/// architecture) is found here, before any pointer changes.
pub fn probe(root: &Root, version: &str) -> Result<(), Refusal> {
    if fault::broken("noprobe") {
        return Ok(());
    }
    let program = root.version(version).join(exe(PROGRAM));
    let fail = |why: String| Refusal::new("probe", format!("version {version} does not start on this machine: {why}. Nothing was changed"));
    let mut child = Command::new(&program).arg("--probe").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| fail(e.to_string()))?;
    let deadline = Instant::now() + Duration::from_secs(20);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(fail("it did not answer in 20 s".into()));
            }
        }
    };
    let mut said = String::new();
    if let Some(mut out) = child.stdout.take() {
        let _ = std::io::Read::read_to_string(&mut out, &mut said);
    }
    if !status.success() || !said.split_whitespace().any(|w| w == version) {
        return Err(fail(format!("it ended with {status} and said `{}`", said.trim())));
    }
    Ok(())
}

/// Download, check, stage and probe every artifact of `offer` that is not on disk. On a
/// refusal the root is as it was. The caller holds the lock.
fn place(root: &Root, offer: &Offer, lock: &Lock) -> Result<(), Refusal> {
    let version = &offer.manifest.version;
    sweep_staging(root);
    let missing: Vec<&Artifact> = offer.manifest.artifacts.iter().filter(|a| !a.home(root).is_dir()).collect();
    let need: u64 = missing.iter().map(|a| a.size + a.unpacked_size).sum();
    if let Some(free) = crate::layout::free_space(root.dir()).filter(|free| *free < need && !fault::broken("nospacecheck")) {
        return Err(Refusal::new("no_space", format!("goofi {version} needs {need} bytes in {}, {free} are free. Nothing was changed", root.dir().display())));
    }
    let made: Vec<PathBuf> = missing.iter().map(|a| a.home(root)).collect();
    let staged = (|| {
        let archives = download(root, offer, lock)?;
        fault::slow_point("downloaded");
        for (artifact, archive) in &archives {
            stage::stage(root, artifact, archive)?;
        }
        whole(root, version)?;
        probe(root, version)
    })();
    if let Err(e) = staged {
        if !fault::broken("noclean") && !fault::broken("inplace") {
            // Back to how it was: what this run put in place goes through staging, so that no
            // half-removed tree is ever under a live name.
            for home in made.iter().filter(|h| h.is_dir()) {
                let _ = fs::create_dir_all(root.staging());
                let _ = rename(home, &root.staging().join(format!("{}.{}.trash", home.file_name().unwrap_or_default().to_string_lossy(), std::process::id())));
            }
            sweep_staging(root);
        }
        root.log(&format!("{version}: refused: {e}"));
        return Err(e);
    }
    Ok(())
}

/// The tree of `version` and every component it names match their descriptions.
fn whole(root: &Root, version: &str) -> Result<(), Refusal> {
    let tree = verify_tree(&root.version(version), "goofi", version)?;
    for (name, wanted) in &tree.requires {
        verify_tree(&root.component(name, wanted), name, wanted)?;
    }
    Ok(())
}

/// Download, check, stage and probe the offered version, then name it as the version to try at
/// the next serve start. The running version and its files are not touched. On any refusal the
/// root is as it was.
pub fn apply(root: &Root) -> Result<Applied, Refusal> {
    let receipt = root.receipt();
    if receipt.manager != "self" {
        return Err(Refusal::new("managed", format!("{} installed goofi and updates it: {}", receipt.manager, receipt.upgrade_command)));
    }
    let lock = locked(root)?;
    let from = installed(root)?;
    let offer = offer(root)?;
    let version = offer.manifest.version.clone();
    if version == from {
        return Err(Refusal::new("up_to_date", format!("goofi {from} is the newest version")));
    }
    if root.pending().is_some_and(|p| p.version == version) && verify_tree(&root.version(&version), "goofi", &version).is_ok() {
        return Ok(Applied { version, from });
    }
    place(root, &offer, &lock)?;
    name_next(root, &version, &from)?;
    fault::kill_point("pending-written");
    sweep_staging(root);
    root.log(&format!("apply {version}: staged over {from}"));
    Ok(Applied { version, from })
}

/// The first install, into a root that holds the launcher and its receipt: the same download,
/// checks, staging and probe as an update. There is no version to go back to, so the probe is
/// the test and the version is current at once. `pin` asks for one exact version.
pub fn install(root: &Root, pin: Option<&str>) -> Result<Applied, Refusal> {
    let lock = root.try_lock()?;
    if let Some(have) = root.current() {
        return Err(Refusal::new("installed", format!("goofi {have} is installed in {}", root.dir().display())));
    }
    let offer = offer_for(root, "0.0.0", pin)?;
    let version = offer.manifest.version.clone();
    place(root, &offer, &lock)?;
    root.set_current(&version).map_err(Refusal::io("name the installed version"))?;
    sweep_staging(root);
    root.log(&format!("install: {version}"));
    Ok(Applied { version, from: String::new() })
}

/// An installer put the tree of `version` and its components in place: take it. With no
/// current version it is current at once. Over an older one it is the version to try at the
/// next serve start, with the trial and the way back of an update. Over a newer one nothing
/// changes: goofi does not go back because an old installer ran.
pub fn adopt(root: &Root, version: &str) -> Result<Applied, Refusal> {
    let _lock = locked(root)?;
    whole(root, version)?;
    probe(root, version)?;
    let parse = |v: &str| semver::Version::parse(v).map_err(|e| Refusal::new("manifest", format!("version `{v}`: {e}")));
    let from = root.current().filter(|c| root.version(c).join(exe(PROGRAM)).is_file());
    match &from {
        None => root.set_current(version).map_err(Refusal::io("name the installed version"))?,
        Some(from) if parse(version)? > parse(from)? => name_next(root, version, from)?,
        // The installer wrote its own version into the Apps list: say the true one again.
        Some(from) => displayed_version(root, from),
    }
    root.log(&format!("adopt: {version} over {from:?}"));
    Ok(Applied { version: version.to_string(), from: from.unwrap_or_default() })
}

/// Remove everything an install holds except the launcher: version trees, components, staging,
/// session records, the pointers, the log and the receipt. Refused while a session runs. The
/// caller (the install script, the uninstaller) removes the launcher and the folder.
pub fn uninstall(root: &Root) -> Result<(), Refusal> {
    let lock = root.try_lock()?;
    let running: Vec<String> = root.sessions().iter().map(|s| s.pid.to_string()).collect();
    if !running.is_empty() {
        return Err(Refusal::new("running", format!("goofi runs (process {}); close it first. Nothing was removed", running.join(", "))));
    }
    // The pointers go first: from here on the folder is no install, whatever is left of it.
    for file in ["current", "previous", "next.json", "ready", "update-error.json", "install.json"] {
        match fs::remove_file(root.dir().join(file)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(Refusal::io(format!("remove {file}"))(e)),
            _ => {}
        }
    }
    for dir in [root.versions(), root.components(), root.staging(), root.run(), root.dir().join("log")] {
        match fs::remove_dir_all(&dir) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(Refusal::io(format!("remove {}", dir.display()))(e)),
            _ => {}
        }
    }
    drop(lock);
    let _ = fs::remove_file(root.dir().join("update.lock"));
    Ok(())
}

/// Go back to the version before the current one, at the next serve start. Its tree was kept.
pub fn rollback(root: &Root) -> Result<Applied, Refusal> {
    let _lock = locked(root)?;
    let from = installed(root)?;
    let version = root.previous().filter(|p| *p != from).ok_or_else(|| Refusal::new("no_previous", "no earlier version is kept on this machine"))?;
    verify_tree(&root.version(&version), "goofi", &version)?;
    name_next(root, &version, &from)?;
    root.log(&format!("rollback: {version} named over {from}"));
    Ok(Applied { version, from })
}

/// What the launcher starts.
pub enum Start {
    /// The version that last reported ready.
    Plain { version: String },
    /// A version on trial: it becomes current when it reports ready. If the launcher sees it
    /// end or stay silent before that, `from` starts again. The lock is held for the whole
    /// trial, so one launcher tries at a time.
    Trial { version: String, from: String, lock: Lock },
}

/// The highest version that has a tree: the answer when the pointers name nothing that exists.
fn newest_tree(root: &Root) -> Option<String> {
    let mut found: Vec<semver::Version> = fs::read_dir(root.versions()).ok()?.flatten().filter(|e| e.path().is_dir()).filter_map(|e| semver::Version::parse(&e.file_name().to_string_lossy()).ok()).collect();
    found.sort();
    found.pop().map(|v| v.to_string())
}

/// Take the lock and settle. A step that writes pointers decides from settled records only.
fn locked(root: &Root) -> Result<Lock, Refusal> {
    let lock = root.try_lock()?;
    match settle(root, &lock) {
        Settled::Unwritten { pending, error } => Err(Refusal::io(format!("goofi cannot write that version {} is the current version", pending.version))(error)),
        _ => Ok(lock),
    }
}

/// Name the version to try at the next serve start. A ready mark is the answer of one trial:
/// it goes before the next trial is named.
fn name_next(root: &Root, version: &str, from: &str) -> Result<(), Refusal> {
    let pending = Pending { version: version.to_string(), from: from.to_string() };
    root.clear_ready().and_then(|()| root.set_pending(&pending)).map_err(Refusal::io("name the version to start next"))
}

/// The version `version` serves: it calls this when its server is bound, before its first
/// answer. For the version on trial this writes the ready mark, whole. From that write on the
/// version is kept. An error says that the version must not serve: the caller ends.
///
/// A launcher that goes back writes its reason first and reads the mark after (`abandon`). The
/// version writes the mark first and reads the reason after. So one of the two sees the other:
/// the version that serves is never the one whose tree is removed.
pub fn ready(root: &Root, version: &str) -> std::io::Result<()> {
    fault::hold_point("ready-bound");
    if root.pending().is_some_and(|p| p.version == version) {
        let refused = |e: std::io::Error| std::io::Error::new(e.kind(), format!("goofi cannot write to its install folder {}: {e}", root.dir().display()));
        root.set_ready(version).map_err(refused)?;
        fault::kill_point("ready-written");
        let gone_back = root.failure().filter(|f| f.kind == FailureKind::Abandoned && f.version == version);
        if let Some(failure) = gone_back.filter(|_| !fault::broken("one-read")) {
            return Err(std::io::Error::other(format!("goofi went back from this version: {}", failure.reason)));
        }
    }
    Ok(())
}

/// What the records ask for after `settle`.
pub enum Settled {
    /// No version waits.
    Clean,
    /// A version waits for its trial: it did not report ready.
    Untried(Pending),
    /// A version reported ready and the pointers could not be written. The reason is in the
    /// failure record; the version is the one to start, and the next holder of the lock tries
    /// the write again.
    Unwritten { pending: Pending, error: std::io::Error },
}

/// Bring the pointers to what the records say. Every holder of the lock calls this before it
/// decides anything. A version on trial that reported ready becomes current here, whoever
/// started it and whichever process died since; a commit that a death cut short is ended.
pub fn settle(root: &Root, lock: &Lock) -> Settled {
    let Some(pending) = root.pending() else {
        // A mark with no version on trial answers nothing.
        let _ = root.clear_ready();
        return Settled::Clean;
    };
    let version = &pending.version;
    let switched = root.current().as_deref() == Some(version);
    let ready = root.ready().as_deref() == Some(version) && root.version(version).join(exe(PROGRAM)).is_file();
    if !switched && !ready {
        return Settled::Untried(pending);
    }
    match commit(root, &pending, lock) {
        Ok(()) => Settled::Clean,
        Err(error) => {
            root.log(&format!("commit {version}: {error}"));
            let _ = root.set_failure(version, FailureKind::Commit, &error.to_string());
            Settled::Unwritten { pending, error }
        }
    }
}

/// Decide what to start. Only a serve start (`serve`) tries a pending version: a short command
/// that ends at once says nothing about whether a version comes up.
pub fn plan(root: &Root, serve: bool) -> Result<Start, Refusal> {
    if serve {
        if let Ok(lock) = root.try_lock() {
            match settle(root, &lock) {
                Settled::Clean => {}
                Settled::Unwritten { pending, .. } => return Ok(Start::Plain { version: pending.version }),
                Settled::Untried(pending) => {
                    if fault::broken("norollback") {
                        // The defect: switch at once, with no trial and no way back.
                        let _ = root.set_current(&pending.version);
                        let _ = root.clear_pending();
                    } else if !root.version(&pending.version).is_dir() {
                        drop_trial(root, &pending.version, "its files are missing").map_err(Refusal::io("forget the version whose files are missing"))?;
                    } else if fault::count_start(root) >= 2 {
                        // The defect `count-starts`: a start is taken for a failure of the version.
                        drop_trial(root, &pending.version, "it did not come up in 2 starts").map_err(Refusal::io("forget the version"))?;
                    } else {
                        // A launcher that died while it went back left its reason. This start
                        // tries the version again: the version must not read that reason.
                        if root.failure().is_some_and(|f| f.kind == FailureKind::Abandoned && f.version == pending.version) {
                            root.clear_failure().map_err(Refusal::io("remove the reason of the trial before"))?;
                        }
                        return Ok(Start::Trial { version: pending.version, from: pending.from, lock });
                    }
                }
            }
            sweep(root, &lock);
        }
    }
    let usable = |v: &String| root.version(v).join(exe(PROGRAM)).is_file();
    root.current().filter(usable).or_else(|| root.previous().filter(usable)).or_else(|| newest_tree(root).filter(usable))
        .map(|version| Start::Plain { version })
        .ok_or_else(|| Refusal::new("install", format!("{} holds no goofi version that can start; run the goofi installer", root.dir().display())))
}

/// Make the version on trial the current one. Each step is one whole write and can be done
/// again; the pending record goes last. So a process that dies in here leaves records from
/// which `settle` ends the work.
fn commit(root: &Root, pending: &Pending, lock: &Lock) -> std::io::Result<()> {
    let Pending { version, from } = pending;
    if root.current().as_deref() != Some(version) {
        root.set_previous(from)?;
        fault::kill_point("commit-previous");
        root.set_current(version)?;
    }
    fault::kill_point("commit-current");
    root.clear_ready()?;
    let _ = root.clear_failure();
    displayed_version(root, version);
    root.log(&format!("commit: {version} is current, {from} is kept"));
    fault::kill_point("commit-logged");
    root.clear_pending()?;
    sweep(root, lock);
    Ok(())
}

/// The launcher saw the trial of `version` fail: the process it started ended, or stayed
/// silent. The records decide, not that one process: a version that reported ready is made
/// current and kept. Answers whether the version was abandoned. An error says that a record
/// could not be written: the trial is still open, and the caller must not start it again in a
/// loop.
///
/// Another process of the version can report ready at any instant (one that outlived its
/// launcher). So the reason is written first and the records are read once more after: see
/// `ready`.
pub fn abandon(root: &Root, version: &str, reason: &str, lock: &Lock) -> std::io::Result<bool> {
    let on_trial = |settled: Settled| matches!(settled, Settled::Untried(pending) if pending.version == version);
    if !on_trial(settle(root, lock)) {
        return Ok(false);
    }
    root.set_failure(version, FailureKind::Abandoned, reason)?;
    fault::kill_point("abandon-decided");
    fault::hold_point("abandon-decided");
    if !fault::broken("one-read") && !on_trial(settle(root, lock)) {
        return Ok(false);
    }
    forget(root, version, reason).map(|()| true)
}

/// Forget a version on trial that cannot start: keep the reason for the user, then remove the
/// record and the tree. The reason is written first, so that no death leaves a removed version
/// unexplained.
fn drop_trial(root: &Root, version: &str, reason: &str) -> std::io::Result<()> {
    let _ = root.set_failure(version, FailureKind::Abandoned, reason);
    forget(root, version, reason)
}

fn forget(root: &Root, version: &str, reason: &str) -> std::io::Result<()> {
    root.clear_pending()?;
    let _ = root.clear_ready();
    fault::kill_point("abandon-noted");
    if let Some(current) = root.current() {
        displayed_version(root, &current);
    }
    let tree = root.version(version);
    if tree.is_dir() && root.current().as_deref() != Some(version) && fs::create_dir_all(root.staging()).is_ok() {
        let trash = root.staging().join(format!("{version}.{}.trash", std::process::id()));
        if rename(&tree, &trash).is_ok() {
            fault::kill_point("abandon-moved");
            let _ = fs::remove_dir_all(&trash);
        }
    }
    root.log(&format!("abandon: {version}: {reason}"));
    Ok(())
}

/// Windows: write the version the Apps list and winget read. Not an error when it fails.
fn displayed_version(root: &Root, version: &str) {
    let key = root.receipt().arp_key;
    if cfg!(windows) && !key.is_empty() {
        let path = format!(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\{key}");
        let done = Command::new("reg.exe").args(["add", &path, "/v", "DisplayVersion", "/t", "REG_SZ", "/d", version, "/f"]).stdout(Stdio::null()).stderr(Stdio::null()).status();
        root.log(&format!("DisplayVersion {version}: {done:?}"));
    }
}

/// Remove what nothing needs: staging, version trees that are neither current, previous,
/// pending nor in use by a running session, and components none of the kept versions names.
/// A tree leaves its live name by one rename before it is deleted.
pub fn sweep(root: &Root, _lock: &Lock) {
    sweep_staging(root);
    if fault::broken("nosweep") {
        return;
    }
    let pending = root.pending();
    let mut keep: BTreeSet<String> = root.current().into_iter().collect();
    if !fault::broken("gc-inuse") {
        keep.extend(root.previous());
        keep.extend(pending.iter().flat_map(|p| [p.version.clone(), p.from.clone()]));
        keep.extend(root.sessions().into_iter().map(|s| s.version));
    }
    let mut wanted = BTreeSet::new();
    let mut trash = Vec::new();
    for entry in fs::read_dir(root.versions()).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !keep.contains(&name) {
            trash.push(entry.path());
        } else if let Ok(text) = fs::read(entry.path().join("tree.json")) {
            if let Ok(tree) = serde_json::from_slice::<manifest::Tree>(&text) {
                wanted.extend(tree.requires.iter().map(|(name, version)| format!("{name}-{version}")));
            }
        }
    }
    for entry in fs::read_dir(root.components()).into_iter().flatten().flatten() {
        if !wanted.contains(&entry.file_name().to_string_lossy().into_owned()) {
            trash.push(entry.path());
        }
    }
    if !trash.is_empty() && fs::create_dir_all(root.staging()).is_ok() {
        for (n, path) in trash.iter().enumerate() {
            let away = root.staging().join(format!("{n}.{}.trash", std::process::id()));
            if rename(path, &away).is_ok() {
                fault::kill_point("sweep-moved");
                root.log(&format!("sweep: removed {}", path.display()));
                let _ = fs::remove_dir_all(&away);
            }
        }
    }
    for entry in fs::read_dir(root.dir()).into_iter().flatten().flatten() {
        if entry.path().extension().is_some_and(|e| e == "part") {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Every fault in the root, for a test or a support request: a pointer that names no tree, a
/// tree that does not match its description.
pub fn faults(root: &Root) -> Vec<String> {
    let mut out = Vec::new();
    match root.current() {
        None => out.push("`current` is missing or empty".to_string()),
        Some(v) if !root.version(&v).is_dir() => out.push(format!("`current` names {v}, which has no tree")),
        _ => {}
    }
    if let Some(p) = root.pending().filter(|p| !root.version(&p.version).is_dir()) {
        out.push(format!("`next.json` names {}, which has no tree", p.version));
    }
    for (dir, kind) in [(root.versions(), Kind::Version), (root.components(), Kind::Component)] {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let (tree, version) = match kind {
                Kind::Version => ("goofi", name.as_str()),
                Kind::Component => name.rsplit_once('-').unwrap_or((name.as_str(), "")),
            };
            if let Err(e) = verify_tree(&entry.path(), tree, version) {
                out.push(e.message);
            }
        }
    }
    out
}
