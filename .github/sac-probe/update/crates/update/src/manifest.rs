//! The release manifest and the tree description, and the checks that admit them.
//!
//! A manifest is one JSON file for each channel and platform, with a detached minisign
//! (Ed25519) signature beside it as `<name>.minisig`. The signature is checked BEFORE the JSON is
//! parsed, with the public key compiled into this program.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::fault;
use crate::layout::{now, Refusal, Root};

/// The manifest format this program reads.
pub const FORMAT: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    pub channel: String,
    /// `<os>-<arch>`, as [`platform`] spells it.
    pub platform: String,
    /// The goofi version this manifest installs.
    pub version: String,
    pub released: String,
    /// After this instant (`YYYY-MM-DDTHH:MM:SSZ`) the manifest is stale: a server that replays an
    /// old manifest forever is noticed.
    #[serde(default)]
    pub expires: Option<String>,
    /// The lowest launcher protocol the version works with.
    #[serde(default)]
    pub min_launcher: u32,
    pub artifacts: Vec<Artifact>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// The goofi version tree: `versions/<version>`.
    Version,
    /// A part with its own version (toolchain, uv, interpreters): `components/<name>-<version>`.
    Component,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Artifact {
    pub name: String,
    pub version: String,
    pub kind: Kind,
    /// Relative to the manifest's own URL.
    pub url: String,
    pub size: u64,
    pub sha256: String,
    pub unpacked_size: u64,
}

impl Artifact {
    /// Where this artifact lives once it is staged.
    pub fn home(&self, root: &Root) -> PathBuf {
        match self.kind {
            Kind::Version => root.version(&self.version),
            Kind::Component => root.component(&self.name, &self.version),
        }
    }
}

/// What a tree holds: written by the release tool, shipped inside the archive, checked after
/// every unpack.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tree {
    pub name: String,
    pub version: String,
    /// The components this version runs with: name to version.
    #[serde(default)]
    pub requires: BTreeMap<String, String>,
    pub files: Vec<TreeFile>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TreeFile {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

/// `<os>-<arch>` of the machine: an x64 launcher on Windows on Arm installs the Arm version.
pub fn platform() -> String {
    // The defect `build-platform`: the platform of the launcher's build.
    let arch = if fault::broken("build-platform") { std::env::consts::ARCH } else { crate::os::machine() };
    format!("{}-{arch}", std::env::consts::OS)
}

/// Check the detached signature of `bytes` with the compiled-in key, then parse. Nothing of an
/// unsigned manifest is read.
pub fn verify(bytes: &[u8], signature: &str) -> Result<Manifest, Refusal> {
    if !fault::broken("nosig") {
        let key = minisign_verify::PublicKey::decode(crate::PUBLIC_KEY.trim())
            .map_err(|e| Refusal::new("signature", format!("the compiled-in release key does not parse: {e}")))?;
        let signature = minisign_verify::Signature::decode(signature)
            .map_err(|e| Refusal::new("signature", format!("the manifest signature does not parse: {e}")))?;
        key.verify(bytes, &signature, false)
            .map_err(|e| Refusal::new("signature", format!("the manifest is not signed by the goofi release key: {e}")))?;
    }
    let manifest: Manifest = serde_json::from_slice(bytes).map_err(|e| Refusal::new("manifest", format!("the manifest does not parse: {e}")))?;
    if manifest.format != FORMAT {
        return Err(Refusal::new("manifest", format!("manifest format {} is not format {FORMAT}; update goofi with its installer", manifest.format)));
    }
    Ok(manifest)
}

impl Manifest {
    /// Whether this manifest may be installed over `installed` on this machine: the right
    /// platform and channel, a launcher that is new enough, not stale, and NEWER than what runs.
    /// `pinned`: the user named this exact version, so its age is no reason to refuse it.
    pub fn admit(&self, installed: &str, channel: &str, pinned: bool) -> Result<(), Refusal> {
        if self.platform != platform() {
            return Err(Refusal::new("platform", format!("the manifest is for {}, this machine is {}", self.platform, platform())));
        }
        if self.channel != channel {
            return Err(Refusal::new("channel", format!("the manifest is for channel {}, this install follows {channel}", self.channel)));
        }
        if self.min_launcher > crate::LAUNCHER {
            return Err(Refusal::new("launcher", format!("version {} needs launcher {}, this one is {}; run the goofi installer", self.version, self.min_launcher, crate::LAUNCHER)));
        }
        if let Some(expires) = self.expires.as_ref().filter(|_| !pinned) {
            let at = instant(expires).ok_or_else(|| Refusal::new("manifest", format!("the expiry `{expires}` is not YYYY-MM-DDTHH:MM:SSZ")))?;
            if now() > at {
                return Err(Refusal::new("expired", format!("the manifest expired at {expires}; the update server may be replaying an old release")));
            }
        }
        let offered = semver::Version::parse(&self.version).map_err(|e| Refusal::new("manifest", format!("version `{}`: {e}", self.version)))?;
        let have = semver::Version::parse(installed).map_err(|e| Refusal::new("manifest", format!("installed version `{installed}`: {e}")))?;
        if offered < have && !fault::broken("nodowngrade") {
            return Err(Refusal::new("downgrade", format!("the manifest offers {offered}, which is older than the installed {have}")));
        }
        Ok(())
    }

    pub fn artifact(&self, kind: Kind) -> Option<&Artifact> {
        self.artifacts.iter().find(|a| a.kind == kind)
    }
}

/// Seconds since 1970 of `YYYY-MM-DDTHH:MM:SSZ`.
pub fn instant(text: &str) -> Option<u64> {
    let b = text.as_bytes();
    if b.len() != 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' || b[19] != b'Z' {
        return None;
    }
    let n = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
    let (y, m, d, h, min, s) = (n(0..4)?, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?, n(17..19)?);
    // Days from the civil date (Howard Hinnant's algorithm).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    u64::try_from(days * 86400 + h * 3600 + min * 60 + s).ok()
}

/// The SHA-256 of a file, hex.
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Check a downloaded archive against its manifest entry: size, then SHA-256.
pub fn verify_archive(path: &Path, artifact: &Artifact) -> Result<(), Refusal> {
    if fault::broken("nohash") {
        return Ok(());
    }
    let size = fs::metadata(path).map_err(Refusal::io("read the download"))?.len();
    if size != artifact.size {
        return Err(Refusal::new("hash", format!("{} is {size} bytes, the manifest says {}", artifact.url, artifact.size)));
    }
    let got = sha256_file(path).map_err(Refusal::io("read the download"))?;
    if got != artifact.sha256 {
        return Err(Refusal::new("hash", format!("{} has SHA-256 {got}, the manifest says {}", artifact.url, artifact.sha256)));
    }
    Ok(())
}

/// Check a tree on disk against its `tree.json`: the name and version it must carry, every
/// listed file with its size and hash, and no file that is not listed.
pub fn verify_tree(dir: &Path, name: &str, version: &str) -> Result<Tree, Refusal> {
    let bad = |why: String| Refusal::new("tree", format!("{}: {why}", dir.display()));
    let text = fs::read(dir.join("tree.json")).map_err(|e| bad(format!("no tree.json: {e}")))?;
    let tree: Tree = serde_json::from_slice(&text).map_err(|e| bad(format!("tree.json does not parse: {e}")))?;
    if tree.name != name || tree.version != version {
        return Err(bad(format!("holds {} {}, not {name} {version}", tree.name, tree.version)));
    }
    for file in &tree.files {
        let path = dir.join(&file.path);
        let size = fs::metadata(&path).map_err(|e| bad(format!("{}: {e}", file.path)))?.len();
        if size != file.size {
            return Err(bad(format!("{} is {size} bytes, not {}", file.path, file.size)));
        }
        let got = sha256_file(&path).map_err(|e| bad(format!("{}: {e}", file.path)))?;
        if got != file.sha256 {
            return Err(bad(format!("{} does not match its hash", file.path)));
        }
    }
    let mut found = Vec::new();
    walk(dir, dir, &mut found).map_err(|e| bad(format!("{e}")))?;
    for path in found {
        if path != "tree.json" && !tree.files.iter().any(|f| f.path == path) {
            return Err(bad(format!("{path} is not a file of this tree")));
        }
    }
    Ok(tree)
}

/// Every file under `dir`, as `/`-separated paths relative to `base`.
pub fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            walk(base, &path, out)?;
        } else {
            let rel = path.strip_prefix(base).unwrap_or(&path);
            out.push(rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"));
        }
    }
    Ok(())
}
