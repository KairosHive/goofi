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

/// What a system knows of one input file: the line of it in the key (its size, its times and
/// the stamp of its last change that no program of the user can set), and the newest of its
/// times.
pub(crate) struct Identity {
    pub line: String,
    pub newest: std::time::SystemTime,
}

/// How long a file must be unchanged before an image of it is kept in a [`Memo`]. A file system
/// stamps a change time from a clock that can be coarse (a kernel tick of a few milliseconds), so
/// a second write in the tick of the last one can leave every stamp as it was. A file whose last
/// change is this far in the past cannot share a tick with a write that comes after the read.
pub const SETTLE: std::time::Duration = std::time::Duration::from_secs(2);

/// The key of a [`Memo`]: the loader's rules, the runtime build `tag`, and for each file its
/// path and what the system knows of it (`os::identity`); when every file's times lie [`SETTLE`]
/// or more before `now` (taken before the files are read), else `None`: such a load is not kept.
///
/// The key binds the image to the bytes read by a stamp that no program of the user can set and
/// that every change of the file moves: the change time of a Unix file system, the update
/// sequence number of a Windows volume with a change journal. A file on a Windows volume
/// without a journal has no such stamp (its owner can set each of its times): no key, no memo.
pub fn settled_key(files: &[std::path::PathBuf], tag: &str, now: std::time::SystemTime) -> Result<Option<String>, String> {
    let Some(limit) = now.checked_sub(SETTLE) else {
        return Ok(None);
    };
    let mut key = format!("{RULES}\nruntime {tag}\n");
    for f in files {
        let Ok(identity) = crate::os::identity(f)? else {
            return Ok(None);
        };
        if identity.newest > limit {
            return Ok(None);
        }
        key.push_str(&format!("{}\t{}\n", f.display(), identity.line));
    }
    Ok(Some(key))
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
#[derive(Default)]
pub struct Memo {
    linked: std::collections::HashMap<String, std::rc::Rc<Linked>>,
}

/// One image a [`Memo`] holds and what the gate read of it.
pub struct Linked {
    pub image: crate::Image,
    pub report: crate::caps::Report,
}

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

    /// The image kept for `key`, when there is one and `grant` holds every class its report
    /// asks for. Without such a grant the memo answers nothing: the load that follows reads the
    /// objects and refuses them, so a refusal has one source and one text.
    pub fn get(&self, key: &str, grant: crate::caps::Caps) -> Option<std::rc::Rc<Linked>> {
        self.linked.get(key).filter(|linked| linked.report.refusal(grant).is_none()).cloned()
    }

    /// Keep `linked` for `key` and give it back.
    pub fn put(&mut self, key: String, linked: Linked) -> std::rc::Rc<Linked> {
        let linked = std::rc::Rc::new(linked);
        self.linked.insert(key, linked.clone());
        linked
    }
}

#[cfg(test)]
mod tests {
    /// r8/M: a file that changed in the last [`super::SETTLE`] gives no key; the same file, read
    /// as if later, gives one that holds the system's stamp of its last change (where the
    /// volume has one), and a write moves that stamp.
    #[test]
    fn a_fresh_file_has_no_key() {
        let path = std::env::temp_dir().join(format!("objload-r8m-settle-{}", std::process::id()));
        std::fs::write(&path, b"node").unwrap();
        let files = [path.clone()];
        let now = std::time::SystemTime::now();
        assert_eq!(super::settled_key(&files, "tag", now).unwrap(), None);
        let later = now + super::SETTLE * 2;
        let Some(key) = super::settled_key(&files, "tag", later).unwrap() else {
            // A Windows volume without a change journal: no stamp, no key at any time.
            assert_eq!(crate::os::HERE, crate::System::Windows, "a Unix file has a change time");
            println!("STAMP none in {}: {}", path.display(), crate::os::identity(&path).unwrap().err().unwrap_or_default());
            std::fs::remove_file(&path).unwrap();
            return;
        };
        let stamp = crate::os::identity(&path).unwrap().unwrap().line;
        println!("STAMP in {}: {}", path.display(), stamp.replace('\t', " "));
        assert!(key.contains(&stamp), "{key}");
        assert!(key.contains("runtime tag"), "{key}");
        assert!(stamp.contains("ctime ") || stamp.contains("usn "), "{stamp}");
        // The same length and, on a coarse clock, the same times: the stamp alone tells.
        std::thread::sleep(std::time::Duration::from_millis(30));
        std::fs::write(&path, b"edit").unwrap();
        let after = super::settled_key(&files, "tag", later + super::SETTLE * 2).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_ne!(after, Some(key));
    }
}
