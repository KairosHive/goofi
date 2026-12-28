//! goofi's two Python interpreters: the pinned venvs uv makes (`Runtime::python_ft`,
//! `python_gil`), the goofi wheel in each, and the bundles' packages. A checkout's build provisions
//! with these; the binary checks with them, and a distribution's binary provisions with them too.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use goofi_supervisor::layout::{self, Tool};
use goofi_supervisor::{child, progress};
use sha2::{Digest, Sha256};

/// The free-threaded interpreter, in uv's spelling: the embedded one, and the in-process tier.
/// `.cargo/pyo3.cfg` describes it to pyo3.
pub const PYTHON_FT: &str = "3.14.6t";

/// The GIL interpreter the subprocess tier runs on, for packages with no free-threaded wheel.
pub const PYTHON_GIL: &str = "3.12.13";

/// `uv` with the runtime's own cache, credentials and Python installs, before the caller's
/// arguments: it writes nothing where a uv of the user keeps its state. The listing a dry run
/// parses must be plain, so colour is off; the caller's config is not read, and the machine's
/// fetch settings (the other `UV_*` variables) are. A distribution holds its Python installs,
/// and uv fetches none.
pub fn uv<'a>(args: impl IntoIterator<Item = &'a str>) -> Command {
    let runtime = layout::runtime();
    let mut cmd = layout::command(Tool::Uv);
    cmd.args(["--color", "never", "--no-config"]).args(args).env_remove("UV_CONFIG_FILE");
    cmd.env("UV_CACHE_DIR", runtime.cache().join("uv")).env("UV_CREDENTIALS_DIR", runtime.cache().join("uv-credentials"));
    match layout::dist() {
        Some(dist) => cmd.env("UV_PYTHON_INSTALL_DIR", dist.python()).env("UV_PYTHON_DOWNLOADS", "never"),
        None => cmd.env("UV_PYTHON_INSTALL_DIR", runtime.cache().join("python")),
    };
    // uv drives a DIFFERENT interpreter: the caller's stdlib kills it with "SRE module mismatch".
    child::EMBEDDED_ONLY.iter().fold(&mut cmd, |cmd, key| cmd.env_remove(key));
    cmd
}

/// Run `cmd` to completion with its output held, or say what could not be done and the last
/// lines the tool printed about it.
pub fn run(cmd: &mut Command, what: &str) -> Result<(), String> {
    let out = cmd.stdin(Stdio::null()).output().map_err(|e| format!("could not {what}: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let said = [&out.stderr, &out.stdout].map(|b| String::from_utf8_lossy(b).into_owned());
    let text = said.iter().find(|t| !t.trim().is_empty()).map(String::as_str).unwrap_or_default();
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let tail = lines[lines.len().saturating_sub(20)..].join("\n");
    Err(format!("could not {what} ({})\n{tail}", out.status).trim_end().to_string())
}

/// Whether `cmd` runs and succeeds, with its output discarded.
pub fn answers(cmd: &mut Command) -> bool {
    cmd.stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

/// What `py` prints for `code`, with the host's Python variables stripped as a child sees them.
pub fn query(py: &Path, code: &str) -> Option<String> {
    let mut cmd = Command::new(py);
    let out = child::EMBEDDED_ONLY.iter().fold(cmd.args(["-c", code]), |cmd, key| cmd.env_remove(key)).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The venv at `venv` on exactly the pinned interpreter, made or remade: a pin that moved
/// re-provisions, and a venv on another python is not this one.
pub fn ensure_venv(venv: &Path, pin: &str) -> Result<PathBuf, String> {
    if let Some(py) = layout::venv_python(venv) {
        let spelled = "import sys,sysconfig;print(sys.version.split()[0]+('t' if sysconfig.get_config_var('Py_GIL_DISABLED') else ''))";
        if query(&py, spelled).as_deref() == Some(pin) {
            return Ok(py);
        }
        let _ = std::fs::remove_dir_all(venv);
    }
    progress::report(format!("Creating a Python {pin} environment"));
    run(uv(["venv", "--managed-python", "--python", pin]).arg(venv), &format!("create {}", venv.display()))?;
    layout::venv_python(venv).ok_or_else(|| format!("`uv venv` left no interpreter in {}", venv.display()))
}

/// What an environment holds of the goofi wheel it was made from, as `goofi-wheel` in it: the
/// wheel's file. A wheel built again is another, so the environment takes it.
fn stamp_of(venv: &Path, wheel: &Path) -> (PathBuf, String) {
    let made_from = format!("{} {:?}", wheel.display(), std::fs::metadata(wheel).and_then(|m| Ok((m.len(), m.modified()?))).ok());
    (venv.join("goofi-wheel"), made_from)
}

/// The two environments of a distribution, from the installs and the wheels beside the program,
/// with no network: a start that finds the stamp of this distribution's wheel does nothing, and
/// any other makes the environment again.
pub fn provision(dist: &layout::Dist) -> Result<(), String> {
    let runtime = layout::runtime();
    for (label, venv, pin) in [("ft", runtime.python_ft(), PYTHON_FT), ("gil", runtime.python_gil(), PYTHON_GIL)] {
        let wheel = wheel_in(&dist.wheels(label))?;
        let (stamp, made_from) = stamp_of(&venv, &wheel);
        if std::fs::read_to_string(&stamp).is_ok_and(|held| held == made_from) {
            continue;
        }
        if venv.exists() {
            std::fs::remove_dir_all(&venv).map_err(|e| format!("{}: {e}", venv.display()))?;
        }
        let py = ensure_venv(&venv, pin)?;
        let mut install = uv(["pip", "install", "--no-index", "--find-links"]);
        run(install.arg(dist.wheels(label)).arg("--python").arg(&py).arg(&wheel), "install the goofi wheel")?;
        std::fs::write(&stamp, made_from).map_err(|e| format!("{}: {e}", stamp.display()))?;
    }
    Ok(())
}

/// Install the goofi wheel in `wheels` into the environment `venv`, unless it holds that wheel.
pub fn install_wheel(venv: &Path, py: &Path, wheels: &Path) -> Result<(), String> {
    let wheel = wheel_in(wheels)?;
    let (stamp, made_from) = stamp_of(venv, &wheel);
    if std::fs::read_to_string(&stamp).is_ok_and(|held| held == made_from) {
        return Ok(());
    }
    progress::report("Installing the goofi wheel");
    run(uv(["pip", "install", "--python"]).arg(py).arg("--reinstall").arg(wheel), "install the goofi wheel")?;
    std::fs::write(&stamp, made_from).map_err(|e| format!("{}: {e}", stamp.display()))
}

/// The goofi wheel in `wheels`.
pub fn wheel_in(wheels: &Path) -> Result<PathBuf, String> {
    std::fs::read_dir(wheels)
        .map_err(|e| format!("{}: {e}", wheels.display()))?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|x| x == "whl") && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("goofi-")))
        .ok_or_else(|| format!("no goofi wheel in {}", wheels.display()))
}

/// The `requirements.txt` files of `dirs`, asked of both interpreters, and those plus every
/// `requirements-gil.txt` (no free-threaded wheel), asked of the subprocess interpreter alone.
pub fn requirement_sets(dirs: &[PathBuf]) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let shared = named_in(dirs, "requirements.txt");
    let gil = shared.iter().cloned().chain(named_in(dirs, "requirements-gil.txt")).collect();
    (shared, gil)
}

fn named_in(dirs: &[PathBuf], file: &str) -> Vec<PathBuf> {
    dirs.iter().map(|d| d.join(file)).filter(|p| p.is_file()).collect()
}

fn pip_install(py: &Path, reqs: &[PathBuf], dry_run: bool) -> Result<Command, String> {
    let mut cmd = uv(["pip", "install", "--python"]);
    cmd.arg(py);
    if dry_run {
        cmd.arg("--dry-run");
    }
    for r in reqs {
        std::fs::read_to_string(r)
            .map_err(|e| format!("cannot read requirements file {} as UTF-8: {e}", r.display()))?;
        cmd.arg("-r").arg(r);
    }
    Ok(cmd)
}

fn names(reqs: &[PathBuf]) -> String {
    reqs.iter().map(|r| r.display().to_string()).collect::<Vec<_>>().join(", ")
}

/// What `py` lacks to satisfy `reqs`, as uv would install it. uv audits site-packages before it
/// resolves anything, so a satisfied set answers in milliseconds and without the network.
pub fn missing_packages(py: &Path, reqs: &[PathBuf]) -> Result<Vec<String>, String> {
    if reqs.is_empty() {
        return Ok(Vec::new());
    }
    let out = pip_install(py, reqs, true)?.output().map_err(|e| format!("could not run uv: {e}"))?;
    let text = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        return Err(format!("uv could not resolve {}: {}", names(reqs), text.trim()));
    }
    // ponytail: reads uv's dry-run listing; a `--format json` on `uv pip install` replaces this.
    Ok(text.lines().filter_map(|l| l.strip_prefix(" + ")).map(str::to_string).collect())
}

/// Install `reqs` into `py`.
pub fn install_packages(py: &Path, reqs: &[PathBuf]) -> Result<(), String> {
    run(&mut pip_install(py, reqs, false)?, &format!("install {}", names(reqs)))
}

/// One digest over `salt` and every file under `roots`, each by its path relative to its root and
/// its bytes, in path order: an artifact built from them is found again by content, not by date.
pub fn tree_digest(salt: &str, roots: &[PathBuf]) -> String {
    fn files(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                files(&path, out);
            } else {
                out.push(path);
            }
        }
    }
    let mut hash = Sha256::new();
    hash.update(salt.as_bytes());
    for root in roots {
        let mut found = Vec::new();
        if root.is_dir() {
            files(root, &mut found);
        } else {
            found.push(root.clone());
        }
        found.sort();
        for path in found {
            let rel = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/");
            hash.update(rel.as_bytes());
            hash.update(std::fs::read(&path).unwrap_or_default());
        }
    }
    format!("{:x}", hash.finalize())
}
