//! The `.gfi` container: a zip holding `patch.yaml` beside a `workspace/` tree — and the same
//! layout unpacked in a directory, which is what an open patch's autosave keeps beside its mount.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

pub const MANIFEST: &str = "patch.yaml";
pub const WORKSPACE: &str = "workspace";

/// The workspace's own list of what NOT to package. Not named `.ignore`: ripgrep and its kin read
/// that as a SEARCH ignore, and the workspace is the cwd goofi spawns an agent harness into.
pub const IGNORE_FILE: &str = ".goofiignore";

/// What a new workspace's [`IGNORE_FILE`] says. Its header IS the syntax documentation.
pub const DEFAULT_IGNORE: &str = "\
# What goofi keeps out of this patch's `.gfi` archive. The same list decides whether the workspace
# has unsaved changes, so a rule here can never leave a patch dirty that a save cannot clean. Edit
# it freely: it is packaged with the patch and travels with it.
#
# One rule per line, in one of three forms. A line whose FIRST character is `#` is a comment; a `#`
# anywhere else is part of the name.
#
#   name     an entry called exactly that, at any depth
#   name/    the same, but only a directory — everything under it goes too
#   *.ext    any file whose name ends in `.ext`
#
# There is no `!`, no `**`, and no pattern with a `/` inside it. A line using one is SKIPPED rather
# than guessed at, so a pattern can never quietly mean something other than it reads as.

# CPython writes one beside every module it imports, and a node is imported with the workspace as
# the working directory
__pycache__/
# the same bytecode, wherever it lands outside a __pycache__
*.pyc
# macOS Finder drops one into any directory it displays
.DS_Store
# an editor's swap file exists only while a node is being edited, and would otherwise flip the
# patch to unsaved and back as it comes and goes
*.swp
";

/// One line of [`IGNORE_FILE`]. A line no form can spell parses to `None`, so an unimplemented
/// glob excludes nothing rather than approximately something.
enum Rule {
    Name(String),
    Dir(String),
    Ext(String),
}

impl Rule {
    fn parse(line: &str) -> Option<Rule> {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            return None;
        }
        let (body, dir_only) = line.strip_suffix('/').map_or((line, false), |b| (b, true));
        // Every metacharacter this deliberately does not implement, in one place.
        let unspellable = |s: &str| s.is_empty() || s.contains(['*', '/', '!', '?', '[']);
        match body.strip_prefix("*.") {
            // `*.ext/` would be an extension that is also a directory — no form means that.
            Some(ext) => (!dir_only && !unspellable(ext)).then(|| Rule::Ext(format!(".{ext}"))),
            None if unspellable(body) => None,
            None if dir_only => Some(Rule::Dir(body.to_string())),
            None => Some(Rule::Name(body.to_string())),
        }
    }

    fn matches(&self, entry: &walkdir::DirEntry) -> bool {
        let name = entry.file_name().to_string_lossy();
        match self {
            Rule::Name(n) => *name == **n,
            Rule::Dir(n) => entry.file_type().is_dir() && *name == **n,
            Rule::Ext(dot_ext) => !entry.file_type().is_dir() && name.ends_with(dot_ext),
        }
    }
}

/// The rules in force for the workspace at `dir`; no ignore file means no rules.
fn rules(dir: &Path) -> Vec<Rule> {
    fs::read_to_string(dir.join(IGNORE_FILE))
        .map(|s| s.lines().filter_map(Rule::parse).collect())
        .unwrap_or_default()
}

/// Every regular file under `dir` that [`IGNORE_FILE`] does not exclude, sorted. ONE walk serves
/// both the pack and [`fingerprint`], or a file skipped by only one would dirty a patch no save can
/// clean.
fn files(dir: &Path) -> impl Iterator<Item = walkdir::Result<walkdir::DirEntry>> {
    let rules = rules(dir);
    WalkDir::new(dir)
        .sort_by_file_name()
        .into_iter()
        // The root and the ignore file are never excluded: a rule matching the mount's own name
        // would pack nothing, and a loaded patch must come back with its own rules.
        .filter_entry(move |e| {
            e.depth() == 0
                || e.file_name() == std::ffi::OsStr::new(IGNORE_FILE)
                || !rules.iter().any(|r| r.matches(e))
        })
        .filter(|e| e.as_ref().map_or(true, |e| e.file_type().is_file()))
}

/// What a workspace looked like: relative path → (length, mtime), per regular file.
pub type Fingerprint = BTreeMap<PathBuf, (u64, SystemTime)>;

/// What the workspace at `mount` looked like, per regular file. A file whose metadata cannot be
/// read is absent, so it reads as unsaved rather than lost.
pub fn fingerprint(mount: &Path) -> Fingerprint {
    files(mount)
        .filter_map(|e| {
            let entry = e.ok()?;
            let rel = entry.path().strip_prefix(mount).ok()?.to_path_buf();
            let md = entry.metadata().ok()?;
            Some((rel, (md.len(), md.modified().ok()?)))
        })
        .collect()
}

/// The first pair of names that are ONE file where the filesystem folds case. macOS and Windows
/// give both the second's bytes, so a patch holding a pair is refused at both ends rather than
/// packed at one and silently truncated at the other.
fn case_clash<'a>(names: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let mut seen: BTreeMap<String, &str> = BTreeMap::new();
    names.into_iter().find_map(|name| {
        seen.insert(name.to_lowercase(), name)
            .map(|first| format!("`{first}` and `{name}` are one file where names fold case"))
    })
}

/// Pack `manifest` plus every regular file under `workspace_dir` into a `.gfi` at `out`. The walk
/// is sorted so an unchanged tree packs byte-identically. `extra` carries files packed AS IF they
/// were in the workspace — a private-library node the patch uses — each a workspace-relative
/// slash path and the file behind it; one the mount already holds is left to the mount.
pub fn write_gfi(
    out: &Path,
    manifest: &str,
    workspace_dir: &Path,
    extra: &[(String, PathBuf)],
) -> Result<(), String> {
    let at = |p: &Path, e: &dyn std::fmt::Display| format!("{}: {e}", p.display());
    let mut zip = ZipWriter::new(File::create(out).map_err(|e| at(out, &e))?);
    let opts = SimpleFileOptions::default();
    zip.start_file(MANIFEST, opts).map_err(|e| at(out, &e))?;
    zip.write_all(manifest.as_bytes()).map_err(|e| at(out, &e))?;

    let mut packed = Vec::new();
    for entry in files(workspace_dir) {
        let entry = entry.map_err(|e| at(workspace_dir, &e))?;
        let rel = entry.path().strip_prefix(workspace_dir).map_err(|e| e.to_string())?;
        let rel = rel.to_str().ok_or_else(|| format!("{}: name is not UTF-8", rel.display()))?;
        // A zip entry name is `/`-separated BY SPEC; replacing `MAIN_SEPARATOR` rather than `\`
        // keeps a unix file genuinely called `a\b` intact.
        packed.push((rel.replace(std::path::MAIN_SEPARATOR, "/"), entry.into_path()));
    }
    // Appended rather than merged into the walk's order, so a tree with no extras packs exactly
    // as it did; sorted among themselves, so a pack stays byte-identical run to run.
    let mut added: Vec<&(String, PathBuf)> =
        extra.iter().filter(|(rel, _)| !packed.iter().any(|(at, _)| at == rel)).collect();
    added.sort_by(|(a, _), (b, _)| a.cmp(b));
    packed.extend(added.into_iter().cloned());
    if let Some(clash) = case_clash(packed.iter().map(|(rel, _)| rel.as_str())) {
        return Err(at(workspace_dir, &clash));
    }
    for (rel, path) in packed {
        zip.start_file(format!("{WORKSPACE}/{rel}"), opts).map_err(|e| at(&path, &e))?;
        let mut src = File::open(&path).map_err(|e| at(&path, &e))?;
        std::io::copy(&mut src, &mut zip).map_err(|e| at(&path, &e))?;
    }
    zip.finish().map_err(|e| at(out, &e))?;
    Ok(())
}

/// Write `manifest` as the `patch.yaml` of the unpacked layout at `dir`, whole or not at all: a
/// part file renamed into place, so a crash mid-write leaves the previous one standing.
pub fn write_manifest(dir: &Path, manifest: &str) -> Result<(), String> {
    let at = dir.join(MANIFEST);
    goofi_supervisor::session::write_whole(&at, manifest).map_err(|e| format!("{}: {e}", at.display()))
}

/// Whether `dir` holds the unpacked layout: a manifest beside whatever workspace it carries.
pub fn has_manifest(dir: &Path) -> bool {
    dir.join(MANIFEST).is_file()
}

/// The manifest of a `.gfi`, or of the unpacked layout in a directory. Read alone, because its id
/// names the directory the workspace is unpacked to.
pub fn manifest(source: &Path) -> Result<String, String> {
    let named = |e: String| format!("{}: {e}", source.display());
    if source.is_dir() {
        return fs::read_to_string(source.join(MANIFEST)).map_err(|e| named(e.to_string()));
    }
    let mut manifest = String::new();
    open(source)?
        .by_name(MANIFEST)
        .map_err(|_| named(format!("archive has no {MANIFEST}")))?
        .read_to_string(&mut manifest)
        .map_err(|e| named(e.to_string()))?;
    Ok(manifest)
}

fn open(archive: &Path) -> Result<ZipArchive<File>, String> {
    let named = |e: String| format!("{}: {e}", archive.display());
    ZipArchive::new(File::open(archive).map_err(|e| named(e.to_string()))?).map_err(|e| named(format!("not a zip archive ({e})")))
}

/// Read the unpacked layout at `dir`: the workspace tree is COPIED to `dest` — `dir` stays whole,
/// so a load that fails after this leaves the recovery where it was.
pub fn read_unpacked(dir: &Path, dest: &Path) -> Result<(), String> {
    let packed = dir.join(WORKSPACE);
    if packed.is_dir() { copy_tree(&packed, dest) } else { Ok(()) }
}

/// Every file and directory under `from`, copied under `to`, which is made if absent.
pub fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for entry in WalkDir::new(from).min_depth(1) {
        let entry = entry.map_err(|e| format!("{}: {e}", from.display()))?;
        let dest = to.join(entry.path().strip_prefix(from).map_err(|e| e.to_string())?);
        let copied = if entry.file_type().is_dir() {
            fs::create_dir_all(&dest)
        } else {
            fs::copy(entry.path(), &dest).map(|_| ())
        };
        copied.map_err(|e| format!("{}: {e}", dest.display()))?;
    }
    Ok(())
}

/// Unpack a `.gfi`: the workspace tree lands at `dest`.
/// `ZipArchive::extract` carries zip's own zip-slip containment — do not hand-roll sanitization.
pub fn read_gfi(archive: &Path, dest: &Path) -> Result<(), String> {
    let named = |e: String| format!("{}: {e}", archive.display());
    let mut zip = open(archive)?;

    // Scratch sits beside `dest` (suffix appended, not substituted) so the move below is a same-fs rename.
    let scratch = PathBuf::from({ let mut s = dest.as_os_str().to_owned(); s.push(".unpack"); s });
    let names: Vec<_> = zip.file_names().collect::<Result<_, _>>().map_err(|e| named(e.to_string()))?;
    if let Some(clash) = case_clash(names.iter().map(|name| name.as_ref())) {
        return Err(named(clash));
    }
    let _ = fs::remove_dir_all(&scratch);
    zip.extract(&scratch).map_err(|e| named(e.to_string()))?;
    let packed = scratch.join(WORKSPACE);
    let moved = if packed.is_dir() {
        fs::rename(&packed, dest)
    } else {
        fs::create_dir_all(dest) // an archive may legitimately carry no workspace files
    };
    let _ = fs::remove_dir_all(&scratch);
    moved.map_err(|e| format!("{}: {e}", dest.display()))
}

