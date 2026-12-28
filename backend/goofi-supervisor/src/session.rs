//! One goofi session owns every process-scoped resource; its held `<id>.alive` lock is the ONE
//! aliveness answer. Everything ephemeral — the lock, the record, the scratch files — lives in
//! one machine-wide directory every sweep reads, so a boot under any `GOOFI_HOME` sees the same
//! answer and never sweeps a live session. Only a crash's workspace is kept, under recovery.

use std::fs::{self, File};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::layout;

/// The env var a spawned process reads to JOIN its parent's session rather than hold its own.
pub const ENV: &str = "GOOFI_SESSION";

/// One session as its record spells it.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Record {
    pub id: String,
    /// The HTTP base every route hangs off; empty until the server has bound.
    #[serde(default)]
    pub url: String,
    /// The binary of the process that holds the session: what a child of any tier puts on a
    /// shell's PATH as `goofi`, so that shell reaches THIS server.
    #[serde(default)]
    pub exe: String,
    /// The version whose runtime tree the session runs on: no other version's boot removes it.
    #[serde(default)]
    pub version: String,
}

/// Where every session's ephemeral directory lives: the temporary directory of the system on
/// unix and of the user on Windows. One place whatever `$TMPDIR` a process has, or a sweep would
/// take a session it cannot see for a dead one.
pub fn system_base() -> PathBuf {
    if cfg!(unix) {
        PathBuf::from("/tmp/goofi-system")
    } else {
        layout::user_home().join(r"AppData\Local\Temp\goofi-system")
    }
}

/// The ephemeral directory of session `id`.
pub fn system_dir(id: &str) -> PathBuf {
    system_base().join(id)
}

/// Where every live session's workspace lives, beside the sessions. What a crash leaves here is
/// moved to `layout::recovery` by the next boot, so it outlives a reboot.
pub fn workspaces_base() -> PathBuf {
    system_base().join(WORKSPACES)
}

const WORKSPACES: &str = "workspaces";

/// The workspace directory of session `id`.
pub fn workspace_dir(id: &str) -> PathBuf {
    workspaces_base().join(id)
}

/// `bytes` random bytes, hex: the one random source every id and nonce is minted from.
pub fn nonce_hex(bytes: usize) -> Result<String, String> {
    let mut nonce = vec![0u8; bytes];
    getrandom::fill(&mut nonce).map_err(|e| format!("the OS random source: {e}"))?;
    Ok(nonce.iter().map(|b| format!("{b:02x}")).collect())
}

/// A 64-bit random session id. Short on purpose: every shared-memory name carries it.
pub fn fresh_id() -> Result<String, String> {
    nonce_hex(8)
}

static ID: OnceLock<String> = OnceLock::new();

/// The session this process runs under — the first one held or joined — read-only, for what
/// a child is told and what a part file is named by.
pub fn id() -> Option<&'static str> {
    ID.get().map(String::as_str)
}

/// The session this process runs under, whether it holds it, joined it, or was merely spawned
/// into it: what every per-session registry a library keeps is keyed by.
pub fn current() -> Option<String> {
    id().map(str::to_string).or_else(|| std::env::var(ENV).ok().filter(|v| !v.is_empty()))
}

/// What names a part file written beside a cache entry: `s<session id>`, so the boot pass can
/// sweep a crash's leftover, and no bare content key reads as one. No session yet: `p<pid>`.
pub fn tag() -> String {
    id().map(|id| format!("s{id}")).unwrap_or_else(|| format!("p{}", std::process::id()))
}

/// Write `bytes` at `path` whole or not at all, in a folder made for it: a part beside it, named
/// by [`tag`] so no two processes share one, renamed in.
pub fn write_whole(path: &Path, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    let mut part = path.as_os_str().to_owned();
    part.push(format!(".{}.part", tag()));
    path.parent().map_or(Ok(()), fs::create_dir_all)?;
    fs::write(&part, bytes).and_then(|()| fs::rename(&part, path)).inspect_err(|_| drop(fs::remove_file(&part)))
}

/// How long a checkout keeps a build artifact that nothing used.
pub const STALE_AFTER: Duration = Duration::from_secs(30 * 86_400);

/// Date the cache entry at `entry` as used now, when it is this runtime's: [`sweep_runtime`]
/// keeps what was used. Every reader of a cache calls it for the entry that it reads.
pub fn used(entry: &Path) {
    if !entry.starts_with(layout::runtime().build()) {
        return;
    }
    if entry.is_dir() {
        // A directory's date moves with its entries.
        let mark = entry.join(".used");
        if File::create(&mark).is_ok() {
            let _ = fs::remove_file(mark);
        }
    } else if let Ok(file) = File::options().write(true).open(entry) {
        let _ = file.set_modified(SystemTime::now());
    }
}

/// Remove every entry of `dir` last touched before `before`. Answers entries and bytes removed.
fn sweep_entries(dir: &Path, before: SystemTime) -> (usize, u64) {
    let Ok(artifacts) = fs::read_dir(dir) else { return (0, 0) };
    let (mut entries, mut bytes) = (0, 0);
    for path in artifacts.flatten().map(|artifact| artifact.path()) {
        // Asked of the entry, not of the listing, which can hold an earlier date.
        if !fs::symlink_metadata(&path).and_then(|m| m.modified()).is_ok_and(|touched| touched < before) {
            continue;
        }
        let size = size_of(&path);
        // Moved aside first: a reader finds the entry whole or not at all.
        static ASIDE: AtomicUsize = AtomicUsize::new(0);
        let aside = dir.join(format!(".{}-{}", tag(), ASIDE.fetch_add(1, Ordering::Relaxed)));
        if fs::rename(&path, &aside).is_ok() {
            let _ = if aside.is_dir() { fs::remove_dir_all(&aside) } else { fs::remove_file(&aside) };
            entries += 1;
            bytes += size;
        }
    }
    (entries, bytes)
}

fn size_of(path: &Path) -> u64 {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => fs::read_dir(path).map(|d| d.flatten().map(|e| size_of(&e.path())).sum()).unwrap_or(0),
        Ok(m) => m.len(),
        Err(_) => 0,
    }
}

/// Remove every cache entry of the runtime, `<kind>/<entry>` in its build directory, that
/// nothing used since `before`. Cargo's target there has cargo's layout: [`sweep_target`].
pub fn sweep_caches(before: SystemTime) -> (usize, u64) {
    let Ok(kinds) = fs::read_dir(layout::runtime().build()) else { return (0, 0) };
    let kinds = kinds.flatten().filter(|kind| kind.file_name() != "target" && kind.path().is_dir());
    kinds.map(|kind| sweep_entries(&kind.path(), before)).fold((0, 0), |(n, b), (en, eb)| (n + en, b + eb))
}

/// Remove every artifact under `target/<profile>/{incremental,deps,build,.fingerprint}` that no
/// build has written since `before`. Cargo never removes a superseded one, so a hash that moved
/// on — a feature set, a profile, a dependency — leaves its whole output behind. Cargo does not
/// date what it uses either, so this takes an old one that is still current, and the next build
/// makes it again. A profile is a directory with cargo's `.cargo-lock`, which is held for the
/// sweep: a build that runs keeps its profile, and one that starts waits. Cargo holds no lock
/// while it runs the tests that it built. A distribution written into `target` is no profile.
/// Answers how many entries went, and their bytes.
pub fn sweep_target(target: &Path, before: SystemTime) -> (usize, u64) {
    let Ok(profiles) = fs::read_dir(target) else { return (0, 0) };
    let mut swept = (0, 0);
    for profile in profiles.flatten().map(|profile| profile.path()) {
        let Ok(lock) = File::options().read(true).write(true).open(profile.join(".cargo-lock")) else { continue };
        if lock.try_lock().is_err() {
            continue;
        }
        for kind in ["incremental", "deps", "build", ".fingerprint"] {
            let (entries, bytes) = sweep_entries(&profile.join(kind), before);
            swept = (swept.0 + entries, swept.1 + bytes);
        }
    }
    swept
}

/// The one sweep of what goofi leaves on disk, run by the program's start before it reads a
/// cache: however the run before it ended, a start cleans.
///
/// What a crash left goes: every part named by a dead session, and every other version's tree
/// that no live session runs on. Then, for a goofi alone (an entry can be another's still), what
/// nothing uses goes. A distribution keeps the cache entries that the last run used, those dated
/// since the mark of its start ([`booted`]), and no other: its caches do not grow. A
/// checkout, whose runtime other builds and the test runs share, keeps an entry for
/// [`STALE_AFTER`], and cargo's artifacts and the test scratch as long; this start's build of
/// the runtime library makes again what a node still links against. Answers how many unused
/// entries went, and their bytes.
pub fn sweep_runtime() -> (usize, u64) {
    let runtime = layout::runtime();
    sweep_dead_parts(&runtime.build(), &["target"], 5);
    let live = sessions();
    for entry in fs::read_dir(runtime.root()).into_iter().flatten().flatten().filter(|e| !live.iter().any(|s| e.file_name() == s.version.as_str())) {
        if entry.path().is_dir() && runtime.is_other_version(&entry.file_name()) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
    if live.iter().any(|other| Some(other.id.as_str()) != id()) {
        return (0, 0);
    }
    let now = SystemTime::now();
    if layout::dist().is_some() {
        let build = runtime.build();
        let last = fs::metadata(build.join(".run")).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
        let swept = sweep_caches(last);
        // The mark of this start: the file system's date, or this process's clock where that is
        // behind, so no entry that [`used`] dates from here on is before it. Written, not only
        // made: Windows keeps the date of a file that is made again empty.
        if let Ok(mut file) = fs::create_dir_all(&build).and_then(|()| File::create(build.join(".start"))) {
            let _ = io::Write::write_all(&mut file, b"start");
            if file.metadata().and_then(|m| m.modified()).is_ok_and(|dated| dated > now) {
                let _ = file.set_modified(now);
            }
        }
        return swept;
    }
    let (old, target) = (now - STALE_AFTER, layout::checkout().join("target"));
    let swept = [sweep_caches(old), sweep_target(&target, old), sweep_target(&runtime.build().join("target"), old), sweep_entries(&target.join("goofi-test"), old)];
    swept.iter().fold((0, 0), |(n, b), (en, eb)| (n + en, b + eb))
}

/// This start read its caches: the mark of its start is the last run's from here on. A start
/// that ends before this leaves the mark of the run before it.
pub fn booted() {
    let build = layout::runtime().build();
    let _ = fs::rename(build.join(".start"), build.join(".run"));
}

fn sweep_dead_parts(dir: &Path, skip: &[&str], depth: usize) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(id) = session_id_in(&name) {
            if !alive(id) {
                remove_tree(&path);
            }
            continue;
        }
        if depth > 0 && path.is_dir() && !skip.contains(&name.as_str()) {
            sweep_dead_parts(&path, skip, depth - 1);
        }
    }
}

/// The session id a part name carries: one `.`- or `-`-separated segment spelled as [`tag`].
fn session_id_in(name: &str) -> Option<&str> {
    name.split(['.', '-'])
        .filter_map(|s| s.strip_prefix('s'))
        .find(|id| is_id(id))
}

/// Whether `s` has the shape of a session id.
fn is_id(s: &str) -> bool {
    s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The session this process runs under: HELD — its `<id>.alive` lock is the one aliveness
/// answer — or JOINED, a parent's. Releasing a held one is idempotent and runs on drop.
pub struct Session {
    id: String,
    lock: Option<File>,
}

/// Serialize session publication and cleanup so a sweep cannot unlink a lock before it is taken.
fn lock_catalog() -> io::Result<File> {
    fs::create_dir_all(system_base())?;
    let file = File::options().read(true).write(true).create(true).truncate(false)
        .open(system_base().join("catalog.lock"))?;
    file.lock()?;
    Ok(file)
}

impl Session {
    /// Hold a fresh session. The lock is a sibling `<id>.alive` taken BEFORE the directory
    /// exists, so no sweep ever sees a directory that is neither locked nor dead.
    pub fn hold() -> Result<Session, String> {
        let id = fresh_id()?;
        let at = |what: &'static str| move |e: io::Error| format!("{what}: {e}");
        let _catalog = lock_catalog().map_err(at("lock the session catalog"))?;
        let lock = File::create(alive_path(&id)).map_err(at("create the lock"))?;
        lock.lock().map_err(at("take the lock"))?;
        let dir = system_dir(&id);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).map_err(at("create the directory"))?;
        write_record(&id, "").map_err(at("write the record"))?;
        let _ = ID.set(id.clone());
        Ok(Session { id, lock: Some(lock) })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// Record where this session serves. Written beside the record and renamed in, so a reader
    /// sees a whole file or none.
    pub fn record_url(&self, url: &str) {
        let _ = write_record(&self.id, url);
    }

    /// Release what a held session owns: the lock first, so no reader sees it alive while its
    /// resources go; then its directory, its shared memory, and an empty workspace parent.
    pub fn release(&mut self) {
        let Some(lock) = self.lock.take() else { return };
        drop(lock);
        let _ = fs::remove_file(alive_path(&self.id));
        remove_tree(&system_dir(&self.id));
        sweep_shared_memory(|owner| owner == self.id);
        // A non-empty workspace is somebody's work: `remove_dir` refuses it.
        let _ = fs::remove_dir(workspace_dir(&self.id));
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.release();
    }
}

fn write_record(id: &str, url: &str) -> io::Result<()> {
    let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    write_whole(&system_dir(id).join("session.json"), serde_json::to_vec_pretty(&Record { id: id.into(), url: url.into(), exe, version: layout::VERSION.into() })?)
}

/// The lock file of session `id`, beside its directory.
fn alive_path(id: &str) -> PathBuf {
    system_base().join(format!("{id}.alive"))
}

/// Whether session `id` is alive: its lock is held by a living process. A missing lock file is
/// a dead session; a lock this process can take is nobody's.
pub fn alive(id: &str) -> bool {
    let Ok(file) = File::options().read(true).write(true).open(alive_path(id)) else {
        return false;
    };
    match file.try_lock() {
        Ok(()) => false,
        Err(std::fs::TryLockError::WouldBlock) => true,
        // An error that is not the lock being held proves nothing; the record stays.
        Err(std::fs::TryLockError::Error(_)) => true,
    }
}

/// Every alive session on the machine, its record read. A directory whose lock nobody holds is
/// dead and is left alone here: [`sweep_dead`] removes it.
pub fn sessions() -> Vec<Record> {
    let Ok(entries) = fs::read_dir(system_base()) else { return Vec::new() };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let dir = entry.path();
        let id = entry.file_name().to_string_lossy().into_owned();
        if !dir.is_dir() || !alive(&id) {
            continue;
        }
        let parsed = fs::read(dir.join("session.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Record>(&b).ok());
        if let Some(s) = parsed {
            out.push(s);
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// What a sweep removed: directories of dead sessions, and shared-memory segments they left.
#[derive(Clone, Copy, Debug, Default)]
pub struct Swept {
    pub directories: usize,
    pub segments: usize,
}

/// The boot pass: every entry under the session base no lock holds (a dead session's directory,
/// its lock file, a stray) and every segment of a dead session. Workspaces are the manager's.
pub fn sweep_dead() -> Swept {
    let mut swept = Swept::default();
    let Ok(_catalog) = lock_catalog() else { return swept };
    for entry in fs::read_dir(system_base()).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == "catalog.lock" || name == WORKSPACES {
            continue;
        }
        if !alive(name.strip_suffix(".alive").unwrap_or(&name)) {
            let path = entry.path();
            swept.directories += usize::from(path.is_dir());
            remove_tree(&path);
        }
    }
    let mut known = std::collections::HashMap::new();
    swept.segments = sweep_shared_memory(|id| !*known.entry(id.to_string()).or_insert_with(|| alive(id)));
    swept
}

/// The prefix every shared-memory segment of a session carries — an exchange's mailboxes — so a
/// crash's leftovers are a session's to sweep. Short, for macOS's 31-character segment names.
pub fn shm_prefix(id: &str) -> String {
    format!("g{id}_")
}

/// The session id a segment name carries, when the name is one of ours.
fn shm_owner(name: &str) -> Option<&str> {
    let id = name.strip_prefix('g')?.split_once('_')?.0;
    is_id(id).then_some(id)
}

/// Remove every segment of ours whose owning session `dead` says so of. Linux lists POSIX shared
/// memory in `/dev/shm`; macOS cannot list its namespace, and a Windows section goes with its last
/// handle, so neither has anything to sweep.
fn sweep_shared_memory(mut dead: impl FnMut(&str) -> bool) -> usize {
    let Ok(entries) = fs::read_dir("/dev/shm") else { return 0 };
    let mut swept = 0;
    for entry in entries.flatten() {
        let name = entry.file_name();
        if shm_owner(&name.to_string_lossy()).is_some_and(&mut dead) && fs::remove_file(entry.path()).is_ok() {
            swept += 1;
        }
    }
    swept
}

/// Remove a tree a session owns.
pub fn remove_tree(path: &Path) {
    let _ = if path.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) };
}
