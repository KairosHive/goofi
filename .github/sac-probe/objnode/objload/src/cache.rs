//! r8/M: a second load of the same files in one process: the image already linked, kept with the
//! gate's report of it ([`Memo`]).
//!
//! The threat: a node granted `files`, or another program of the user, writes the node's files
//! or any file the loader reads, so that a node the gate refuses loads, or a relocation writes
//! outside the image. Whatever this user can write, every program of this user can write; a key
//! for a MAC would be a file those programs can read. So no file holds an answer of the gate or
//! of the link: a file cache could hold only data that each load checks in full, and the check
//! costs what the mark costs (r8/M measured a list of kept sections: no saving).
//!
//! The memo holds its answer in this process's memory. The key binds it to the bytes read: each
//! file's change time, which no program of the user can set. A load of a file that changed is a
//! miss, and the node is read and judged again. The grant is checked at every load against the
//! gate's report, which this process made from the bytes it read.

/// The rules a memo's image answers to: a change of what the loader keeps must change this text.
pub const RULES: &str = concat!("objload ", env!("CARGO_PKG_VERSION"), " reach r7/H, lazy relocations r8/M");

/// One line for each input file: what the key holds of it.
#[cfg(unix)]
fn identity_of(path: &std::path::Path, m: &std::fs::Metadata) -> String {
    use std::os::unix::fs::MetadataExt;
    format!("{}\t{}\t{}.{:09}\tdev {} ino {} ctime {}.{:09}", path.display(), m.len(), m.mtime(), m.mtime_nsec(), m.dev(), m.ino(), m.ctime(), m.ctime_nsec())
}

/// How long a file must be unchanged before an image of it is kept in a [`Memo`]. A file system
/// stamps a change time from a clock that can be coarse (a kernel tick of a few milliseconds), so
/// a second write in the tick of the last one can leave every stamp as it was. A file whose last
/// change is this far in the past cannot share a tick with a write that comes after the read.
pub const SETTLE: std::time::Duration = std::time::Duration::from_secs(2);

/// The key of a [`Memo`]: the loader's rules, the runtime build `tag`, and for each file its path,
/// size, modification time, device, inode and change time; when every file's change time and modification time lie
/// [`SETTLE`] or more before `now` (taken before the files are read), else `None`: such a load is
/// not kept. Only Unix change time binds the key to the bytes: no program of the user can set it
/// (it follows every write, rename and change of mode), and a write changes it or the inode. On
/// Windows every time of a file can be set by its owner, so there is no key and no memo.
pub fn settled_key(files: &[std::path::PathBuf], tag: &str, now: std::time::SystemTime) -> Result<Option<String>, String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let Some(limit) = now.checked_sub(SETTLE).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()) else {
            return Ok(None);
        };
        let limit = (limit.as_secs() as i64, limit.subsec_nanos() as i64);
        let mut key = format!("{RULES}\nruntime {tag}\n");
        for f in files {
            let m = std::fs::metadata(f).map_err(|e| format!("{}: {e}", f.display()))?;
            if (m.ctime(), m.ctime_nsec()) > limit || (m.mtime(), m.mtime_nsec()) > limit {
                return Ok(None);
            }
            key.push_str(&identity_of(f, &m));
            key.push('\n');
        }
        Ok(Some(key))
    }
    #[cfg(not(unix))]
    {
        let _ = (files, tag, now);
        Ok(None)
    }
}

/// r8/M: the images this process linked, for a second load of the same files in it.
///
/// What is kept: the image (code and data already placed, relocated and protected) and the
/// report the gate made of it, in this process's memory and nowhere else. No other program reads
/// or writes it, and a node it holds runs in this process only after the gate passed it.
///
/// A second load of the same key gives the same image, as the system loader gives the same
/// library to a second `dlopen` of one file: one copy of the code and of its statics.
///
/// The check at every load: the report's classes against this load's grant. The report is the
/// gate's answer from the bytes this process read, so it is trusted data; the runtime build and
/// the libraries the grant names are in the key.
#[cfg(any(target_os = "linux", windows, target_os = "macos"))]
#[derive(Default)]
pub struct Memo {
    linked: std::collections::HashMap<String, std::rc::Rc<Linked>>,
}

/// One image a [`Memo`] holds and what the gate read of it.
#[cfg(any(target_os = "linux", windows, target_os = "macos"))]
pub struct Linked {
    pub image: crate::Image,
    pub report: crate::caps::Report,
}

#[cfg(any(target_os = "linux", windows, target_os = "macos"))]
impl Memo {
    /// The key of a load of `files` into this process against `rt` under `grant`, with the system
    /// grant's `libraries` (their names, as the grant lists them): [`settled_key`], the address of
    /// this runtime's tag (one load of one runtime build), and where the system names bind from.
    /// r8/K: a bounded name (`crate::bounded`) binds goofi's checked function without the system
    /// grant and the system's own function with it, and the report asks the same classes both
    /// ways; so whether the grant holds `system` is part of the key, and a load under the other
    /// form misses and is linked and judged again.
    pub fn key(files: &[std::path::PathBuf], rt: &crate::Runtime, grant: crate::caps::Caps, libraries: &str, now: std::time::SystemTime) -> Result<Option<String>, String> {
        let tag = crate::caps::runtime_tag(rt).unwrap_or_default();
        let at = rt.symbol("goofi_rt_build_tag").map_or(0, |p| p as usize);
        let binds = match grant.has(crate::caps::Class::System) {
            true => format!("the system names bind from the libraries {libraries}"),
            false => "no system grant: the bounded names bind goofi's checked functions".to_string(),
        };
        Ok(settled_key(files, &tag, now)?.map(|k| format!("{k}runtime at {at:#x}\n{binds}\n")))
    }

    /// The image kept for `key`, when there is one: `Ok` when `grant` holds every class its
    /// report asks for, else the refusal.
    pub fn get(&self, key: &str, grant: crate::caps::Caps) -> Option<Result<std::rc::Rc<Linked>, String>> {
        let linked = self.linked.get(key)?;
        Some(match linked.report.refusal(grant) {
            Some(why) => Err(why),
            None => Ok(linked.clone()),
        })
    }

    /// Keep `linked` for `key` and give it back.
    pub fn put(&mut self, key: String, linked: Linked) -> std::rc::Rc<Linked> {
        let linked = std::rc::Rc::new(linked);
        self.linked.insert(key, linked.clone());
        linked
    }
}

#[cfg(all(test, unix))]
mod tests {
    /// r8/M: a file that changed in the last [`super::SETTLE`] gives no key; the same file, read
    /// as if later, gives one that holds its change time.
    #[test]
    fn a_fresh_file_has_no_key() {
        use std::os::unix::fs::MetadataExt;
        let path = std::env::temp_dir().join(format!("objload-r8m-settle-{}", std::process::id()));
        std::fs::write(&path, b"node").unwrap();
        let files = [path.clone()];
        let now = std::time::SystemTime::now();
        assert_eq!(super::settled_key(&files, "tag", now).unwrap(), None);
        let key = super::settled_key(&files, "tag", now + super::SETTLE * 2).unwrap().unwrap();
        let m = std::fs::metadata(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(key.contains(&format!("ctime {}.{:09}", m.ctime(), m.ctime_nsec())), "{key}");
        assert!(key.contains("runtime tag"), "{key}");
    }
}
