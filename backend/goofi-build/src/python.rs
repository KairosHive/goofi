//! goofi's Python environments ([`PythonEnv`]): each a venv uv makes on a pinned interpreter. One
//! path makes, fills, lists and wipes them all: the build of a checkout, the start of a
//! distribution and the `env` ops call it.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use goofi_supervisor::layout::{self, PythonEnv, Tool};
use goofi_supervisor::{child, progress};

/// The interpreter of `env`, in uv's spelling. The expressions' is free-threaded, the one the
/// program embeds, and `.cargo/pyo3.cfg` describes it to pyo3. The nodes' has the GIL, which
/// every package has a wheel for. Windows takes the Foundation's builds ([`foundation`]), and
/// its last build of 3.12 is 3.12.10.
pub fn pin(env: PythonEnv) -> &'static str {
    match env {
        PythonEnv::Expressions => "3.14.6t",
        PythonEnv::Nodes if cfg!(windows) => "3.12.10",
        PythonEnv::Nodes => "3.12.13",
    }
}

/// The Python `pin` that the Python Software Foundation builds for Windows, or `None` where uv
/// fetches the Python. Smart App Control runs the Foundation's files, which carry its signature,
/// and no file of a Python that uv fetches. It is the Foundation's package of NuGet, unpacked
/// among the runtime's Pythons and moved to its place whole.
fn foundation(pin: &str) -> Result<Option<PathBuf>, String> {
    if !cfg!(windows) {
        return Ok(None);
    }
    let installs = layout::runtime().python_installs();
    let (install, archive, unpacked) = (installs.join(pin), installs.join(format!("{pin}.zip")), installs.join(format!("{pin}.new")));
    if !install.join("python.exe").is_file() {
        progress::report(format!("Fetching Python {pin}"));
        let io = |e: std::io::Error| format!("{}: {e}", install.display());
        // What a fetch before this one left, and an install that lost its interpreter.
        let _ = (std::fs::remove_dir_all(&unpacked), std::fs::remove_dir_all(&install));
        std::fs::create_dir_all(&unpacked).map_err(io)?;
        let (package, version) = pin.strip_suffix('t').map_or(("python", pin), |version| ("python-freethreaded", version));
        let url = format!("https://api.nuget.org/v3-flatcontainer/{package}/{version}/{package}.{version}.nupkg");
        run(layout::command(Tool::Curl).args(["-fsSL", "-o"]).arg(&archive).arg(url), &format!("fetch Python {pin}"))?;
        run(layout::command(Tool::Tar).arg("-xf").arg(&archive).arg("-C").arg(&unpacked).arg("tools"), &format!("unpack Python {pin}"))?;
        std::fs::rename(unpacked.join("tools"), &install).and_then(|()| std::fs::remove_dir(&unpacked)).and_then(|()| std::fs::remove_file(&archive)).map_err(io)?;
    }
    Ok(Some(install.join("python.exe")))
}

/// The wheels of a distribution that holds numpy's: the one for Windows, where the release
/// signs numpy's files.
fn own_wheels() -> Option<PathBuf> {
    let numpy = |wheels: &PathBuf| std::fs::read_dir(wheels).is_ok_and(|mut held| held.any(|file| file.is_ok_and(|file| file.file_name().to_string_lossy().starts_with("numpy-"))));
    layout::dist().map(|dist| dist.wheels()).filter(numpy)
}

/// `uv pip install` into `py` of what goofi itself runs on. A distribution with [`own_wheels`]
/// takes every package from them and none from an index.
fn install_own(py: &Path) -> Command {
    let mut cmd = uv(["pip", "install", "--python"]);
    cmd.arg(py);
    if let Some(wheels) = own_wheels() {
        cmd.arg("--no-index").arg("--find-links").arg(wheels);
    }
    cmd
}

/// What an expression reads besides the standard library. A node's environment takes numpy as
/// the goofi wheel's dependency.
const NUMPY: &str = "numpy>=2,<3";

/// `uv` with the runtime's own cache, credentials and Python installs, before the caller's
/// arguments: it writes nothing where a uv of the user keeps its state. The listing a dry run
/// parses must be plain, so colour is off; the caller's config is not read, and the machine's
/// fetch settings (the other `UV_*` variables) are.
pub fn uv<'a>(args: impl IntoIterator<Item = &'a str>) -> Command {
    let runtime = layout::runtime();
    let mut cmd = layout::command(Tool::Uv);
    cmd.args(["--color", "never", "--no-config"]).args(args).env_remove("UV_CONFIG_FILE");
    cmd.env("UV_CACHE_DIR", runtime.cache().join("uv")).env("UV_CREDENTIALS_DIR", runtime.cache().join("uv-credentials"));
    cmd.env("UV_PYTHON_INSTALL_DIR", runtime.python_installs());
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

/// What `py` prints for `code`, with the host's Python variables stripped as a child sees them.
pub fn query(py: &Path, code: &str) -> Option<String> {
    let mut cmd = Command::new(py);
    let out = child::EMBEDDED_ONLY.iter().fold(cmd.args(["-c", code]), |cmd, key| cmd.env_remove(key)).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// What `env list` says of `env`: where it is, the variable that names the place, the
/// interpreter it is made on, and whether it is there.
pub fn describe(env: PythonEnv) -> serde_json::Value {
    let path = layout::runtime().python(env);
    serde_json::json!({ "name": env.name(), "path": path, "variable": env.variable(), "python": pin(env), "made": layout::venv_python(&path).is_some() })
}

/// The interpreter of `env` as it stands, or why there is none.
pub fn interpreter(env: PythonEnv) -> Result<PathBuf, String> {
    let venv = layout::runtime().python(env);
    layout::venv_python(&venv).ok_or_else(|| format!("no interpreter in {}: make the environment with `goofi env create {}`", venv.display(), env.name()))
}

/// The environment `env`, from nothing and again with no effect: a venv on exactly its pinned
/// interpreter, with what it is made to hold. That is numpy for the expressions, and for the
/// nodes the goofi wheel, a distribution's own or built from the checkout. One that goofi made
/// is made again when its interpreter is gone or is not the pinned one; what goofi did not make
/// stays, and two environments at one place are refused. The interpreter is fetched, and the
/// packages that no distribution holds, so the making needs the network. Answers the interpreter.
pub fn ensure(env: PythonEnv) -> Result<PathBuf, String> {
    let (runtime, pin) = (layout::runtime(), pin(env));
    let venv = runtime.python(env);
    if let Some(other) = PythonEnv::ALL.into_iter().find(|other| *other != env && runtime.python(*other) == venv) {
        return Err(format!("{} and {} name one place, {}: each environment has its own", env.variable(), other.variable(), venv.display()));
    }
    let spelled = "import sys,sysconfig;print(sys.version.split()[0]+('t' if sysconfig.get_config_var('Py_GIL_DISABLED') else ''))";
    let held = layout::venv_python(&venv).filter(|py| query(py, spelled).as_deref() == Some(pin));
    let py = match held {
        Some(py) => py,
        None => {
            if own(&venv) {
                wipe(env)?;
            } else if holds(&venv) {
                return Err(kept(env, &venv));
            }
            progress::report(format!("Creating the Python {pin} environment for {}", env.name()));
            let mut make = uv(["venv"]);
            match foundation(pin)? {
                Some(python) => make.arg("--python").arg(python),
                None => make.args(["--managed-python", "--python", pin]),
            };
            run(make.arg(&venv), &format!("create {}", venv.display()))?;
            layout::venv_python(&venv).ok_or_else(|| format!("`uv venv` left no interpreter in {}", venv.display()))?
        }
    };
    match env {
        // uv answers a satisfied requirement without the network.
        PythonEnv::Expressions => run(install_own(&py).arg(NUMPY), "install numpy into expressions")?,
        PythonEnv::Nodes => {
            let wheels = match layout::dist() {
                Some(dist) => dist.wheels(),
                None => crate::provision::ensure_wheel(&py)?,
            };
            install_wheel(&venv, &py, &wheel_in(&wheels)?)?;
        }
    }
    Ok(py)
}

/// [`ensure`], and for the nodes the packages that the node bundles name: what a build of a
/// checkout and `env create` make with nobody to ask.
pub fn create(env: PythonEnv) -> Result<(), String> {
    let py = ensure(env)?;
    let requirements = requirements(&layout::bundle_dirs());
    if env == PythonEnv::Nodes && !requirements.is_empty() {
        // At every run, never gated on presence: uv answers a satisfied list in milliseconds.
        progress::report("Installing the node bundles' packages");
        install_packages(&py, &requirements)?;
    }
    Ok(())
}

/// Bring `packages` of `env` to the newest version their requirements allow, or with none
/// everything [`create`] makes it hold.
pub fn update(env: PythonEnv, packages: &[String]) -> Result<(), String> {
    match (packages.is_empty(), env) {
        (false, _) => install(env, packages, true),
        (true, PythonEnv::Expressions) => run(install_own(&interpreter(env)?).args(["--upgrade", NUMPY]), "update numpy in expressions"),
        (true, PythonEnv::Nodes) => {
            let py = interpreter(env)?;
            // The numpy of a distribution's own wheels stays: an index has no signed one.
            let numpy = match own_wheels() {
                Some(_) => format!("numpy=={}", query(&py, "import numpy;print(numpy.__version__)").ok_or("the nodes' environment holds no numpy")?),
                None => NUMPY.to_string(),
            };
            run(pip_install(&py, &requirements(&layout::bundle_dirs()), false)?.args(["--upgrade", &numpy]), "update the nodes' packages")
        }
    }
}

/// Whether goofi made what is at `venv`, which is then goofi's to remove: a place among its
/// own environments, or an environment on a Python that goofi fetched.
fn own(venv: &Path) -> bool {
    let runtime = layout::runtime();
    venv.parent() == Some(&runtime.versioned().join("python")) || layout::venv_prefix(venv).is_some_and(|python| python.starts_with(runtime.python_installs()))
}

/// Why what goofi did not make stays at the place that the variable of `env` names.
fn kept(env: PythonEnv, venv: &Path) -> String {
    let (at, variable) = (venv.display(), env.variable());
    match venv.join("pyvenv.cfg").is_file() {
        true => format!("{at} is a Python environment that this goofi did not make: remove it, as `goofi env wipe {}` does, or name another place in {variable}", env.name()),
        false => format!("{at} holds files and is no Python environment: goofi does not remove it. Name an empty place in {variable}"),
    }
}

fn holds(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|mut held| held.next().is_some())
}

/// Remove `env` whole; [`ensure`] makes it again. Its variable can name any directory, so
/// one that holds files and is neither an environment nor goofi's own is refused.
pub fn wipe(env: PythonEnv) -> Result<(), String> {
    let venv = layout::runtime().python(env);
    if !own(&venv) && !venv.join("pyvenv.cfg").is_file() && holds(&venv) {
        return Err(kept(env, &venv));
    }
    match std::fs::remove_dir_all(&venv) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", venv.display())),
        _ => Ok(()),
    }
}

/// Install `packages` into `env`, each as `uv pip install` spells one; with `upgrade`, to the
/// newest version its requirement allows.
pub fn install(env: PythonEnv, packages: &[String], upgrade: bool) -> Result<(), String> {
    if packages.is_empty() {
        return Err("name at least one package".into());
    }
    let mut cmd = uv(["pip", "install", "--python"]);
    cmd.arg(interpreter(env)?).args(upgrade.then_some("--upgrade")).args(packages);
    run(&mut cmd, &format!("install {} into {}", packages.join(", "), env.name()))
}

/// What `env` holds, as uv lists it: `[{name, version}]`, and with `outdated` only what has a
/// newer version, with `latest_version` (asked of the index).
pub fn packages(env: PythonEnv, outdated: bool) -> Result<serde_json::Value, String> {
    let mut cmd = uv(["pip", "list", "--format", "json", "--python"]);
    cmd.arg(interpreter(env)?).args(outdated.then_some("--outdated"));
    let out = cmd.stdin(Stdio::null()).output().map_err(|e| format!("could not run uv: {e}"))?;
    if !out.status.success() {
        return Err(format!("uv could not list {}: {}", env.name(), String::from_utf8_lossy(&out.stderr).trim()));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("uv's list of {}: {e}", env.name()))
}

/// What an environment holds of the goofi wheel it was made from, as `goofi-wheel` in it: the
/// wheel's file. A wheel built again is another, so the environment takes it.
fn install_wheel(venv: &Path, py: &Path, wheel: &Path) -> Result<(), String> {
    let made_from = format!("{} {:?}", wheel.display(), std::fs::metadata(wheel).and_then(|m| Ok((m.len(), m.modified()?))).ok());
    let stamp = venv.join("goofi-wheel");
    if std::fs::read_to_string(&stamp).is_ok_and(|held| held == made_from) {
        return Ok(());
    }
    progress::report("Installing the goofi wheel");
    run(install_own(py).arg("--reinstall").arg(wheel), "install the goofi wheel")?;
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

/// The `requirements.txt` file of each of `dirs` that has one: what its nodes import.
pub fn requirements(dirs: &[PathBuf]) -> Vec<PathBuf> {
    dirs.iter().map(|d| d.join("requirements.txt")).filter(|p| p.is_file()).collect()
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
