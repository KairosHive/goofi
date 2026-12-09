//! The build step of a native node: ONE rustc call that writes the objects and the dep-info, then
//! the check of what the compile read. A node compiles from its own directory and the SDK; the
//! compiler records each file a macro read (`include!`, `include_str!`, `include_bytes!`, a
//! `#[path]` module) and each environment variable (`env!`, `option_env!`) in the dep-info file.
//! A node that read a file outside those directories, or any environment variable, is refused:
//! what it read is not part of the patch, so the object would not be the patch's node.
//!
//! What dep-info does not record: what a procedural macro reads itself with `std::fs` or
//! `std::env` (only `proc_macro::tracked_*` is recorded). The SDK closure is fixed and reviewed,
//! and a node file cannot bring a procedural macro of its own: it compiles against the SDK's
//! crates alone (`--extern` of the SDK, `-L dependency=` of the SDK's directory).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

/// What a node's compile read, from its dep-info file.
#[derive(Debug, Default, PartialEq)]
pub struct Reads {
    pub files: Vec<PathBuf>,
    /// The environment variables `env!` and `option_env!` read, with the value when it was set.
    pub env: Vec<(String, Option<String>)>,
}

/// Parse a Makefile-style dep-info file as rustc writes it: `target: dep dep ...` lines (a space
/// in a path is `\ `), empty `dep:` lines, and `# env-dep:NAME[=VALUE]` comments.
pub fn parse(depinfo: &str) -> Reads {
    let mut reads = Reads::default();
    for line in depinfo.lines() {
        if let Some(env) = line.strip_prefix("# env-dep:") {
            let (name, value) = match env.split_once('=') {
                Some((n, v)) => (n.to_string(), Some(v.to_string())),
                None => (env.to_string(), None),
            };
            if !reads.env.iter().any(|(n, _)| *n == name) {
                reads.env.push((name, value));
            }
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        let Some((_, deps)) = split_target(line) else { continue };
        for dep in words(deps) {
            let path = PathBuf::from(dep);
            if !reads.files.contains(&path) {
                reads.files.push(path);
            }
        }
    }
    reads
}

/// `target: deps`, where the colon is the first one not escaped and not a drive letter's.
fn split_target(line: &str) -> Option<(&str, &str)> {
    let bytes = line.as_bytes();
    (0..bytes.len()).find(|&i| bytes[i] == b':' && (i == 0 || bytes[i - 1] != b'\\') && !(i == 1 && bytes[0].is_ascii_alphabetic()) && bytes.get(i + 1).is_none_or(|b| *b == b' ')).map(|i| (&line[..i], &line[i + 1..]))
}

/// The paths of a dep list: separated by spaces, a space inside a path escaped as `\ `.
fn words(deps: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut chars = deps.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&' ') => {
                word.push(' ');
                chars.next();
            }
            ' ' => {
                if !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
            }
            _ => word.push(c),
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

/// Refuse what a compile read outside `allowed` (directories, and files such as the generated
/// wrapper), and any environment variable. Paths are compared after links are resolved, so a
/// link inside the node's directory that points outside is outside.
pub fn check(reads: &Reads, allowed: &[&Path]) -> Result<(), String> {
    if let Some((name, _)) = reads.env.first() {
        return Err(format!("the node reads the environment variable `{name}` while it compiles (env! or option_env!); a node takes its configuration from its params"));
    }
    let allowed: Vec<PathBuf> = allowed.iter().filter_map(|p| p.canonicalize().ok()).collect();
    for file in &reads.files {
        let real = file.canonicalize().map_err(|e| format!("the node read `{}`, which cannot be resolved: {e}", file.display()))?;
        if !allowed.iter().any(|a| real.starts_with(a)) {
            return Err(format!("the node reads `{}` while it compiles, outside its directory and the SDK", real.display()));
        }
    }
    Ok(())
}

/// One node compile: `rustc <args> --emit=obj,dep-info --out-dir <out> <wrapper>`, then
/// [`check`] of the dep-info against the node's directory, the SDK directories and the wrapper.
/// The answer is the object files, one for each codegen unit.
pub fn compile(rustc: &Path, wrapper: &Path, node_dir: &Path, sdk: &[&Path], args: &[OsString], out: &Path) -> Result<Vec<PathBuf>, String> {
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    for entry in std::fs::read_dir(out).map_err(|e| format!("{}: {e}", out.display()))?.flatten() {
        if entry.path().extension().is_some_and(|x| x == "o" || x == "d") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let output = Command::new(rustc).args(args).arg("--emit=obj,dep-info").arg("--out-dir").arg(out).arg(wrapper).output().map_err(|e| format!("{}: {e}", rustc.display()))?;
    if !output.status.success() {
        return Err(format!("rustc failed: {}", String::from_utf8_lossy(&output.stderr).lines().take(6).collect::<Vec<_>>().join(" | ")));
    }
    let mut objects = Vec::new();
    let mut depinfo = None;
    for entry in std::fs::read_dir(out).map_err(|e| e.to_string())?.flatten() {
        match entry.path().extension().and_then(|x| x.to_str()) {
            Some("o") => objects.push(entry.path()),
            Some("d") => depinfo = Some(entry.path()),
            _ => {}
        }
    }
    let depinfo = depinfo.ok_or("rustc wrote no dep-info file")?;
    let text = std::fs::read_to_string(&depinfo).map_err(|e| format!("{}: {e}", depinfo.display()))?;
    let mut allowed = vec![node_dir, wrapper];
    allowed.extend_from_slice(sdk);
    if let Err(why) = check(&parse(&text), &allowed) {
        // A refused node leaves no object behind.
        for o in &objects {
            let _ = std::fs::remove_file(o);
        }
        return Err(why);
    }
    objects.sort();
    Ok(objects)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rustc_depinfo() {
        let text = "out/n.d: w.rs /a/node\\ dir/N.rs /a/node\\ dir/table.txt\n\nout/n.o: w.rs\n\nw.rs:\n/a/node\\ dir/N.rs:\n\n# env-dep:HOME=/root\n# env-dep:UNSET\n";
        let reads = parse(text);
        assert_eq!(reads.files, ["w.rs", "/a/node dir/N.rs", "/a/node dir/table.txt"].map(PathBuf::from));
        assert_eq!(reads.env, [("HOME".to_string(), Some("/root".to_string())), ("UNSET".to_string(), None)]);
    }

    #[test]
    fn windows_drive_letters() {
        let reads = parse("C:\\o\\n.d: C:\\w.rs C:\\n\\N.rs\n");
        assert_eq!(reads.files, ["C:\\w.rs", "C:\\n\\N.rs"].map(PathBuf::from));
    }
}
