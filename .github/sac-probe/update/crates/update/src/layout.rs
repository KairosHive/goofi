//! The install root: its paths, its pointers, its lock and its session records.

use std::fs::{self, File, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::{fault, os};

/// Env var that names the install root; unset, it is found from the running program's path.
pub const ROOT_ENV: &str = "GOOFI_INSTALL_ROOT";

/// Why an update step did not happen. `kind` is stable, for programs; `message` is for the user.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Refusal {
    pub kind: String,
    pub message: String,
}

impl Refusal {
    pub fn new(kind: &str, message: impl Into<String>) -> Refusal {
        Refusal { kind: kind.into(), message: message.into() }
    }

    /// An I/O failure while doing `what`: a full disk and a root that cannot be written are named
    /// as such, because the user can act on them.
    pub fn io(what: impl std::fmt::Display) -> impl Fn(io::Error) -> Refusal {
        move |e| {
            let kind = match e.kind() {
                io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => "no_space",
                io::ErrorKind::ReadOnlyFilesystem | io::ErrorKind::PermissionDenied => "not_writable",
                _ => "io",
            };
            Refusal::new(kind, format!("{what}: {e}"))
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.message, self.kind)
    }
}

/// Why a record of the install root cannot be used. An absent record is not this: it is an
/// answer. Nothing is decided from a record that is unreadable.
#[derive(Debug)]
pub struct Unreadable {
    /// The record, as the root names it: `current`, `next.json`.
    pub file: String,
    pub path: PathBuf,
    pub cause: Cause,
}

#[derive(Debug)]
pub enum Cause {
    /// The system refused the read. The file can be whole: its content is not known.
    Refused(io::Error),
    /// The file was read and does not hold what goofi writes there. goofi writes a record whole
    /// (a part beside it, renamed in), so another program did this.
    Damaged(String),
}

impl Unreadable {
    pub fn damaged(&self) -> bool {
        matches!(self.cause, Cause::Damaged(_))
    }

    /// The sentence for the user: the file, the cause, and the standard action that repairs it.
    pub fn message(&self) -> String {
        let path = self.path.display();
        match &self.cause {
            Cause::Refused(e) => format!("goofi cannot read its record {path}: {e}. Nothing was changed. Start goofi again when the file can be read"),
            // The installer is the one that names the installed version and its receipt.
            Cause::Damaged(why) if self.file == "current" || self.file == "install.json" => format!("the record {path} is damaged ({why}). Nothing was changed. Install goofi again to repair it; your files in ~/.goofi stay"),
            Cause::Damaged(why) if self.file.starts_with("run") => format!("the record {path} of a goofi that runs is damaged ({why}). Nothing was changed. Close goofi and start it again"),
            Cause::Damaged(why) => format!("the record {path} is damaged ({why}). Nothing was changed. Run `goofi update cancel` to remove it"),
        }
    }
}

impl std::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

impl From<Unreadable> for Refusal {
    fn from(e: Unreadable) -> Refusal {
        Refusal::new(if e.damaged() { "damaged" } else { "unreadable" }, e.message())
    }
}

/// A record: there with its value, or absent, or unreadable.
pub type Record<T> = Result<Option<T>, Unreadable>;

/// The version to try at the next serve start.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pending {
    pub version: String,
    /// The version that was current when this one was staged: the way back.
    pub from: String,
    /// A launcher began the trial of this version, and no launcher wrote how that trial ended.
    /// While the launcher of the trial lives it holds the update lock. With this set, no ready
    /// mark and the lock free, one thing is known: the trial ended and nothing lived to say how.
    /// goofi does not try such a version again by itself and does not remove it: the user says
    /// which (`update retry`, `update cancel`).
    pub begun: bool,
}

impl Pending {
    /// The question for the user when the trial ended with no record of its end.
    pub fn question(&self) -> String {
        format!("The update to version {} did not finish its first start. goofi runs version {}. Try the update again, or discard it", self.version, self.from)
    }
}

/// Who installed goofi and owns its files. Written once by the installer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Receipt {
    /// `self` when goofi applies its own updates; else the package manager's name.
    #[serde(default = "Receipt::own")]
    pub manager: String,
    #[serde(default = "Receipt::stable")]
    pub channel: String,
    /// Where the signed manifest of this channel and platform is published. With no receipt: the
    /// URL that the release build compiled in (`GOOFI_MANIFEST_URL`).
    #[serde(default)]
    pub manifest_url: String,
    /// The command a user of a package manager runs to update: shown, never run.
    #[serde(default)]
    pub upgrade_command: String,
    /// Windows: the name of the uninstall key under HKCU, whose `DisplayVersion` an update
    /// writes so that the Apps list and winget see the installed version.
    #[serde(default)]
    pub arp_key: String,
}

impl Receipt {
    fn own() -> String {
        "self".into()
    }

    fn stable() -> String {
        "stable".into()
    }
}

impl Default for Receipt {
    fn default() -> Receipt {
        Receipt { manager: Receipt::own(), channel: Receipt::stable(), manifest_url: option_env!("GOOFI_MANIFEST_URL").unwrap_or_default().into(), upgrade_command: String::new(), arp_key: String::new() }
    }
}

/// What went wrong with a version on trial.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    /// It did not come up: its tree is removed, and `check` does not offer that version again.
    Abandoned,
    /// It serves, and goofi could not write that it is current. Nothing is removed; every holder
    /// of the lock tries the write again.
    Commit,
    /// The user cancelled it before it reported ready: its tree is removed. `check` offers that
    /// version again.
    Cancelled,
}

/// The last failure of an update. The button shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Failure {
    pub version: String,
    pub kind: FailureKind,
    pub reason: String,
    pub at: u64,
}

impl Failure {
    /// The sentence for the user.
    pub fn message(&self) -> String {
        let Failure { version, reason, .. } = self;
        match self.kind {
            FailureKind::Abandoned => format!("Version {version} did not start: {reason}. goofi went back to the version before it"),
            FailureKind::Commit => format!("Version {version} runs, but goofi could not write that it is the current version: {reason}. goofi tries again at its next start"),
            FailureKind::Cancelled => format!("The update to version {version} was cancelled: {reason}. goofi stays on the version before it; check for updates to try it again"),
        }
    }
}

/// One running session, as its record spells it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionRecord {
    pub pid: u32,
    pub version: String,
    pub port: u16,
}

/// A held session: its lock is the aliveness answer, as in `goofi_supervisor::session`.
pub struct Session {
    alive: PathBuf,
    record: PathBuf,
    _lock: File,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.record);
        let _ = fs::remove_file(&self.alive);
    }
}

/// The held update lock. Dropping it releases it; the OS releases it when the holder dies.
pub struct Lock(#[allow(dead_code)] Option<File>);

#[derive(Debug, Clone)]
pub struct Root(PathBuf);

impl Root {
    pub fn at(dir: impl Into<PathBuf>) -> Root {
        Root(dir.into())
    }

    /// The root this program belongs to: `$GOOFI_INSTALL_ROOT`, else the launcher's directory,
    /// else (for a version started by hand) two levels above `versions/<v>/<program>`. A
    /// launcher that a package manager placed alone (uv's bin folder) has none of these: its
    /// root is the user's root of the system, the same as the other doors'.
    pub fn discover() -> io::Result<Root> {
        if let Some(dir) = std::env::var_os(ROOT_ENV).filter(|v| !v.is_empty()) {
            return Ok(Root(PathBuf::from(dir)));
        }
        // `~/.local/bin/goofi` is a link to the launcher: the root is where the launcher is.
        let exe = os::program()?;
        let here = exe.parent().unwrap_or(Path::new(".")).to_path_buf();
        if here.join("versions").is_dir() {
            return Ok(Root(here));
        }
        match here.parent().and_then(Path::parent) {
            Some(up) if up.join("versions").is_dir() => Ok(Root(up.to_path_buf())),
            // install.sh writes the receipt beside the launcher before the first install.
            _ if here.join("install.json").is_file() => Ok(Root(here)),
            _ => Ok(Root(os::home_root().unwrap_or(here))),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.0
    }

    pub fn versions(&self) -> PathBuf {
        self.0.join("versions")
    }

    pub fn version(&self, version: &str) -> PathBuf {
        self.versions().join(version)
    }

    pub fn components(&self) -> PathBuf {
        self.0.join("components")
    }

    pub fn component(&self, name: &str, version: &str) -> PathBuf {
        self.components().join(format!("{name}-{version}"))
    }

    pub fn staging(&self) -> PathBuf {
        self.0.join("staging")
    }

    pub fn run(&self) -> PathBuf {
        self.0.join("run")
    }

    /// The bytes of the record `name`. Only "no such file" is an absent record: every other
    /// answer of the system is a read that it refused.
    fn bytes(&self, name: &str) -> Record<Vec<u8>> {
        let path = self.0.join(name);
        match os::read(&path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            // The defect: a record that cannot be read is taken for an absent one.
            Err(_) if fault::broken("absent-unreadable") => Ok(None),
            Err(e) => Err(Unreadable { file: name.into(), path, cause: Cause::Refused(e) }),
        }
    }

    fn damaged<T>(&self, name: &str, why: String) -> Record<T> {
        if fault::broken("absent-unreadable") {
            return Ok(None);
        }
        Err(Unreadable { file: name.into(), path: self.0.join(name), cause: Cause::Damaged(why) })
    }

    /// A record of one line that names a version.
    fn line(&self, name: &str) -> Record<String> {
        let Some(bytes) = self.bytes(name)? else { return Ok(None) };
        let text = String::from_utf8_lossy(&bytes);
        let text = text.trim();
        match semver::Version::parse(text) {
            Ok(_) => Ok(Some(text.to_string())),
            Err(_) if text.is_empty() => self.damaged(name, "it is empty".into()),
            Err(_) => self.damaged(name, format!("it names no version: `{}`", text.chars().take(40).collect::<String>().escape_default())),
        }
    }

    fn json<T: for<'de> Deserialize<'de>>(&self, name: &str) -> Record<T> {
        let Some(bytes) = self.bytes(name)? else { return Ok(None) };
        match serde_json::from_slice(&bytes) {
            Ok(value) => Ok(Some(value)),
            Err(e) => self.damaged(name, e.to_string()),
        }
    }

    /// The version that last reported ready.
    pub fn current(&self) -> Record<String> {
        self.line("current")
    }

    pub fn previous(&self) -> Record<String> {
        self.line("previous")
    }

    pub fn pending(&self) -> Record<Pending> {
        self.json("next.json")
    }

    /// The receipt of the installer. An install with no receipt updates itself and names no
    /// server.
    pub fn receipt(&self) -> Result<Receipt, Unreadable> {
        Ok(self.json("install.json")?.unwrap_or_default())
    }

    /// The version on trial that reported that it serves.
    pub fn ready(&self) -> Record<String> {
        if let Some(mark) = fault::private_ready(self) {
            return Ok(fs::read_to_string(mark).ok().map(|text| text.trim().to_string()));
        }
        self.line("ready")
    }

    pub fn failure(&self) -> Record<Failure> {
        self.json("update-error.json")
    }

    /// The records of the update that hold no value goofi wrote, each with why. `cancel`
    /// removes them.
    pub fn damaged_records(&self) -> Vec<Unreadable> {
        let checks = [self.pending().err(), self.ready().err(), self.previous().err(), self.failure().err()];
        checks.into_iter().flatten().filter(Unreadable::damaged).collect()
    }

    /// Remove the record `name` of the update, whatever it holds.
    pub fn remove_record(&self, name: &str) -> io::Result<()> {
        remove_if_present(&self.0.join(name))
    }

    pub fn set_current(&self, version: &str) -> io::Result<()> {
        write_whole(&self.0.join("current"), format!("{version}\n").as_bytes())
    }

    pub fn set_previous(&self, version: &str) -> io::Result<()> {
        write_whole(&self.0.join("previous"), format!("{version}\n").as_bytes())
    }

    pub fn set_pending(&self, pending: &Pending) -> io::Result<()> {
        write_whole(&self.0.join("next.json"), &serde_json::to_vec_pretty(pending)?)
    }

    pub fn clear_pending(&self) -> io::Result<()> {
        remove_if_present(&self.0.join("next.json"))
    }

    pub fn set_ready(&self, version: &str) -> io::Result<()> {
        if let Some(mark) = fault::private_ready(self) {
            return fs::write(mark, version);
        }
        write_whole(&self.0.join("ready"), format!("{version}\n").as_bytes())
    }

    pub fn clear_ready(&self) -> io::Result<()> {
        remove_if_present(&self.0.join("ready"))
    }

    pub fn set_failure(&self, version: &str, kind: FailureKind, reason: &str) -> io::Result<()> {
        let failure = Failure { version: version.into(), kind, reason: reason.into(), at: now() };
        write_whole(&self.0.join("update-error.json"), &serde_json::to_vec_pretty(&failure)?)
    }

    pub fn clear_failure(&self) -> io::Result<()> {
        remove_if_present(&self.0.join("update-error.json"))
    }

    /// Take the update lock, or say that another process holds it. Never waits.
    pub fn try_lock(&self) -> Result<Lock, Refusal> {
        if fault::broken("nolock") {
            return Ok(Lock(None));
        }
        let path = self.0.join("update.lock");
        let file = File::options().read(true).write(true).create(true).truncate(false).open(&path)
            .map_err(Refusal::io(format!("goofi cannot write to its install folder {}", self.0.display())))?;
        match file.try_lock() {
            Ok(()) => Ok(Lock(Some(file))),
            Err(TryLockError::WouldBlock) => Err(Refusal::new("busy", "another goofi process is installing an update; try again when it is done")),
            Err(TryLockError::Error(e)) => Err(Refusal::io("lock the install folder")(e)),
        }
    }

    /// Record this process as a running session of `version`, for as long as the result lives.
    pub fn hold_session(&self, version: &str, port: u16) -> io::Result<Session> {
        fault::fail_point("write-session")?;
        fs::create_dir_all(self.run())?;
        let pid = std::process::id();
        let alive = self.run().join(format!("{pid}.alive"));
        let record = self.run().join(format!("{pid}.json"));
        let lock = File::create(&alive)?;
        lock.lock()?;
        write_whole(&record, &serde_json::to_vec(&SessionRecord { pid, version: version.into(), port })?)?;
        Ok(Session { alive, record, _lock: lock })
    }

    /// Every running session. A record whose lock nobody holds is a dead session's and is
    /// removed. A held lock with no record is a session that starts or ends. A held lock whose
    /// record cannot be read is a running session of a version that is not known.
    pub fn sessions(&self) -> Result<Vec<SessionRecord>, Unreadable> {
        let mut out = Vec::new();
        for entry in fs::read_dir(self.run()).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "alive") {
                continue;
            }
            let record = path.with_extension("json");
            let dead = File::options().read(true).write(true).open(&path).is_ok_and(|f| f.try_lock().is_ok());
            if dead {
                let _ = fs::remove_file(&path);
                let _ = fs::remove_file(&record);
            } else if let Some(r) = self.json(&format!("run/{}", record.file_name().unwrap_or_default().to_string_lossy()))? {
                out.push(r);
            }
        }
        Ok(out)
    }

    /// One line to the update log. A root that cannot be written has no log.
    pub fn log(&self, line: &str) {
        let dir = self.0.join("log");
        if fs::create_dir_all(&dir).is_ok() {
            if let Ok(mut f) = File::options().append(true).create(true).open(dir.join("update.log")) {
                let _ = writeln!(f, "{} pid={} {line}", now(), std::process::id());
            }
        }
    }
}

/// The name of a program file on this platform.
pub fn exe(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Remove the record at `path`. The removal is not flushed: after a power loss the record can be
/// back. Every step that removes a record can be done again, and the steps before it are on the
/// disk, so a record that comes back is a state that a kill at that step also leaves.
fn remove_if_present(path: &Path) -> io::Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    fault::fail_point(&format!("remove-{name}"))?;
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        Err(_) => Ok(()),
        Ok(()) => {
            fault::trace(&format!("remove {name}"));
            Ok(())
        }
    }
}

/// Write `bytes` at `path` whole or not at all, and on the disk when this returns: a part beside
/// it, flushed, then renamed in by [`place`]. A reader sees the old content or the new one, and
/// so does a start after a power loss.
pub fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if fault::broken("inplace") {
        // The defect: truncate, then write. A death between the two leaves an empty pointer.
        let mut file = File::create(path)?;
        fault::kill_point(&format!("truncated-{name}"));
        fault::kill_point(&format!("part-{name}"));
        return file.write_all(bytes);
    }
    let mut part = path.as_os_str().to_owned();
    part.push(format!(".{}.part", std::process::id()));
    let part = PathBuf::from(part);
    let done = (|| {
        fault::fail_point(&format!("write-{name}"))?;
        let mut file = File::create(&part)?;
        file.write_all(bytes)?;
        flush(&file, &name)?;
        fault::kill_point(&format!("part-{name}"));
        place(&part, path)
    })();
    if done.is_err() {
        let _ = fs::remove_file(&part);
    }
    done
}

/// Put the content of `file` on the disk: the one flush of the update path. On macOS this is
/// `F_FULLFSYNC` (the standard library asks for it), on Linux `fsync`, on Windows
/// `FlushFileBuffers`.
pub fn flush(file: &File, name: &str) -> io::Result<()> {
    // The defect `no-sync`: nothing is flushed. It measures what the flushes cost.
    if !fault::broken("no-sync") {
        file.sync_all()?;
        fault::trace(&format!("flush {name}"));
    }
    Ok(())
}

/// Give a file or a tree that is whole and flushed its live name, in place of what has that
/// name: the one durable rename of the update path. When this returns, the name is on the disk.
/// What is guaranteed is what the system documents for `fsync` of the directory (Unix) and for a
/// move that is written through (Windows); a drive that reports a flush that it did not do
/// breaks it.
pub fn place(from: &Path, to: &Path) -> io::Result<()> {
    // The defect `lazy-rename`: the name is not written through. On Windows this is the rename
    // before round 12.
    let durable = !fault::broken("lazy-rename") && !fault::broken("no-sync");
    os::rename(from, to, durable)?;
    if durable {
        fault::trace(&format!("durable {}", to.file_name().unwrap_or_default().to_string_lossy()));
    }
    Ok(())
}

/// Move a file or a tree away from its live name, to be deleted. Not flushed: after a power loss
/// it is under its old name, whole, or under the new one.
pub fn move_away(from: &Path, to: &Path) -> io::Result<()> {
    os::rename(from, to, false)
}

/// Put the entries of `dir` on the disk, where the system has a call for that.
pub fn sync_dir(dir: &Path) -> io::Result<()> {
    if fault::broken("no-sync") {
        return Ok(());
    }
    os::sync_dir(dir)
}
