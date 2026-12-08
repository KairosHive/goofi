//! From a checked archive to a tree in its place: unpack beside the root's live directories,
//! check every file, flush, then rename the whole directory in.

use std::fs::{self, File};
use std::io::BufReader;
use std::path::Path;

use crate::fault;
use crate::layout::{rename, sync_dir, Refusal, Root};
use crate::manifest::{verify_tree, Artifact, Kind};

/// Unpack a `.tar.gz` into `dest`. Only files and directories are taken, and none that would
/// land outside `dest`. Every file is flushed to the disk.
pub fn unpack(archive: &Path, dest: &Path) -> Result<(), Refusal> {
    let bad = |why: String| Refusal::new("tree", format!("{}: {why}", archive.display()));
    fs::create_dir_all(dest).map_err(Refusal::io(format!("create {}", dest.display())))?;
    let file = File::open(archive).map_err(Refusal::io("open the download"))?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(BufReader::new(file)));
    let mut files = 0;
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
            sync_file(&dest.join(&path)).map_err(Refusal::io(format!("flush {}", path.display())))?;
            files += 1;
            if files == 2 {
                fault::kill_point("unpack-mid");
            }
            fault::slow_point("unpack");
        }
    }
    sync_tree(dest).map_err(Refusal::io(format!("flush {}", dest.display())))
}

/// Flush one file to the disk. Windows flushes only through a handle that may write.
fn sync_file(path: &Path) -> std::io::Result<()> {
    File::options().read(true).write(cfg!(windows)).open(path)?.sync_all()
}

/// Flush the entries of every directory under `dir`.
fn sync_tree(dir: &Path) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            sync_tree(&path)?;
        }
    }
    sync_dir(dir)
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
    rename(&part, &home).map_err(Refusal::io(format!("move the new tree to {}", home.display())))?;
    sync_dir(parent).map_err(Refusal::io(format!("flush {}", parent.display())))?;
    fault::kill_point("renamed");
    Ok(())
}
