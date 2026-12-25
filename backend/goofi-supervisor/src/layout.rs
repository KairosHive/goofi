//! Where goofi's files live: the HOME the user owns, the RUNTIME goofi curates for itself, the
//! distribution or the checkout the program runs from, and the session (`crate::session`). Each
//! override is read PER CALL, so a child is scoped by its environment alone.

use std::path::{Path, PathBuf};

/// The goofi version a runtime tree is bound to.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Env var naming the directory the `.goofi` home sits in; unset, it is the user's home.
pub const HOME_ENV: &str = "GOOFI_HOME";

pub(crate) fn user_home() -> PathBuf {
    std::env::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

/// The `.goofi` folder: what a user edits and keeps — custom nodes, recordings, plugins, config.
pub fn home() -> PathBuf {
    env_path(HOME_ENV).unwrap_or_else(user_home).join(".goofi")
}

/// The path an environment variable names. One that is set but empty is unset.
fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// The folders of the last patches loaded or saved, newest first: one path per line. The user's,
/// as the patches are, so two goofis with homes of their own keep lists of their own.
pub fn recent_folders() -> PathBuf {
    home().join("recent-folders")
}

/// The private node library: one flat node root the user owns, scanned after every other root
/// and before the patch's own, so a node saved here beats a shipped one and loses to the patch.
pub fn custom_nodes() -> PathBuf {
    home().join("custom")
}

/// Where a recording lands, and where a bare playback name is looked for.
pub fn recordings() -> PathBuf {
    home().join("recordings")
}

/// Where a dead session's autosaved workspace is kept for the user to recover or discard.
pub fn recovery() -> PathBuf {
    home().join("recovery")
}

pub fn config_file() -> PathBuf {
    home().join("config.toml")
}

/// One launchable agent: a display name, the bash command line that starts it, and the flag
/// each launch option becomes — a template whose `{}` takes the value — when the harness has one.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Agent {
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Config {
    #[serde(default)]
    agents: Vec<Agent>,
}

/// The compiled-in TEMPLATE — written once by the serve path when no config exists, so the FILE
/// stays the one owner and a test process never writes into a real home.
pub const DEFAULT_CONFIG: &str = "# goofi — the agents the app can launch, each a bash command line. `model` and `effort`\n\
    # are the flags a launch option becomes, `{}` standing for the value; leave one out and\n\
    # the agent takes no such option.\n\
    [[agents]]\nname = \"claude\"\ncommand = \"claude\"\nmodel = \"--model {}\"\neffort = \"--effort {}\"\n\n\
    [[agents]]\nname = \"codex\"\ncommand = \"codex\"\nmodel = \"-m {}\"\neffort = \"-c model_reasoning_effort={}\"\n\n\
    [[agents]]\nname = \"opencode\"\ncommand = \"opencode\"\nmodel = \"-m {}\"\n";

/// Seed the default config, absent-only — the serve path calls this once at start. Whole or
/// absent, so two first boots cannot tear it for a third reader.
pub fn seed_config() {
    if !config_file().exists() {
        let _ = crate::session::write_whole(&config_file(), DEFAULT_CONFIG);
    }
}

/// The launchable agents: the config file's list. Absent reads as the default; a config that
/// does not parse degrades to the default and answers WHY — it never stops the app.
pub fn agents() -> (Vec<Agent>, Option<String>) {
    let default = || toml::from_str::<Config>(DEFAULT_CONFIG).expect("the template parses").agents;
    match std::fs::read_to_string(config_file()) {
        Err(_) => (default(), None),
        Ok(text) => match toml::from_str::<Config>(&text) {
            Ok(c) => (c.agents, None),
            Err(e) => {
                (default(), Some(format!("{} does not parse: {e}", config_file().display())))
            }
        },
    }
}

/// The checkout this program was built in. Nothing is resolved, so one reached through a symlink
/// stays spelled the way cargo reached it. Cargo builds nothing again for a checkout that moved:
/// `cargo clean` there, or the program still names the old place.
pub fn checkout() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest.ancestors().nth(2).unwrap_or(manifest).to_path_buf()
}

/// The runtime this process uses. A distribution's is the home's `runtime`, and its environments
/// are in itself, beside the Python installs they run. A checkout's is in its `target`, with the
/// build it belongs to. goofi has files in the home and in the distribution or checkout only.
pub fn runtime() -> Runtime {
    let dist = dist();
    let root = match dist {
        Some(_) => home().join("runtime"),
        None => checkout().join("target").join("goofi-runtime"),
    };
    // Absolutised: a generated crate names the SDK by path, and cargo resolves that against the
    // crate's own directory.
    let root = std::path::absolute(&root).unwrap_or(root);
    let envs = dist.map_or_else(|| root.join(VERSION).join("python"), |dist| dist.root.join("envs"));
    Runtime { root, envs }
}

/// A distribution: one directory with the program and every tool that goofi runs
/// (`goofi-init dist` writes one).
#[derive(Clone, Debug)]
pub struct Dist {
    root: PathBuf,
}

impl Dist {
    pub fn at(root: &Path) -> Self {
        Dist { root: root.to_path_buf() }
    }

    /// `rustc` with its standard library, and `uv`, both in its `bin`. They are not beside the
    /// program: its directory leads the PATH of an agent's shell.
    pub fn toolchain(&self) -> PathBuf {
        self.root.join("toolchain")
    }

    /// The SDK crates a node compiles against, and the `tag` of the runtime library they are of.
    pub fn sdk(&self) -> PathBuf {
        self.root.join("sdk")
    }

    /// The Python installs, each under the name uv gave it.
    pub fn python(&self) -> PathBuf {
        self.root.join("python")
    }

    /// The goofi wheel for interpreter `label`, and the wheels it needs.
    pub fn wheels(&self, label: &str) -> PathBuf {
        self.root.join("wheels").join(label)
    }

    /// The node bundles, as the checkout names them.
    pub fn bundles(&self) -> PathBuf {
        self.root.join("node-bundles")
    }

    /// The runtime library and the objects of the bundles' Rust nodes, laid out as a runtime's
    /// `build` is.
    pub fn build(&self) -> PathBuf {
        self.root.join("build")
    }
}

/// The shipped node bundles, one folder each, sorted.
pub fn bundle_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(bundles()).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    dirs.sort();
    dirs
}

/// Where the shipped node bundles are: the distribution's, else the checkout's.
pub fn bundles() -> PathBuf {
    dist().map_or_else(|| checkout().join("node-bundles"), |dist| dist.bundles())
}

/// The distribution this program runs from: its own directory, when the toolchain lies beside
/// it. A development build has none, and asks the machine for its tools.
pub fn dist() -> Option<Dist> {
    let exe = std::env::current_exe().ok()?;
    // Through a link to the program, to where it lies. Windows names the file itself.
    let exe = if cfg!(unix) { exe.canonicalize().ok()? } else { exe };
    let dist = Dist::at(exe.parent()?);
    dist.toolchain().is_dir().then_some(dist)
}

/// A program goofi runs. A distribution holds `rustc` and `uv`, and those are never the
/// machine's. It has no use for a build tool (`cargo`, `npm`), and it holds no `ffmpeg`: a video
/// recording asks the machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Cargo,
    Rustc,
    Uv,
    Npm,
    Ffmpeg,
}

/// The program to run for `tool`. Windows needs npm's `.cmd` shim by name.
pub fn tool(tool: Tool) -> PathBuf {
    let (name, suffix) = match tool {
        Tool::Cargo => ("cargo", std::env::consts::EXE_SUFFIX),
        Tool::Rustc => ("rustc", std::env::consts::EXE_SUFFIX),
        Tool::Uv => ("uv", std::env::consts::EXE_SUFFIX),
        Tool::Npm => ("npm", if cfg!(windows) { ".cmd" } else { "" }),
        Tool::Ffmpeg => ("ffmpeg", std::env::consts::EXE_SUFFIX),
    };
    let file = PathBuf::from(format!("{name}{suffix}"));
    match (dist(), tool) {
        (Some(dist), Tool::Rustc | Tool::Uv) => dist.toolchain().join("bin").join(file),
        // `CARGO` is what `cargo run` hands a goofi it started: the toolchain's own cargo, which a
        // bare name on PATH may not resolve to.
        (_, Tool::Cargo) => std::env::var_os("CARGO").map(PathBuf::from).unwrap_or(file),
        _ => file,
    }
}

/// Where the machine holds `tool`: the first directory of PATH with the program.
pub fn on_path(tool: Tool) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|dir| dir.join(self::tool(tool))).find(|p| p.is_file())
}

/// A command running `tool`, with no arguments yet.
pub fn command(tool: Tool) -> std::process::Command {
    std::process::Command::new(self::tool(tool))
}

/// Everything goofi keeps for itself, bound to one version: build caches and the interpreters,
/// which a distribution keeps in itself. Only `cache/` outlives a version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Runtime {
    root: PathBuf,
    envs: PathBuf,
}

impl Runtime {
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// This version's tree, removed whole once another version boots and no session runs on it.
    pub fn versioned(&self) -> PathBuf {
        self.root.join(VERSION)
    }

    /// The free-threaded venv the embedded interpreter is linked against, and the probe runs on.
    pub fn python_ft(&self) -> PathBuf {
        self.envs.join("ft")
    }

    /// The GIL venv the subprocess tier runs on: for packages that are not free-threading-safe.
    pub fn python_gil(&self) -> PathBuf {
        self.envs.join("gil")
    }

    /// The extracted SDK, the generated crates, one shared cargo target, every artifact, the
    /// probe memos, the VST3 scans and the plugin caches.
    pub fn build(&self) -> PathBuf {
        self.versioned().join("build")
    }

    /// What every version shares: the uv cache and the Python installs.
    pub fn cache(&self) -> PathBuf {
        self.root.join("cache")
    }

    /// Whether an entry of the root is another version's tree: not this version's, and not the
    /// cache every version shares.
    pub fn is_other_version(&self, name: &std::ffi::OsStr) -> bool {
        name != VERSION && name != "cache"
    }
}

/// Where a venv keeps its interpreter, asked by presence rather than by platform. UNRESOLVED:
/// on unix that symlink points at the base install, which has no `goofi` wheel.
pub fn venv_python(venv: &Path) -> Option<PathBuf> {
    ["bin/python", "Scripts/python.exe"].into_iter().map(|rel| venv.join(rel)).find(|p| p.is_file())
}

/// A venv's `site-packages`. The Python version is FOUND, never named, so it cannot go stale
/// when the pinned one moves.
pub fn site_packages(venv: &Path) -> Option<PathBuf> {
    let flat = venv.join("Lib").join("site-packages");
    if flat.is_dir() {
        return Some(flat);
    }
    let mut found: Vec<PathBuf> = std::fs::read_dir(venv.join("lib"))
        .ok()?
        .flatten()
        .map(|e| e.path().join("site-packages"))
        .filter(|p| p.is_dir())
        .collect();
    // Sorted so a venv that somehow holds two answers gives a stable one.
    found.sort();
    found.pop()
}

/// The home of the embedded interpreter: `PYTHONHOME` where the user set it, else the base
/// install of the free-threaded venv.
pub fn python_home() -> Option<PathBuf> {
    env_path("PYTHONHOME").or_else(|| venv_prefix(&runtime().python_ft()))
}

/// The base install a venv runs from — its `PYTHONHOME` — read from `pyvenv.cfg`, whose `home`
/// is the base's `bin` on unix and the base itself on Windows.
pub fn venv_prefix(venv: &Path) -> Option<PathBuf> {
    let cfg = std::fs::read_to_string(venv.join("pyvenv.cfg")).ok()?;
    let home = cfg.lines().find_map(|l| l.split_once('=').filter(|(k, _)| k.trim() == "home").map(|(_, v)| v.trim()))?;
    let home = PathBuf::from(home);
    if home.file_name().is_some_and(|n| n == "bin") {
        home.parent().map(Path::to_path_buf)
    } else {
        Some(home)
    }
}
