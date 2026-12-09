//! What Linux and macOS share: the file identity of the memo.

/// What the key of the memo holds of `path`: its size, modification time, device, inode and
/// change time. No program of the user can set the change time (it follows every write, rename
/// and change of mode), and a write changes it or the inode.
pub(crate) fn identity(path: &std::path::Path) -> Result<Result<crate::cache::Identity, String>, String> {
    use std::os::unix::fs::MetadataExt;
    use std::time::{Duration, UNIX_EPOCH};
    let m = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let at = |secs: i64, nanos: i64| UNIX_EPOCH + Duration::new(secs.max(0) as u64, nanos as u32);
    Ok(Ok(crate::cache::Identity {
        line: format!("{}\t{}.{:09}\tdev {} ino {} ctime {}.{:09}", m.len(), m.mtime(), m.mtime_nsec(), m.dev(), m.ino(), m.ctime(), m.ctime_nsec()),
        newest: at(m.ctime(), m.ctime_nsec()).max(at(m.mtime(), m.mtime_nsec())),
    }))
}
