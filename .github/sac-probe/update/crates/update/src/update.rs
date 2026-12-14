//! The update steps: `check`, `download`, `apply`, `rollback`, `retry`, `cancel` and `ready`
//! for the running version, and `plan`, `begin`, `settle`, `judge`, `abandon`, `postpone` for
//! the launcher. `apply` never touches the running version: it adds a tree and writes
//! `next.json`. The switch happens at a serve start, as a trial: the new version becomes
//! `current` only after it reported ready.
//!
//! The report is a record, not a message to one process: the version writes the `ready` mark,
//! and `settle` makes a marked version current. Every holder of the lock settles first, so a
//! version that reported ready stays, whichever process dies after the mark is written.
//!
//! A step decides from records that it read. A record that cannot be read is not an absent
//! record: the step stops and changes nothing ([`Unreadable`]).
//!
//! A trial has a record of its begin (`Pending::begun`), written before the version starts.
//! Every end that a launcher lives to see takes it away: the ready mark (the commit), a verdict
//! (the removal), an end that is no verdict (`postpone`). A start that finds it with no mark
//! and no reason knows that nothing lived to say how the trial ended. It starts the version
//! before, and the user says `retry` or `cancel`: goofi neither tries again nor removes by
//! itself, so no start can loop and no version is lost without the user's word.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::layout::{exe, move_away, Failure, FailureKind, Lock, Pending, Refusal, Root, SessionRecord, Unreadable};
use crate::manifest::{self, verify_archive, verify_tree, Artifact, Kind, Manifest};
use crate::{fault, fetch, os, stage, REFUSED};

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
    /// The version whose trial ended with no record of its end: the page asks the user.
    pub unfinished: Option<String>,
    /// The sentence of that question.
    pub question: Option<String>,
    pub last_failure: Option<Failure>,
    pub manager: String,
    pub sessions: Vec<SessionRecord>,
}

pub fn status(root: &Root) -> Result<Status, Refusal> {
    let unfinished = unfinished(root)?;
    let question = unfinished.as_ref().map(Pending::question);
    Ok(Status { installed: root.current()?, previous: root.previous()?, pending: root.pending()?, unfinished: unfinished.map(|p| p.version), question, last_failure: root.failure()?, manager: root.receipt()?.manager, sessions: root.sessions()? })
}

/// The version whose trial ended with no record of its end, as the records say now. The
/// launcher of a trial holds the update lock while it lives: with the lock held, a trial runs
/// and nothing ended. The lock is asked only when the records name a trial that began.
fn unfinished(root: &Root) -> Result<Option<Pending>, Unreadable> {
    let Some(pending) = root.pending()?.filter(|p| p.begun) else { return Ok(None) };
    if root.ready()?.as_deref() == Some(pending.version.as_str()) {
        return Ok(None);
    }
    Ok(root.try_lock().is_ok().then_some(pending))
}

fn unfinished_refusal(pending: &Pending) -> Refusal {
    Refusal::new("unfinished", format!("{} (`update retry`, `update cancel`)", pending.question()))
}

fn installed(root: &Root) -> Result<String, Refusal> {
    root.current()?.ok_or_else(|| Refusal::new("install", format!("{} has no current version; run the goofi installer", root.dir().display())))
}

/// Fetch the manifest and its signature, check the signature, and admit it against what is
/// installed.
pub fn offer(root: &Root) -> Result<Offer, Refusal> {
    offer_for(root, &installed(root)?, None)
}

/// `pin`: the one version the user asked for, at a first install.
fn offer_for(root: &Root, installed: &str, pin: Option<&str>) -> Result<Offer, Refusal> {
    let receipt = root.receipt()?;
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
    let receipt = root.receipt()?;
    if receipt.manager != "self" {
        return Ok(Check::Managed { installed, manager: receipt.manager, command: receipt.upgrade_command });
    }
    let offer = offer(root)?;
    let version = offer.manifest.version.clone();
    if version == installed {
        return Ok(Check::UpToDate { installed });
    }
    if let Some(failure) = root.failure()?.filter(|f| f.version == version && f.kind == FailureKind::Abandoned) {
        return Err(Refusal::new("failed_before", format!("version {version} did not start on this machine ({}); goofi stays on {installed} until a newer version is published", failure.reason)));
    }
    if let Some(pending) = unfinished(root)?.filter(|p| p.version == version) {
        return Err(unfinished_refusal(&pending));
    }
    let staged = root.pending()?.is_some_and(|p| p.version == version);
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
        move_away(&part, &archive).map_err(Refusal::io("keep the download"))?;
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
    if let Some(free) = os::free_space(root.dir()).filter(|free| *free < need && !fault::broken("nospacecheck")) {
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
                let _ = move_away(home, &root.staging().join(format!("{}.{}.trash", home.file_name().unwrap_or_default().to_string_lossy(), std::process::id())));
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
    let receipt = root.receipt()?;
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
    if let Some(pending) = root.pending()?.filter(|p| p.version == version) {
        // A background download must not be the word of the user that tries the version again.
        if pending.begun && !fault::broken("apply-rearms") {
            return Err(unfinished_refusal(&pending));
        }
        if pending.begun {
            // The defect `apply-rearms`: `apply` names the version again.
            name_next(root, &version, &from)?;
        }
        if verify_tree(&root.version(&version), "goofi", &version).is_ok() {
            return Ok(Applied { version, from });
        }
    }
    fault::trace("apply-begin");
    if fault::broken("early-pending") {
        // The defect: the version is named before its tree is in place.
        name_next(root, &version, &from)?;
    }
    place(root, &offer, &lock)?;
    name_next(root, &version, &from)?;
    fault::kill_point("pending-written");
    sweep_staging(root);
    root.log(&format!("apply {version}: staged over {from}"));
    fault::trace("apply-end");
    Ok(Applied { version, from })
}

/// The first install, into a root that holds the launcher and its receipt: the same download,
/// checks, staging and probe as an update. There is no version to go back to, so the probe is
/// the test and the version is current at once. `pin` asks for one exact version.
pub fn install(root: &Root, pin: Option<&str>) -> Result<Applied, Refusal> {
    let lock = root.try_lock()?;
    match root.current() {
        Ok(None) => {}
        Ok(Some(have)) => return Err(Refusal::new("installed", format!("goofi {have} is installed in {}", root.dir().display()))),
        // The repair of a damaged `current`: the installer names the installed version again.
        Err(e) if e.damaged() => root.log(&format!("install: repair: {e}")),
        Err(e) => return Err(e.into()),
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
/// changes: goofi does not go back because an old installer ran. A `current` that is damaged is
/// no current version: the installer is its repair, and `version` is current at once.
pub fn adopt(root: &Root, version: &str) -> Result<Applied, Refusal> {
    let lock = root.try_lock()?;
    let current = match root.current() {
        Err(e) if e.damaged() => {
            root.log(&format!("adopt: repair: {e}"));
            None
        }
        other => {
            other?;
            settled(root, &lock)?;
            root.current()?
        }
    };
    whole(root, version)?;
    probe(root, version)?;
    let parse = |v: &str| semver::Version::parse(v).map_err(|e| Refusal::new("manifest", format!("version `{v}`: {e}")));
    let from = current.filter(|c| root.version(c).join(exe(PROGRAM)).is_file());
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
    let running: Vec<String> = root.sessions()?.iter().map(|s| s.pid.to_string()).collect();
    if !running.is_empty() {
        return Err(Refusal::new("running", format!("goofi runs (process {}); close it first. Nothing was removed", running.join(", "))));
    }
    // The pointers go first: from here on the folder is no install, whatever is left of it.
    // The defect `uninstall-short`: the list is the one from before the records of the trial.
    let short = fault::broken("uninstall-short");
    for file in ["current", "previous", "next.json", "ready", "update-error.json", "install.json"].into_iter().filter(|file| !short || !["next.json", "ready"].contains(file)) {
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
    let version = root.previous()?.filter(|p| *p != from).ok_or_else(|| Refusal::new("no_previous", "no earlier version is kept on this machine"))?;
    verify_tree(&root.version(&version), "goofi", &version)?;
    name_next(root, &version, &from)?;
    root.log(&format!("rollback: {version} named over {from}"));
    Ok(Applied { version, from })
}

/// What `cancel` removed.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Cancelled {
    /// The version that waited, when its record could be read.
    pub version: Option<String>,
    /// The records that were damaged and are removed.
    pub removed: Vec<String>,
}

/// Forget the version that waits for its first start: the way out when that version does not
/// come up and takes goofi, or the machine, down with it at each start. No count of starts can
/// tell that case from a launcher that was killed, so goofi never decides it: the user does,
/// with this op. It also removes the records of the update that are damaged. The current
/// version stays. A version that reported ready is not cancelled: it is the current version
/// (`rollback` goes back from it).
pub fn cancel(root: &Root) -> Result<Cancelled, Refusal> {
    let lock = root.try_lock()?;
    // A damaged record holds nothing that goofi wrote: it goes first. With a damaged pending
    // record the mark answers a trial that is not known: it goes too. The tree that waited is
    // removed by the next start, which keeps no tree that no record names.
    let removed: Vec<String> = root.damaged_records().into_iter().map(|e| e.file).collect();
    for file in &removed {
        root.remove_record(file).map_err(Refusal::io(format!("remove the damaged record {file}")))?;
    }
    if !removed.is_empty() {
        if removed.iter().any(|file| file == "next.json") {
            root.clear_ready().map_err(Refusal::io("remove the ready mark"))?;
        }
        root.log(&format!("cancel: removed the damaged records {removed:?}"));
    }
    match settle(root, &lock)? {
        Settled::Clean if removed.is_empty() => Err(nothing_waits()),
        Settled::Clean => Ok(Cancelled { version: None, removed }),
        // A removal that a death cut short is ended: the version is gone, as the user asks.
        Settled::GivenUp(pending) => Ok(Cancelled { version: Some(pending.version), removed }),
        Settled::Unwritten { pending, error } => Err(unwritten(&pending, error)),
        Settled::Untried(pending) => match give_up(root, &pending.version, FailureKind::Cancelled, "the user cancelled it before it was ready", &lock)? {
            true => Ok(Cancelled { version: Some(pending.version), removed }),
            false => Err(Refusal::new("ready", format!("version {} reported ready in this instant: it is the current version", pending.version))),
        },
    }
}

fn nothing_waits() -> Refusal {
    Refusal::new("nothing_waits", "no update waits for its first start; nothing was changed")
}

fn unwritten(pending: &Pending, error: std::io::Error) -> Refusal {
    Refusal::io(format!("goofi cannot write that version {} is the current version", pending.version))(error)
}

/// The word of the user for a version whose trial ended with no record of its end: the next
/// serve start tries it again. Answers the version that waits. A version that waits with no
/// trial begun is tried at the next start already: this changes nothing then.
pub fn retry(root: &Root) -> Result<Applied, Refusal> {
    // The defect `no-retry`: goofi has no such step.
    if fault::broken("no-retry") {
        return Err(Refusal::new("usage", "unknown step `retry`"));
    }
    let lock = root.try_lock()?;
    match rearm(root, &lock)? {
        Settled::Untried(pending) => Ok(Applied { version: pending.version, from: pending.from }),
        Settled::Unwritten { pending, error } => Err(unwritten(&pending, error)),
        Settled::Clean | Settled::GivenUp(_) => Err(nothing_waits()),
    }
}

/// Settle, and take the record of the begin from a version that still waits: the next serve
/// start tries it.
fn rearm(root: &Root, lock: &Lock) -> Result<Settled, Refusal> {
    match settle(root, lock)? {
        Settled::Untried(pending) if pending.begun => {
            let pending = Pending { begun: false, ..pending };
            root.set_pending(&pending).map_err(Refusal::io(format!("goofi cannot write to its install folder {}", root.dir().display())))?;
            Ok(Settled::Untried(pending))
        }
        other => Ok(other),
    }
}

/// The launcher is about to start `version` on trial: write that the trial began, on the disk,
/// before the version starts. A refusal says that the trial must not start: a trial with no
/// record of its begin could be tried at every start.
pub fn begin(root: &Root, version: &str, from: &str, _lock: &Lock) -> Result<(), Refusal> {
    let pending = Pending { version: version.to_string(), from: from.to_string(), begun: true };
    match root.set_pending(&pending) {
        // The defect: a record of the begin that cannot be written is taken for written.
        Err(_) if fault::broken("begun-unchecked") => Ok(()),
        done => done.map_err(Refusal::io(format!("goofi cannot write to its install folder {}", root.dir().display()))),
    }
}

/// The launcher saw the trial end with no verdict: a stop request, an end with success, a start
/// that the environment refused. The version stays on trial, and the next start tries it with
/// no question: the record of the begin goes. Answers what the records say after that.
pub fn postpone(root: &Root, lock: &Lock) -> Result<Settled, Refusal> {
    // The defect `end-unrecorded`: the launcher does not write the end that it saw.
    if fault::broken("end-unrecorded") {
        return settle(root, lock);
    }
    rearm(root, lock)
}

/// What the launcher starts.
pub enum Start {
    /// The version that last reported ready. `unfinished`: a version waits whose trial ended with
    /// no record of its end; it is not tried, and the page of this version asks the user.
    /// `unchecked`: a version waits, and this start did not check it because the update lock was
    /// not free; the launcher says so.
    Plain { version: String, unfinished: Option<Pending>, unchecked: Option<Refusal> },
    /// A version on trial: it becomes current when it reports ready. If the launcher sees it
    /// fail before that, `from` starts again. The lock is held for the whole trial, so one
    /// launcher tries at a time.
    Trial { version: String, from: String, lock: Lock },
}

/// The highest version that has a tree: the answer when the pointers name nothing that exists.
fn newest_tree(root: &Root) -> Option<String> {
    let mut found: Vec<semver::Version> = fs::read_dir(root.versions()).ok()?.flatten().filter(|e| e.path().is_dir()).filter_map(|e| semver::Version::parse(&e.file_name().to_string_lossy()).ok()).collect();
    found.sort();
    found.pop().map(|v| v.to_string())
}

/// Settle, and refuse when a version that reported ready cannot be made current.
fn settled(root: &Root, lock: &Lock) -> Result<(), Refusal> {
    match settle(root, lock)? {
        Settled::Unwritten { pending, error } => Err(unwritten(&pending, error)),
        _ => Ok(()),
    }
}

/// Take the lock and settle. A step that writes pointers decides from settled records only.
fn locked(root: &Root) -> Result<Lock, Refusal> {
    let lock = root.try_lock()?;
    settled(root, &lock)?;
    Ok(lock)
}

/// Name the version to try at the next serve start. A ready mark and a reason are the answers
/// of one trial: they go before the next trial is named, so that `settle` never reads the
/// answer of an earlier trial for this one.
fn name_next(root: &Root, version: &str, from: &str) -> Result<(), Refusal> {
    let pending = Pending { version: version.to_string(), from: from.to_string(), begun: false };
    root.clear_ready().and_then(|()| root.clear_failure()).and_then(|()| root.set_pending(&pending)).map_err(Refusal::io("name the version to start next"))
}

/// The version `version` serves: it calls this when its server is bound, before its first
/// answer. For the version on trial this writes the ready mark, whole and on the disk. From
/// that write on the version is kept. A refusal says that the version must not serve: the
/// caller ends with [`REFUSED`], because the cause is the install folder and not the version.
///
/// A launcher that goes back, and a user who cancels, write their reason first and read the
/// mark after (`give_up`). The version writes the mark first and reads the reason after. So one
/// of the two sees the other: the version that serves is never the one whose tree is removed.
/// A process of the version that reads the records after all of that (it outlived its launcher
/// and was slow) finds no pending record: it reads the reason too, unless it is the current
/// version.
///
/// The launcher of the trial holds the lock and makes the marked version current. A version
/// whose launcher died finds the lock free and does that itself: no later start is needed.
pub fn ready(root: &Root, version: &str) -> Result<(), Refusal> {
    fault::hold_point("ready-bound");
    if root.pending()?.is_some_and(|p| p.version == version) {
        match root.set_ready(version) {
            // The defect: a version that cannot report ready serves.
            Err(_) if fault::broken("serve-unmarked") => return Ok(()),
            done => done.map_err(Refusal::io(format!("goofi cannot write to its install folder {}", root.dir().display())))?,
        }
        fault::kill_point("ready-written");
        if let (Ok(lock), false) = (root.try_lock(), fault::broken("no-self-settle")) {
            let _ = settle(root, &lock);
        }
    } else if root.current()?.as_deref() == Some(version) || fault::broken("serve-forgotten") {
        return Ok(());
    }
    let gone_back = root.failure()?.filter(|f| f.kind != FailureKind::Commit && f.version == version);
    if let Some(failure) = gone_back.filter(|_| !fault::broken("one-read")) {
        return Err(Refusal::new("gone_back", format!("goofi went back from this version: {}", failure.reason)));
    }
    Ok(())
}

/// What the records ask for after `settle`.
pub enum Settled {
    /// No version waits.
    Clean,
    /// A version waits for its trial: it did not report ready.
    Untried(Pending),
    /// A version was on trial, and a launcher or the user gave it up and wrote why: it is
    /// removed now.
    GivenUp(Pending),
    /// A version reported ready and the pointers could not be written. The reason is in the
    /// failure record; the version is the one to start, and the next holder of the lock tries
    /// the write again.
    Unwritten { pending: Pending, error: std::io::Error },
}

/// Bring the pointers to what the records say. Every holder of the lock calls this before it
/// decides anything. A version on trial that reported ready becomes current here, whoever
/// started it and whichever process died since; a commit that a death cut short is ended. A
/// version with no mark whose reason is written (`give_up`) is removed here: this is the one
/// place that does it, so a removal that a death cut short is ended too. A record that cannot
/// be read, or a removal that the system refuses, ends this with a refusal.
pub fn settle(root: &Root, lock: &Lock) -> Result<Settled, Refusal> {
    let Some(pending) = root.pending()? else {
        // A mark with no version on trial answers nothing.
        let _ = root.clear_ready();
        return Ok(Settled::Clean);
    };
    let version = &pending.version;
    let switched = root.current()?.as_deref() == Some(version);
    let ready = root.ready()?.as_deref() == Some(version) && root.version(version).join(exe(PROGRAM)).is_file();
    if !switched && !ready {
        // The reason is the verdict of a launcher that saw the version fail, or the word of
        // the user. `name_next` removes the reason of an earlier trial, so this one is of this
        // trial.
        if let Some(failure) = root.failure()?.filter(|f| f.kind != FailureKind::Commit && f.version == *version) {
            forget(root, version, &failure.reason).map_err(Refusal::io(format!("goofi cannot write to its install folder {}", root.dir().display())))?;
            return Ok(Settled::GivenUp(pending));
        }
        return Ok(Settled::Untried(pending));
    }
    Ok(match commit(root, &pending, switched, lock) {
        Ok(()) => Settled::Clean,
        Err(error) => {
            root.log(&format!("commit {version}: {error}"));
            let _ = root.set_failure(version, FailureKind::Commit, &error.to_string());
            Settled::Unwritten { pending, error }
        }
    })
}

/// Decide what to start. Only a serve start (`serve`) tries a pending version: a short command
/// that ends at once says nothing about whether a version comes up. A short command reads
/// `current` alone, so `goofi update cancel` starts when a record of the update is damaged.
/// `kept`: the lock of the launcher's last decision, kept to this one, so that no other process
/// decides between the two.
pub fn plan(root: &Root, serve: bool, kept: Option<Lock>) -> Result<Start, Refusal> {
    let mut unfinished = None;
    let mut unchecked = None;
    if serve {
        match kept.map_or_else(|| root.try_lock(), Ok) {
            Err(refusal) => unchecked = root.pending().ok().flatten().filter(|_| !fault::broken("busy-silent")).map(|_| refusal),
            Ok(lock) => {
                // The defect `mark-second`: the record that the trial began is read before the mark.
                if let Some(pending) = root.pending()?.filter(|p| p.begun && fault::broken("mark-second")) {
                    let version = installed(root)?;
                    return Ok(Start::Plain { version, unfinished: Some(pending), unchecked: None });
                }
                match settle(root, &lock)? {
                    Settled::Clean | Settled::GivenUp(_) => {}
                    Settled::Unwritten { pending, .. } => return Ok(Start::Plain { version: pending.version, unfinished: None, unchecked: None }),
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
                        } else if pending.begun && !fault::broken("try-unfinished") {
                            // A trial of this version began and nothing lived to say how it ended.
                            // It is not tried again and not removed: the version before starts,
                            // and the user decides.
                            unfinished = Some(pending);
                        } else {
                            return Ok(Start::Trial { version: pending.version, from: pending.from, lock });
                        }
                    }
                }
                sweep(root, &lock)?;
            }
        }
    }
    // The version that is not tried is not the one to fall back to.
    let held = unfinished.as_ref().map(|p| p.version.clone());
    let usable = |v: &String| Some(v) != held.as_ref() && root.version(v).join(exe(PROGRAM)).is_file();
    let version = match root.current()?.filter(usable) {
        Some(version) => Some(version),
        None => match root.previous()?.filter(usable) {
            Some(version) => Some(version),
            None => newest_tree(root).filter(usable),
        },
    };
    version.map(|version| Start::Plain { version, unfinished, unchecked }).ok_or_else(|| Refusal::new("install", format!("{} holds no goofi version that can start; run the goofi installer", root.dir().display())))
}

/// Make the version on trial the current one. Each step is one whole write that is on the disk
/// when it returns, and can be done again; the pending record goes last. So a process that dies
/// in here, or a power loss, leaves records from which `settle` ends the work. `switched`:
/// `current` names the version already.
fn commit(root: &Root, pending: &Pending, switched: bool, lock: &Lock) -> std::io::Result<()> {
    let Pending { version, from, .. } = pending;
    fault::trace("commit-begin");
    if fault::broken("pending-first") {
        // The defect: the pending record is removed before `current` is written.
        root.clear_pending()?;
    }
    if !switched {
        root.set_previous(from)?;
        fault::kill_point("commit-previous");
        match root.set_current(version) {
            // The defect: the write of `current` is not checked.
            Err(_) if fault::broken("commit-unchecked") => {}
            done => done?,
        }
    }
    fault::kill_point("commit-current");
    root.clear_ready()?;
    let _ = root.clear_failure();
    displayed_version(root, version);
    root.log(&format!("commit: {version} is current, {from} is kept"));
    fault::kill_point("commit-logged");
    root.clear_pending()?;
    fault::trace("commit-end");
    let _ = sweep(root, lock);
    Ok(())
}

/// How the process of a version on trial ended, before the launcher saw a ready mark.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Judgement {
    /// The version failed by itself: the launcher goes back from it.
    Failed,
    /// A stop request ended it, or reached the launcher: this start says nothing about the
    /// version.
    Stopped,
    /// It ended with success: it did what it was asked (a stop from the page, a start that only
    /// prints) and says nothing about whether the version serves.
    Done,
    /// The environment refused its start ([`REFUSED`]): the version said why.
    Refused,
}

impl Judgement {
    /// Why the launcher does not judge the version, for the user.
    pub fn reason(self) -> &'static str {
        match self {
            Judgement::Failed => "it failed",
            Judgement::Stopped => "it was stopped before it was ready",
            Judgement::Done => "it ended before it was ready, as it was asked",
            Judgement::Refused => "the system did not let it start",
        }
    }
}

/// Judge the end of a trial process. `asked`: a stop request reached the launcher. `stopped`:
/// the system says that a stop request ended the process. `code`: its exit code, if it has one.
/// Only [`Judgement::Failed`] is a verdict about the version. A launcher that got a stop
/// request does not judge: it cannot tell the end that the request made from a failure.
pub fn judge(asked: bool, stopped: bool, code: Option<i32>) -> Judgement {
    // The defect `judge-stopped`: every end before the mark is a failure of the version.
    if (asked || stopped) && !fault::broken("judge-stopped") {
        Judgement::Stopped
    } else if code == Some(0) && !fault::broken("judge-stopped") {
        Judgement::Done
    } else if code == Some(REFUSED) && !fault::broken("refusal-is-verdict") {
        Judgement::Refused
    } else {
        Judgement::Failed
    }
}

/// The launcher saw the trial of `version` fail: the process it started ended by itself with a
/// failure, or stayed silent. The records decide, not that one process: a version that reported
/// ready is made current and kept. Answers whether the version was abandoned. A refusal says
/// that a record could not be read or written: the trial is still open, and the caller must not
/// start it again in a loop.
pub fn abandon(root: &Root, version: &str, reason: &str, lock: &Lock) -> Result<bool, Refusal> {
    give_up(root, version, FailureKind::Abandoned, reason, lock)
}

/// Remove the version on trial, for `reason`. Another process of the version can report ready
/// at any instant (one that outlived its launcher). So the reason is written first and the
/// records are read once more after: see `ready`.
fn give_up(root: &Root, version: &str, kind: FailureKind, reason: &str, lock: &Lock) -> Result<bool, Refusal> {
    if !matches!(settle(root, lock)?, Settled::Untried(pending) if pending.version == version) {
        return Ok(false);
    }
    let unwritten = Refusal::io(format!("goofi cannot write to its install folder {}", root.dir().display()));
    if fault::broken("reason-last") {
        // The defect: the reason is written after the version is removed.
        forget(root, version, reason).map_err(&unwritten)?;
        root.set_failure(version, kind, reason).map_err(&unwritten)?;
        return Ok(true);
    }
    root.set_failure(version, kind, reason).map_err(&unwritten)?;
    fault::kill_point("abandon-decided");
    fault::hold_point("abandon-decided");
    if fault::broken("one-read") {
        // The defect: the mark is not read again after the reason is written.
        forget(root, version, reason).map_err(&unwritten)?;
        return Ok(true);
    }
    // The records are read once more, now with the reason in them: a mark makes the version
    // current, and no mark removes it.
    Ok(matches!(settle(root, lock)?, Settled::GivenUp(pending) if pending.version == version))
}

/// Forget a version on trial that cannot start: keep the reason for the user, then remove the
/// record and the tree. The reason is written first, so that no death leaves a removed version
/// unexplained.
fn drop_trial(root: &Root, version: &str, reason: &str) -> std::io::Result<()> {
    let _ = root.set_failure(version, FailureKind::Abandoned, reason);
    forget(root, version, reason)
}

fn forget(root: &Root, version: &str, reason: &str) -> std::io::Result<()> {
    match root.clear_pending() {
        // The defect: a pending record that cannot be removed is taken for removed.
        Err(_) if fault::broken("abandon-unchecked") => {}
        done => done?,
    }
    let _ = root.clear_ready();
    fault::kill_point("abandon-noted");
    let current = root.current().ok().flatten();
    if let Some(current) = &current {
        displayed_version(root, current);
    }
    let tree = root.version(version);
    if tree.is_dir() && current.as_deref() != Some(version) && fs::create_dir_all(root.staging()).is_ok() {
        let trash = root.staging().join(format!("{version}.{}.trash", std::process::id()));
        if move_away(&tree, &trash).is_ok() {
            fault::kill_point("abandon-moved");
            let _ = fs::remove_dir_all(&trash);
        }
    }
    root.log(&format!("forget: {version}: {reason}"));
    Ok(())
}

/// Write the version that the system's list of installed programs shows. Not an error when it
/// fails.
fn displayed_version(root: &Root, version: &str) {
    let Ok(receipt) = root.receipt() else { return };
    if !receipt.arp_key.is_empty() {
        if let Some(said) = os::shown_version(&receipt.arp_key, version) {
            root.log(&said);
        }
    }
}

/// Remove what nothing needs: staging, version trees that are neither current, previous,
/// pending nor in use by a running session, and components none of the kept versions names.
/// A tree leaves its live name by one rename before it is deleted. With a record that cannot be
/// read, which trees are needed is not known: no tree is removed.
pub fn sweep(root: &Root, _lock: &Lock) -> Result<(), Unreadable> {
    sweep_staging(root);
    if fault::broken("nosweep") {
        return Ok(());
    }
    let pending = root.pending()?;
    let mut keep: BTreeSet<String> = root.current()?.into_iter().collect();
    let (previous, sessions) = (root.previous()?, root.sessions()?);
    if !fault::broken("gc-inuse") {
        keep.extend(previous);
        keep.extend(pending.iter().flat_map(|p| [p.version.clone(), p.from.clone()]));
        keep.extend(sessions.into_iter().map(|s| s.version));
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
            if move_away(path, &away).is_ok() {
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
    Ok(())
}

/// Every fault in the root, for a test or a support request: a record that cannot be read, a
/// pointer that names no tree, a tree that does not match its description.
pub fn faults(root: &Root) -> Vec<String> {
    let mut out = Vec::new();
    match root.current() {
        Err(e) => out.push(e.message()),
        Ok(None) => out.push("`current` is missing".to_string()),
        Ok(Some(v)) if !root.version(&v).is_dir() => out.push(format!("`current` names {v}, which has no tree")),
        Ok(Some(_)) => {}
    }
    match root.pending() {
        Err(e) => out.push(e.message()),
        Ok(Some(p)) if !root.version(&p.version).is_dir() => out.push(format!("`next.json` names {}, which has no tree", p.version)),
        Ok(_) => {}
    }
    out.extend([root.previous().err(), root.ready().err(), root.failure().err()].into_iter().flatten().map(|e| e.message()));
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
