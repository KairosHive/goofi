//! From a checked archive to a tree in its place: unpack beside the root's live directories,
//! put every file on the disk, check every file, then rename the whole directory in.

use std::fs::{self, File};
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::layout::{place, sync_dir, Refusal, Root};
use crate::manifest::{verify_tree, Artifact, Kind};
use crate::{fault, os};

/// The threads that give the files of a tree to the drive. On Linux the flushes of files that
/// are flushed at the same time share the writes of the file system's journal: with 20000 files
/// eight threads took a third of the time of one. On macOS and Windows the number of threads
/// changed nothing that the measurement shows.
const FLUSHERS: usize = 8;

/// Unpack a `.tar.gz` into `dest`. Only files and directories are taken, and none that would
/// land outside `dest`. When this answers, every file and every directory is on the disk.
pub fn unpack(archive: &Path, dest: &Path) -> Result<(), Refusal> {
    let bad = |why: String| Refusal::new("tree", format!("{}: {why}", archive.display()));
    fs::create_dir_all(dest).map_err(Refusal::io(format!("create {}", dest.display())))?;
    let file = File::open(archive).map_err(Refusal::io("open the download"))?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(BufReader::new(file)));
    let mut files = Vec::new();
    fault::trace("unpack-begin");
    for entry in tar.entries().map_err(|e| bad(e.to_string()))? {
        let mut entry = entry.map_err(|e| bad(e.to_string()))?;
        let kind = entry.header().entry_type();
        let path = entry.path().map_err(|e| bad(e.to_string()))?.into_owned();
        if !(kind.is_file() || kind.is_dir()) {
            return Err(bad(format!("{} is neither a file nor a directory", path.display())));
        }
        let landed = entry.unpack_in(dest).map_err(Refusal::io(format!("unpack {}", path.display())))?;
        if !landed {
            return Err(bad(format!("{} would land outside the tree", path.display())));
        }
        if kind.is_file() {
            let file = dest.join(&path);
            if fault::broken("flush-each") && !fault::broken("no-sync") {
                // The form of round 12: the whole flush of each file, after its write.
                os::sync_file(&file).map_err(Refusal::io(format!("flush {}", path.display())))?;
                fault::trace(&format!("flush-file {}", name(&file)));
            }
            files.push(file);
            if files.len() == 2 {
                fault::kill_point("unpack-mid");
            }
            fault::slow_point("unpack");
        }
    }
    fault::trace("unpacked");
    persist(dest, files).map_err(Refusal::io(format!("flush {}", dest.display())))?;
    fault::trace("flushed");
    Ok(())
}

fn name(path: &Path) -> std::borrow::Cow<'_, str> {
    path.file_name().unwrap_or_default().to_string_lossy()
}

/// Every directory under `dir`, and `dir`.
fn directories(dir: &Path, all: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            directories(&entry.path(), all)?;
        }
    }
    all.push(dir.to_path_buf());
    Ok(())
}

/// Put the tree at `dest` on the disk: `files`, which are all its files, and every directory.
/// Each is given to the drive ([`os::write_out`]) by one of [`FLUSHERS`] threads; then one whole
/// flush ([`os::sync_file`]) empties the cache of the drive. When this answers, a power loss
/// leaves the tree as it is now.
fn persist(dest: &Path, files: Vec<PathBuf>) -> io::Result<()> {
    if fault::broken("no-sync") {
        return Ok(());
    }
    if fault::broken("flush-each") {
        let mut all = Vec::new();
        directories(dest, &mut all)?;
        return all.iter().try_for_each(|dir| sync_dir(dir));
    }
    let last = files.last().cloned();
    let count = files.len();
    let mut all = files;
    directories(dest, &mut all)?;
    // The measurements of the report: the whole flush for each file, and other numbers of threads.
    let whole = fault::broken("flush-full");
    let threads = [1, 32].into_iter().find(|n| fault::broken(&format!("pool-{n}"))).unwrap_or(FLUSHERS);
    let (next, failed) = (AtomicUsize::new(0), Mutex::new(None));
    std::thread::scope(|scope| {
        for _ in 0..threads.min(all.len()) {
            scope.spawn(|| loop {
                let n = next.fetch_add(1, Ordering::Relaxed);
                let Some(path) = all.get(n) else { break };
                let done = match (n < count, whole) {
                    (true, false) => os::write_out(path),
                    (true, true) => os::sync_file(path),
                    (false, false) => os::write_out_dir(path),
                    (false, true) => os::sync_dir(path),
                };
                match done {
                    Ok(()) if n < count => fault::trace(&format!("{} {}", if whole { "flush-file" } else { "write-out" }, name(path))),
                    Ok(()) => {}
                    Err(e) => {
                        // The other threads stop at their next file.
                        next.store(all.len(), Ordering::Relaxed);
                        *failed.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(e);
                        break;
                    }
                }
            });
        }
    });
    if let Some(e) = failed.into_inner().unwrap_or_else(|poisoned| poisoned.into_inner()) {
        return Err(e);
    }
    if fault::broken("no-barrier") {
        // The defect: the drive holds the tree in its cache when the tree gets its name.
        return Ok(());
    }
    match last {
        Some(file) => os::sync_file(&file)?,
        None => os::sync_dir(dest)?,
    }
    fault::trace("flush-tree");
    Ok(())
}

/// Put `artifact` in its place from `archive`, which was already checked against the manifest.
/// A tree that is in place and whole is left alone, so a component that did not change costs
/// nothing.
pub fn stage(root: &Root, artifact: &Artifact, archive: &Path) -> Result<(), Refusal> {
    let home = artifact.home(root);
    let whole = |dir: &Path| verify_tree(dir, &artifact.name, &artifact.version);
    if home.is_dir() {
        if fault::broken("inplace") {
            // The defect: whatever is there is taken for a whole tree.
            return Ok(());
        }
        match (whole(&home), artifact.kind) {
            (Ok(_), _) => return Ok(()),
            // A version tree that is not the running one can be made again.
            (Err(_), Kind::Version) => fs::remove_dir_all(&home).map_err(Refusal::io(format!("remove the damaged {}", home.display())))?,
            // A component may be in use by the running version: never replaced under it.
            (Err(e), Kind::Component) => return Err(Refusal::new("tree", format!("{}; run the goofi installer to repair it", e.message))),
        }
    }
    let parent = home.parent().unwrap_or(root.dir());
    fs::create_dir_all(parent).map_err(Refusal::io(format!("create {}", parent.display())))?;
    if fault::broken("inplace") {
        // The defect: unpack where the tree will live. A death in the middle leaves half a tree
        // under a name that later reads as a whole one.
        unpack(archive, &home)?;
        whole(&home)?;
        return Ok(());
    }
    let part = root.staging().join(format!("{}-{}.{}.tmp", artifact.name, artifact.version, std::process::id()));
    let _ = fs::remove_dir_all(&part);
    let staged = unpack(archive, &part).and_then(|()| whole(&part).map(drop));
    if let Err(e) = staged {
        if !fault::broken("noclean") {
            let _ = fs::remove_dir_all(&part);
        }
        return Err(e);
    }
    fault::kill_point("staged");
    place(&part, &home).map_err(Refusal::io(format!("move the new tree to {}", home.display())))?;
    fault::kill_point("renamed");
    Ok(())
}
