//! The install root: its paths, its pointers, its lock and its session records.

use std::fs::{self, File, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::fault;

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

/// The version to try at the next serve start.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pending {
    pub version: String,
    /// The version that was current when this one was staged: the way back.
    pub from: String,
}

/// Who installed goofi and owns its files. Written once by the installer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Receipt {
    /// `self` when goofi applies its own updates; else the package manager's name.
    #[serde(default = "Receipt::own")]
    pub manager: String,
    #[serde(default = "Receipt::stable")]
    pub channel: String,
    /// Where the signed manifest of this channel and platform is published.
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
        Receipt { manager: Receipt::own(), channel: Receipt::stable(), manifest_url: String::new(), upgrade_command: String::new(), arp_key: String::new() }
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
    /// else (for a version started by hand) two levels above `versions/<v>/<program>`.
    pub fn discover() -> io::Result<Root> {
        if let Some(dir) = std::env::var_os(ROOT_ENV).filter(|v| !v.is_empty()) {
            return Ok(Root(PathBuf::from(dir)));
        }
        let exe = std::env::current_exe()?;
        // `~/.local/bin/goofi` is a link to the launcher: the root is where the launcher is.
        #[cfg(unix)]
        let exe = fs::canonicalize(&exe).unwrap_or(exe);
        let here = exe.parent().unwrap_or(Path::new(".")).to_path_buf();
        if here.join("versions").is_dir() {
            return Ok(Root(here));
        }
        match here.parent().and_then(Path::parent) {
            Some(up) if up.join("versions").is_dir() => Ok(Root(up.to_path_buf())),
            _ => Ok(Root(here)),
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

    fn line(&self, name: &str) -> Option<String> {
        let text = fs::read_to_string(self.0.join(name)).ok()?;
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_string())
    }

    fn json<T: for<'de> Deserialize<'de>>(&self, name: &str) -> Option<T> {
        serde_json::from_slice(&fs::read(self.0.join(name)).ok()?).ok()
    }

    /// The version that last reported ready.
    pub fn current(&self) -> Option<String> {
        self.line("current")
    }

    pub fn previous(&self) -> Option<String> {
        self.line("previous")
    }

    pub fn pending(&self) -> Option<Pending> {
        self.json("next.json")
    }

    pub fn receipt(&self) -> Receipt {
        self.json("install.json").unwrap_or_default()
    }

    /// The version on trial that reported that it serves.
    pub fn ready(&self) -> Option<String> {
        if let Some(mark) = fault::private_ready(self) {
            return fs::read_to_string(mark).ok().map(|text| text.trim().to_string());
        }
        self.line("ready")
    }

    pub fn failure(&self) -> Option<Failure> {
        self.json("update-error.json")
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
        fs::create_dir_all(self.run())?;
        let pid = std::process::id();
        let alive = self.run().join(format!("{pid}.alive"));
        let record = self.run().join(format!("{pid}.json"));
        let lock = File::create(&alive)?;
        lock.lock()?;
        write_whole(&record, &serde_json::to_vec(&SessionRecord { pid, version: version.into(), port })?)?;
        Ok(Session { alive, record, _lock: lock })
    }

    /// Every running session. A record whose lock nobody holds is a dead session's and is removed.
    pub fn sessions(&self) -> Vec<SessionRecord> {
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
            } else if let Some(r) = fs::read(&record).ok().and_then(|b| serde_json::from_slice(&b).ok()) {
                out.push(r);
            }
        }
        out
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

fn remove_if_present(path: &Path) -> io::Result<()> {
    fault::fail_point(&format!("remove-{}", path.file_name().unwrap_or_default().to_string_lossy()))?;
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Write `bytes` at `path` whole or not at all: a part beside it, flushed to the disk, renamed
/// in, and the directory entry flushed. A reader sees the old content or the new one.
pub fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if fault::broken("inplace") {
        // The defect: truncate, then write. A death between the two leaves an empty pointer.
        let mut file = File::create(path)?;
        fault::kill_point(&format!("truncated-{}", path.file_name().unwrap_or_default().to_string_lossy()));
        return file.write_all(bytes);
    }
    let mut part = path.as_os_str().to_owned();
    part.push(format!(".{}.part", std::process::id()));
    let part = PathBuf::from(part);
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let done = (|| {
        fault::fail_point(&format!("write-{name}"))?;
        let mut file = File::create(&part)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fault::kill_point(&format!("part-{name}"));
        rename(&part, path)?;
        sync_dir(path.parent().unwrap_or(Path::new(".")))
    })();
    if done.is_err() {
        let _ = fs::remove_file(&part);
    }
    done
}

/// Rename, with patience on Windows: a scanner that holds a new file open makes a rename fail
/// with "access denied" or "sharing violation" for a short time.
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let mut tries = 0;
    loop {
        match fs::rename(from, to) {
            Err(e) if cfg!(windows) && tries < 100 && matches!(e.raw_os_error(), Some(5 | 32 | 33)) => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(100));
            }
            other => return other,
        }
    }
}

/// Flush a directory's entries to the disk. Windows has no such call for a directory.
pub fn sync_dir(dir: &Path) -> io::Result<()> {
    if cfg!(unix) {
        File::open(dir)?.sync_all()?;
    }
    Ok(())
}

/// The free bytes of the file system that holds `dir`, where the platform says.
pub fn free_space(dir: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
        let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(path.as_ptr(), &mut stat) } != 0 {
            return None;
        }
        Some(stat.f_bavail as u64 * stat.f_frsize as u64)
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetDiskFreeSpaceExW(dir: *const u16, available: *mut u64, total: *mut u64, free: *mut u64) -> i32;
        }
        let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut available = 0u64;
        let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut available, std::ptr::null_mut(), std::ptr::null_mut()) };
        (ok != 0).then_some(available)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = dir;
        None
    }
}
