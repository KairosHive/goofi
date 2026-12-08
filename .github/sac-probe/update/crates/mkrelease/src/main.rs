//! `mkrelease`: what the release pipeline does, small. It describes a tree (`tree.json`), packs
//! it, writes the manifest and signs the manifest with a minisign secret key. The tests use it
//! to publish versions to a local directory.
//!
//! ```text
//! mkrelease keygen <dir> <name>
//! mkrelease platform
//! mkrelease tree <dir> <name> <version> [name=version ...]
//! mkrelease release --key K --dist D --version V --tree DIR [--platform P] [--channel C]
//!                   [--component NAME=VERSION=DIR ...] [--expires T] [--min-launcher N]
//! mkrelease sign --key K <file>
//! ```

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

fn sha256(path: &Path) -> Res<String> {
    let mut hasher = Sha256::new();
    let mut file = File::open(path)?;
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Every file under `dir`, sorted, as `/`-separated relative paths.
fn files(dir: &Path) -> Res<Vec<String>> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) -> std::io::Result<()> {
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
    let mut out = Vec::new();
    walk(dir, dir, &mut out)?;
    out.sort();
    Ok(out)
}

/// Write `<dir>/tree.json`: the name, the version, the components it runs with, every file.
fn tree(dir: &Path, name: &str, version: &str, requires: &BTreeMap<String, String>) -> Res<()> {
    let mut list = Vec::new();
    for path in files(dir)?.into_iter().filter(|p| p != "tree.json") {
        let file = dir.join(&path);
        list.push(json!({ "path": path, "size": fs::metadata(&file)?.len(), "sha256": sha256(&file)? }));
    }
    let tree = json!({ "name": name, "version": version, "requires": requires, "files": list });
    fs::write(dir.join("tree.json"), serde_json::to_vec_pretty(&tree)?)?;
    Ok(())
}

/// Pack `dir` as a `.tar.gz` in a stable order. Answers the unpacked size.
fn pack(dir: &Path, archive: &Path) -> Res<u64> {
    let gz = flate2::write::GzEncoder::new(File::create(archive)?, flate2::Compression::default());
    let mut tar = tar::Builder::new(gz);
    let mut unpacked = 0;
    for path in files(dir)? {
        let file = dir.join(&path);
        unpacked += fs::metadata(&file)?.len();
        let mut header = tar::Header::new_gnu();
        header.set_size(fs::metadata(&file)?.len());
        header.set_mtime(0);
        #[cfg(unix)]
        header.set_mode(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&file)?.permissions()) & 0o777);
        #[cfg(not(unix))]
        header.set_mode(0o755);
        tar.append_data(&mut header, &path, File::open(&file)?)?;
    }
    tar.into_inner()?.finish()?;
    Ok(unpacked)
}

fn secret(path: &str) -> Res<minisign::SecretKey> {
    Ok(minisign::SecretKeyBox::from_string(&fs::read_to_string(path)?)?.into_unencrypted_secret_key()?)
}

/// Write `<file>.minisig`: the detached signature of `file`.
fn sign(key: &str, file: &Path) -> Res<()> {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let signature = minisign::sign(None, &secret(key)?, Cursor::new(fs::read(file)?), Some(&format!("file:{name}")), None)?;
    let mut out = file.as_os_str().to_owned();
    out.push(".minisig");
    fs::write(PathBuf::from(out), signature.into_string())?;
    Ok(())
}

fn platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// The values of `--flag value` pairs, in order.
fn flags<'a>(args: &'a [String], flag: &str) -> Vec<&'a str> {
    args.windows(2).filter(|w| w[0] == flag).map(|w| w[1].as_str()).collect()
}

fn release(args: &[String]) -> Res<()> {
    let one = |flag: &str| flags(args, flag).first().copied();
    let need = |flag: &str| one(flag).ok_or_else(|| format!("{flag} is required"));
    let (key, dist, version, tree_dir) = (need("--key")?, PathBuf::from(need("--dist")?), need("--version")?, PathBuf::from(need("--tree")?));
    let platform = one("--platform").map(str::to_string).unwrap_or_else(platform);
    fs::create_dir_all(&dist)?;
    let mut requires = BTreeMap::new();
    let mut artifacts = Vec::new();
    let mut add = |name: &str, version: &str, kind: &str, dir: &Path, requires: &BTreeMap<String, String>| -> Res<()> {
        let file = format!("{name}-{version}-{platform}.tar.gz");
        let archive = dist.join(&file);
        tree(dir, name, version, requires)?;
        let unpacked = pack(dir, &archive)?;
        artifacts.push(json!({ "name": name, "version": version, "kind": kind, "url": file, "size": fs::metadata(&archive)?.len(), "sha256": sha256(&archive)?, "unpacked_size": unpacked }));
        Ok(())
    };
    for component in flags(args, "--component") {
        let mut parts = component.splitn(3, '=');
        let (name, cversion, dir) = (parts.next().unwrap_or(""), parts.next().ok_or("--component NAME=VERSION=DIR")?, parts.next().ok_or("--component NAME=VERSION=DIR")?);
        add(name, cversion, "component", Path::new(dir), &BTreeMap::new())?;
        requires.insert(name.to_string(), cversion.to_string());
    }
    add("goofi", version, "version", &tree_dir, &requires)?;
    let mut manifest = json!({
        "format": 1,
        "channel": one("--channel").unwrap_or("stable"),
        "platform": platform,
        "version": version,
        "released": "2026-12-08T00:00:00Z",
        "min_launcher": one("--min-launcher").and_then(|n| n.parse::<u32>().ok()).unwrap_or(1),
        "artifacts": artifacts,
    });
    if let Some(expires) = one("--expires") {
        manifest["expires"] = Value::String(expires.to_string());
    }
    let out = dist.join("manifest.json");
    fs::write(&out, serde_json::to_vec_pretty(&manifest)?)?;
    sign(key, &out)
}

fn main() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("keygen") => {
            let (dir, name) = (Path::new(args.get(1).ok_or("keygen <dir> <name>")?), args.get(2).ok_or("keygen <dir> <name>")?);
            let pair = minisign::KeyPair::generate_unencrypted_keypair()?;
            fs::create_dir_all(dir)?;
            fs::write(dir.join(format!("{name}.pub")), pair.pk.to_box()?.to_string())?;
            fs::write(dir.join(format!("{name}.key")), pair.sk.to_box(Some("goofi prototype TEST key, not secret"))?.to_string())?;
        }
        Some("platform") => println!("{}", platform()),
        Some("tree") => {
            let usage = "tree <dir> <name> <version> [name=version ...]";
            let requires = args.iter().skip(4).filter_map(|r| r.split_once('=')).map(|(n, v)| (n.to_string(), v.to_string())).collect();
            tree(Path::new(args.get(1).ok_or(usage)?), args.get(2).ok_or(usage)?, args.get(3).ok_or(usage)?, &requires)?;
        }
        Some("release") => release(&args[1..])?,
        Some("sign") => sign(flags(&args, "--key").first().ok_or("--key is required")?, Path::new(args.last().ok_or("sign --key K <file>")?))?,
        _ => return Err("keygen | platform | tree | release | sign".into()),
    }
    Ok(())
}
