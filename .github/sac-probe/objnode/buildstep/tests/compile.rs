//! The build step against real rustc compiles: each node reads one thing, and the step answers
//! objects or the refusal that names it.
use buildstep::compile;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// A fresh case directory: `node/` holds the node, `sdk/` stands for the SDK, `out/` the objects.
fn case(name: &str, node: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    for sub in ["node", "sdk", "out"] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
    }
    std::fs::write(dir.join("node/N.rs"), node).unwrap();
    for (path, text) in files {
        std::fs::write(dir.join(path), text).unwrap();
    }
    let wrapper = format!("#[forbid(unsafe_code)]\n#[path = \"{}\"]\npub mod node;\n", dir.join("node/N.rs").display());
    std::fs::write(dir.join("wrap.rs"), wrapper).unwrap();
    dir
}

fn args() -> Vec<OsString> {
    ["--edition", "2021", "--crate-type", "lib", "--crate-name", "node", "-C", "opt-level=1"].map(OsString::from).to_vec()
}

fn build(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let rustc = std::env::var_os("RUSTC").map_or_else(|| PathBuf::from("rustc"), PathBuf::from);
    compile(&rustc, &dir.join("wrap.rs"), &dir.join("node"), &[&dir.join("sdk")], &args(), &dir.join("out"))
}

/// The broken variant of every refusal: the same rustc call with no check writes the objects.
fn unchecked(dir: &Path) -> usize {
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let status = std::process::Command::new(rustc).args(args()).arg("--emit=obj").arg("--out-dir").arg(dir.join("out")).arg(dir.join("wrap.rs")).status().unwrap();
    assert!(status.success());
    std::fs::read_dir(dir.join("out")).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "o")).count()
}

#[test]
fn a_plain_node_compiles() {
    let dir = case("plain", "pub fn f(x: u32) -> u32 { x + 1 }\n", &[]);
    assert!(!build(&dir).unwrap().is_empty());
}

#[test]
fn a_file_of_its_own_directory_is_allowed() {
    let dir = case("own", "pub static T: &str = include_str!(\"table.txt\");\n", &[("node/table.txt", "1 2 3")]);
    assert!(!build(&dir).unwrap().is_empty());
}

#[test]
fn a_file_outside_is_refused() {
    let dir = case("outside", "pub static T: &str = include_str!(\"../secret.txt\");\n", &[("secret.txt", "not the patch's")]);
    let why = build(&dir).unwrap_err();
    assert!(why.contains("secret.txt") && why.contains("outside its directory"), "{why}");
    assert!(unchecked(&dir) > 0);
}

#[test]
fn a_module_outside_is_refused() {
    let dir = case("module", "#[path = \"../other.rs\"]\npub mod other;\n", &[("other.rs", "pub fn g() {}\n")]);
    let why = build(&dir).unwrap_err();
    assert!(why.contains("other.rs"), "{why}");
    assert!(unchecked(&dir) > 0);
}

#[cfg(unix)]
#[test]
fn a_link_that_points_outside_is_refused() {
    let dir = case("link", "pub static T: &[u8] = include_bytes!(\"data.bin\");\n", &[("secret.bin", "x")]);
    std::os::unix::fs::symlink(dir.join("secret.bin"), dir.join("node/data.bin")).unwrap();
    let why = build(&dir).unwrap_err();
    assert!(why.contains("secret.bin"), "{why}");
    assert!(unchecked(&dir) > 0);
}

#[test]
fn an_environment_variable_is_refused() {
    let dir = case("env", "pub static P: &str = env!(\"PATH\");\n", &[]);
    let why = build(&dir).unwrap_err();
    assert!(why.contains("`PATH`"), "{why}");
    assert!(unchecked(&dir) > 0);
}

#[test]
fn an_unset_environment_variable_is_refused() {
    let dir = case("unset", "pub static P: Option<&str> = option_env!(\"GOOFI_BUILDSTEP_UNSET\");\n", &[]);
    let why = build(&dir).unwrap_err();
    assert!(why.contains("GOOFI_BUILDSTEP_UNSET"), "{why}");
    assert!(unchecked(&dir) > 0);
}

#[test]
fn a_refused_node_leaves_no_object() {
    let dir = case("clean", "pub static P: &str = env!(\"PATH\");\n", &[]);
    assert!(build(&dir).is_err());
    assert_eq!(std::fs::read_dir(dir.join("out")).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "o")).count(), 0);
}
