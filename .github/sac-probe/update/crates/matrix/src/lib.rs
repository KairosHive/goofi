//! The kill-point matrix of the update prototype. One program, the same on every OS.
//!
//! A case makes an install root, drives the real launcher and the real stand-in version (both
//! built with the `faults` feature), kills a process at one named point, starts goofi again and
//! reads the settled state. The rule that every case holds:
//!
//! - the old version is current and its tree is whole, or the new version is current and both
//!   trees are whole; `current` never names a missing tree;
//! - a version that answered a request is the current version after the next start;
//! - nothing waits: no pending record, no ready mark, nothing in staging.
//!
//! A BROKEN case switches one defect on (`GOOFI_UPDATE_BREAK`) and must fail: it shows that the
//! case can see the loss. A case that needs no hook of round 12 also runs against the build of
//! the protocol before it (`--base`), where it must fail.
//!
//! A case that starts goofi as an icon does (`From::Icon`) gives the launcher no terminal and
//! no output stream. What its user sees is what the program that stands for the default browser
//! was asked to open, and what that program read there; what goofi told the user in the native
//! way of the system when the browser did not open; and on Windows every window that appeared.
//! The icon entry itself (`goofi-open`) has a case of its own, and a case types the commands
//! of goofi in the shell of the system, on a terminal, as a user does.

pub mod os;

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use goofi_update::layout::{exe, ROOT_ENV};
use goofi_update::update::{faults, PORT_WAIT, PROGRAM, URL_ENV};
use goofi_update::{Root, REFUSED};
use serde_json::Value;

use os::Stop;

/// How long a case waits for a state before it fails.
const WAIT: Duration = Duration::from_secs(60);
const KILL: &str = "GOOFI_UPDATE_KILL_AT";
const FAIL: &str = "GOOFI_UPDATE_FAIL_AT";
const BREAK: &str = "GOOFI_UPDATE_BREAK";
const HOLD: &str = "GOOFI_UPDATE_HOLD_AT";
const HOLD_FILE: &str = "GOOFI_UPDATE_HOLD_FILE";
const TRACE: &str = "GOOFI_UPDATE_TRACE";
const PORT_WAIT_MS: &str = "GOOFI_PORT_WAIT_MS";
const TRIAL_SECONDS: &str = "GOOFI_TRIAL_SECONDS";
const SLOW: &str = "GOOFI_UPDATE_SLOW_AT";
const SLOW_MS: &str = "GOOFI_UPDATE_SLOW_MS";
/// The program that stands for the default browser, and the file in which it writes what it
/// was asked to open.
const OPEN_WITH: &str = "GOOFI_OPEN_WITH";
const OPEN_LOG: &str = "GOOFI_OPEN_LOG";
/// With this, the program that stands for the browser ends with a failure and reads nothing.
const OPEN_FAILS: &str = "GOOFI_OPEN_FAILS";
/// The file in which goofi writes what it told the user in the native way, and after how many
/// seconds such a message closes by itself where the system can do that (macOS).
const TELL_LOG: &str = "GOOFI_TELL_LOG";
const TELL_SECONDS: &str = "GOOFI_TELL_SECONDS";
/// How long a case waits for goofi to tell the user that the browser did not open.
const TOLD: Duration = Duration::from_secs(15);
/// How long the cleanup after a commit may take, once the wanted version serves and nothing
/// waits, before a case says that the root is wrong.
const CLEANUP: Duration = Duration::from_secs(10);
/// How long the program that stands for the browser may take to write what it read, after the
/// process that showed it a page ended.
const READ: Duration = Duration::from_secs(3);
/// The tree that the cost of a durable apply is measured with. It has the number of files, the
/// sizes and the number of directories of the largest component of a release, the Zig toolchain
/// (0.17.1: 19540 files, 375.7 MB, 1282 directories). The files of that tree, in the order of
/// their sizes, are forty groups of the same number: `BIG_SIZES` is the mean size of each group,
/// and the tree has `BIG_GROUP` files of each. One file of the last group is the compiler
/// (`BIG_LARGEST`); the others of that group share the rest of its bytes.
const BIG_SIZES: [u64; 40] = [
    29, 80, 93, 113, 145, 173, 206, 251, 311, 382, 466, 569, 695, 850, 991, 1149, 1330, 1515, 1701, 1897, 2087, 2274, 2454, 2668, 2923, 3208, 3551, 3907, 4320, 4812, 5444, 6277, 7341, 8613,
    10379, 12778, 16896, 24411, 41997, 589_192,
];
const BIG_GROUP: usize = 500;
const BIG_LARGEST: u64 = 185_530_576;
const BIG_DIRS: usize = 1280;
const BIG_FILES: usize = BIG_SIZES.len() * BIG_GROUP;

/// Write the tree of `BIG_FILES` files under `tree`. The content is text of sixteen symbols, so
/// that the archive is about half of the tree, as an archive of programs and sources is.
fn big_tree(tree: &Path) -> std::io::Result<()> {
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let block: Vec<u8> = (0..1 << 20).map(|_| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        b"0123456789abcdef"[(state >> 60) as usize]
    }).collect();
    for dir in 0..BIG_DIRS {
        fs::create_dir_all(tree.join("lib").join(format!("{:02}", dir / 32)).join(format!("{:02}", dir % 32)))?;
    }
    let last = BIG_SIZES.len() - 1;
    let rest = (BIG_SIZES[last] * BIG_GROUP as u64 - BIG_LARGEST) / (BIG_GROUP as u64 - 1);
    for n in 0..BIG_FILES {
        let size = match (n / BIG_GROUP, n % BIG_GROUP) {
            (group, 0) if group == last => BIG_LARGEST,
            (group, _) if group == last => rest,
            (group, _) => BIG_SIZES[group],
        };
        let dir = n % BIG_DIRS;
        let mut file = File::create(tree.join("lib").join(format!("{:02}", dir / 32)).join(format!("{:02}", dir % 32)).join(format!("{n:05}.zig")))?;
        let mut left = size as usize;
        let mut at = (n * 7919) % block.len();
        while left > 0 {
            let take = left.min(block.len() - at);
            file.write_all(&block[at..at + take])?;
            left -= take;
            at = 0;
        }
    }
    Ok(())
}
const V1: &str = "1.0.0";
const V2: &str = "2.0.0";
const V3: &str = "3.0.0";

/// The programs of one build.
#[derive(Clone)]
pub struct Bins {
    pub launcher: PathBuf,
    pub app: PathBuf,
    pub mkrelease: PathBuf,
    /// The icon entry. A build before round 14 has none; no case for that build needs it.
    pub entry: Option<PathBuf>,
}

impl Bins {
    /// The programs in a cargo output directory.
    pub fn in_dir(dir: &Path) -> Result<Bins, String> {
        let entry = Some(dir.join(exe("goofi-open"))).filter(|entry| entry.is_file());
        let bins = Bins { launcher: dir.join(exe("goofi")), app: dir.join(exe(PROGRAM)), mkrelease: dir.join(exe("mkrelease")), entry };
        if let Some(missing) = [&bins.launcher, &bins.app, &bins.mkrelease].into_iter().find(|p| !p.is_file()) {
            return Err(format!("{} is missing; build the launcher, the app and mkrelease with the `faults` feature", missing.display()));
        }
        Ok(bins)
    }
}

/// The releases that the cases install, published as `file://` manifests.
pub struct World {
    dir: PathBuf,
    bins: Bins,
    cases: AtomicU32,
    /// The port of every case that ended, held, and when the last one was taken.
    plugs: Mutex<(Vec<TcpListener>, Option<Instant>)>,
}

impl Drop for World {
    fn drop(&mut self) {
        self.rest();
    }
}

fn file_url(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    format!("file://{}{text}", if text.starts_with('/') { "" } else { "/" })
}

impl World {
    /// Make the releases under `dir` with the release key `key`: `v1`, `v2`, `v3`, `v2bad`, a
    /// 2.0.0 that ends at its start, and `v2own`, a 2.0.0 that takes a stop request itself. With
    /// `big`, also `v2big`: a 2.0.0 of `BIG_FILES` files more.
    pub fn new(dir: &Path, bins: &Bins, key: &Path, big: bool) -> Result<World, String> {
        let _ = fs::remove_dir_all(dir);
        fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        let dir = fs::canonicalize(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        // Windows: the long form `\\?\C:\x` is no path for a `file://` URL.
        let dir = PathBuf::from(dir.to_string_lossy().trim_start_matches(r"\\?\"));
        let world = World { dir, bins: bins.clone(), cases: AtomicU32::new(0), plugs: Mutex::new((Vec::new(), None)) };
        let big = big.then_some(("v2big", V2, None));
        for (name, version, behaviour) in [("v1", V1, None), ("v2", V2, None), ("v3", V3, None), ("v2bad", V2, Some(r#"{"exit_at_start": 3}"#)), ("v2own", V2, Some(r#"{"takes_stop": true}"#))].into_iter().chain(big) {
            let tree = world.dir.join(format!("tree-{name}"));
            let io = |e: std::io::Error| format!("make the tree of {name}: {e}");
            fs::create_dir_all(&tree).map_err(io)?;
            if name == "v2big" {
                big_tree(&tree).map_err(io)?;
            }
            fs::copy(&bins.app, tree.join(exe(PROGRAM))).map_err(io)?;
            fs::write(tree.join("asset.txt"), format!("asset of {version}\n")).map_err(io)?;
            if let Some(behaviour) = behaviour {
                fs::write(tree.join("behaviour.json"), behaviour).map_err(io)?;
            }
            let mut release = Command::new(&bins.mkrelease);
            release.arg("release").arg("--key").arg(key).arg("--dist").arg(world.dir.join(format!("dist-{name}")));
            let done = release.args(["--version", version]).arg("--tree").arg(&tree).output().map_err(|e| format!("mkrelease: {e}"))?;
            if !done.status.success() {
                return Err(format!("mkrelease {name}: {}", String::from_utf8_lossy(&done.stderr)));
            }
        }
        Ok(world)
    }

    fn url(&self, release: &str) -> String {
        file_url(&self.dir.join(format!("dist-{release}")).join("manifest.json"))
    }

    /// A case can end while a version waits for its port: that process has no record yet, so
    /// the case cannot name it. The port of an ended case stays held, so that process never
    /// serves: it ends when its wait ends. This waits that long, once.
    fn rest(&self) {
        let last = self.plugs.lock().ok().and_then(|mut plugs| plugs.1.take());
        if let Some(left) = last.and_then(|at| (at + PORT_WAIT + Duration::from_secs(1)).checked_duration_since(Instant::now())) {
            std::thread::sleep(left);
        }
    }

    /// The processes on this machine whose program is one of this world: a launcher of the
    /// build, a version in an install root of a case. After the cases there must be none.
    pub fn left(&self) -> Vec<String> {
        self.rest();
        let mine = [self.dir.as_path(), self.bins.launcher.as_path()];
        mine.into_iter().flat_map(running_from).map(|(pid, program)| format!("{pid} {program}")).collect()
    }
}

/// The processes whose program file, or command line, has `path` in it.
fn running_from(path: &Path) -> Vec<(u32, String)> {
    // One spelling for a path: Windows names a file with either slash and in either case.
    let spell = |path: &str| path.replace('\\', "/").to_lowercase();
    let path = spell(&path.to_string_lossy());
    os::programs().into_iter().filter(|(_, program)| spell(program).contains(&path)).collect()
}

/// Where a launcher of a case starts.
#[derive(Clone, Copy, PartialEq)]
enum From {
    /// In the session of the test program, with its output in the log of the case.
    Here,
    /// In a terminal session of its own, so that the case can give it this stop request.
    Terminal(Stop),
    /// As an icon starts it: no terminal, no console, no output stream.
    Icon,
    /// As an icon starts it, with the opener of the system in place of the program that stands
    /// for the browser, and with its output in the log: for an observation, never for a case.
    Desktop,
    /// The program that the icon of this system starts, as the system starts it: the entry
    /// `goofi-open` on Windows and macOS, `goofi open` on Linux (its desktop entry). No output.
    Entry,
}

/// One case: its install root, its port, and the processes it started.
struct Run<'a> {
    world: &'a World,
    dir: PathBuf,
    root: Root,
    port: u16,
    /// The defect that is switched on for every process of the case.
    breaks: Option<&'static str>,
    launchers: Vec<Child>,
    /// Every version that answered a request.
    served: BTreeSet<String>,
}

impl Drop for Run<'_> {
    fn drop(&mut self) {
        if let (Some(port), Ok(mut plugs)) = (self.halt(), self.world.plugs.lock()) {
            plugs.0.push(port);
            plugs.1 = Some(Instant::now());
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl<'a> Run<'a> {
    fn new(world: &'a World, breaks: Option<&'static str>) -> Result<Run<'a>, String> {
        let dir = world.dir.join(format!("case-{}", world.cases.fetch_add(1, Ordering::Relaxed)));
        let root = Root::at(dir.join("root"));
        fs::create_dir_all(root.dir()).map_err(|e| format!("create {}: {e}", root.dir().display()))?;
        fs::write(root.dir().join("install.json"), r#"{"manager": "self", "channel": "stable"}"#).map_err(|e| format!("write the receipt: {e}"))?;
        let port = TcpListener::bind(("127.0.0.1", 0)).and_then(|l| l.local_addr()).map_err(|e| format!("find a free port: {e}"))?.port();
        Ok(Run { world, dir, root, port, breaks, launchers: Vec::new(), served: BTreeSet::new() })
    }

    /// A command of this install that reads its updates from `release`, with no fault but the
    /// case's defect.
    fn command(&self, program: &Path, release: &str) -> Command {
        let mut command = Command::new(program);
        command.stdin(Stdio::null());
        self.dressed(command, release)
    }

    /// `command` with the install root and the release of this case, and with no fault of the
    /// environment of this program.
    fn dressed(&self, mut command: Command, release: &str) -> Command {
        for name in [KILL, FAIL, BREAK, HOLD, HOLD_FILE, TRACE, PORT_WAIT_MS, TRIAL_SECONDS, SLOW, SLOW_MS, OPEN_WITH, OPEN_FAILS, TELL_LOG, TELL_SECONDS, "GOOFI_UPDATE_READY_OWNER", "GOOFI_PAGE_SHOWN"] {
            command.env_remove(name);
        }
        command.envs(self.environment(release));
        command
    }

    /// The environment of every process of this case: the install root, the release, the
    /// program that stands for the browser, the log of what goofi told the user, the defect.
    fn environment(&self, release: &str) -> Vec<(String, String)> {
        let text = |path: &Path| path.to_string_lossy().into_owned();
        let mut all = vec![(ROOT_ENV.to_string(), text(self.root.dir())), (URL_ENV.to_string(), self.world.url(release))];
        // No case asks the browser of the machine: this program stands for it.
        if let Some(helper) = os::helper() {
            all.extend([(OPEN_WITH.to_string(), text(helper)), (OPEN_LOG.to_string(), text(&self.dir.join("opened")))]);
        }
        all.extend([(TELL_LOG.to_string(), text(&self.dir.join("told"))), (TELL_SECONDS.to_string(), "3".to_string())]);
        all.extend(self.breaks.map(|breaks| (BREAK.to_string(), breaks.to_string())));
        all
    }

    /// The first install: 1.0.0 is current.
    fn install(&self) -> Result<(), String> {
        let done = self.command(&self.world.bins.launcher, "v1").args(["--install", "--version", V1]).output().map_err(|e| format!("start the launcher: {e}"))?;
        match done.status.success() {
            true => Ok(()),
            false => Err(format!("install: {}", String::from_utf8_lossy(&done.stderr))),
        }
    }

    /// `goofi update apply` by the installed version `running`: stage `release` and name it.
    fn apply(&self, running: &str, release: &str) -> Result<(), String> {
        self.apply_with(running, release, &[])
    }

    fn apply_with(&self, running: &str, release: &str, faults: &[(&str, &OsStr)]) -> Result<(), String> {
        let done = self.command(&self.root.version(running).join(exe(PROGRAM)), release).args(["update", "apply"]).envs(faults.iter().copied()).output().map_err(|e| format!("start version {running}: {e}"))?;
        let said = String::from_utf8_lossy(&done.stdout).trim().to_string();
        match serde_json::from_str::<Value>(&said).is_ok_and(|v| v["ok"] == Value::Bool(true)) {
            true => Ok(()),
            false => Err(format!("apply {release}: `{said}` {}", String::from_utf8_lossy(&done.stderr))),
        }
    }

    fn log_path(&self, launcher: usize) -> PathBuf {
        self.dir.join(format!("launcher-{launcher}.log"))
    }

    fn log(&self, launcher: usize) -> String {
        fs::read(self.log_path(launcher)).map(|b| String::from_utf8_lossy(&b).trim().replace('\n', " / ")).unwrap_or_default()
    }

    /// A serve start of the launcher, with `faults` in its environment and in that of every
    /// version it starts. Answers its number.
    fn serve(&mut self, release: &str, faults: &[(&str, &str)]) -> Result<usize, String> {
        let port = self.port.to_string();
        self.launch(release, &["--port", &port], faults, From::Here)
    }

    /// The same in a terminal session of its own, so that the case can give it `stop`.
    fn serve_apart(&mut self, release: &str, faults: &[(&str, &str)], stop: Stop) -> Result<usize, String> {
        let port = self.port.to_string();
        self.launch(release, &["--port", &port], faults, From::Terminal(stop))
    }

    /// `goofi open`, as an icon starts it.
    fn serve_icon(&mut self, release: &str, faults: &[(&str, &str)]) -> Result<usize, String> {
        let port = self.port.to_string();
        self.launch(release, &["open", "--port", &port], faults, From::Icon)
    }

    /// Start the launcher with `words`. Its output goes to the log of its number; a launcher
    /// that an icon starts has no output.
    fn launch(&mut self, release: &str, words: &[&str], faults: &[(&str, &str)], from: From) -> Result<usize, String> {
        let number = self.launchers.len();
        let log = File::create(self.log_path(number)).map_err(|e| format!("create the log: {e}"))?;
        let launcher = &self.world.bins.launcher;
        let mut command = match from {
            From::Terminal(stop) => self.dressed(os::terminal(launcher, stop), release),
            From::Icon => self.dressed(os::detached(launcher), release),
            From::Desktop => {
                let mut command = self.dressed(os::detached(launcher), release);
                command.env_remove(OPEN_WITH).env_remove(OPEN_LOG);
                command
            }
            From::Entry => match (&self.world.bins.entry, os::icon_is_the_entry()) {
                (Some(entry), true) => self.dressed(Command::new(entry), release),
                (None, true) => return Err("this build has no icon entry".into()),
                (_, false) => {
                    let mut command = self.dressed(os::detached(launcher), release);
                    command.arg(goofi_update::page::OPEN);
                    command
                }
            },
            From::Here => self.command(launcher, release),
        };
        command.args(words).envs(faults.iter().copied());
        match from {
            From::Icon | From::Entry => command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()),
            _ => command.stdout(log.try_clone().map_err(|e| format!("the log: {e}"))?).stderr(log),
        };
        self.launchers.push(command.spawn().map_err(|e| format!("start the launcher: {e}"))?);
        Ok(number)
    }

    /// What the program that stands for the browser was asked to open, in order: each URL, and
    /// what it read there.
    fn opened(&self) -> Vec<(String, String)> {
        let text = fs::read_to_string(self.dir.join("opened")).unwrap_or_default();
        let entry = |line: &str| {
            let entry: Value = serde_json::from_str(line).ok()?;
            Some((entry["url"].as_str()?.to_string(), entry["body"].as_str()?.to_string()))
        };
        text.lines().filter_map(entry).collect()
    }

    /// The page of the goofi of this case.
    fn page(&self) -> String {
        goofi_update::page::url(self.port)
    }

    /// The browser was asked `times` times, and the last time for `url` (`None`: for a notice,
    /// which is any other page), where it read every text of `says`.
    fn shown(&mut self, times: usize, url: Option<&str>, says: &[&str]) -> Result<(), String> {
        let begun = Instant::now();
        while self.opened().len() < times && begun.elapsed() < READ {
            std::thread::sleep(Duration::from_millis(20));
        }
        let opened = self.opened();
        let (last, body) = opened.last().cloned().unwrap_or_default();
        let place = match url {
            Some(url) => last == url,
            None => last != self.page() && last.starts_with("http://127.0.0.1:"),
        };
        match opened.len() == times && place && says.iter().all(|text| body.contains(text)) {
            true => Ok(()),
            false => Err(format!("the browser must be asked {times} times, last for {} with {says:?}; it was asked for: {opened:?}; {}", url.unwrap_or("a notice"), self.evidence())),
        }
    }

    /// Run the launcher with `words` to its end, as a user types a command. Answers its exit
    /// code and what it said.
    fn command_line(&mut self, release: &str, words: &[&str]) -> Result<(i32, String), String> {
        let launcher = self.launch(release, words, &[], From::Here)?;
        self.exited(launcher)?;
        Ok((self.code(launcher).unwrap_or(-1), self.log(launcher)))
    }

    fn http(&self, method: &str, path: &str) -> Option<String> {
        self.http_within(method, path, WAIT)
    }

    fn http_within(&self, method: &str, path: &str, wait: Duration) -> Option<String> {
        let mut stream = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], self.port)), Duration::from_millis(500)).ok()?;
        stream.set_read_timeout(Some(wait)).ok()?;
        write!(stream, "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").ok()?;
        let mut answer = String::new();
        stream.read_to_string(&mut answer).ok()?;
        answer.split_once("\r\n\r\n").map(|(_, body)| body.to_string())
    }

    fn json(&self, method: &str, path: &str) -> Value {
        self.http(method, path).and_then(|body| serde_json::from_str(&body).ok()).unwrap_or(Value::Null)
    }

    /// What goofi told the user in the native way, in order: each text, and what the system
    /// answered.
    fn told(&self) -> Vec<(String, String)> {
        let text = fs::read_to_string(self.dir.join("told")).unwrap_or_default();
        let entry = |line: &str| {
            let entry: Value = serde_json::from_str(line).ok()?;
            Some((entry["text"].as_str()?.to_string(), entry["answer"].as_str()?.to_string()))
        };
        text.lines().filter_map(entry).collect()
    }

    /// goofi tells the user once, in the native way, a text with every part of `says`. Where the
    /// test can see the message (Windows: a message box), it must be there with the text, and it
    /// takes a close. Answers what was seen.
    fn told_once(&mut self, says: &[&str]) -> Result<String, String> {
        let begun = Instant::now();
        let mut seen = None;
        while self.told().is_empty() && begun.elapsed() < TOLD {
            seen = seen.or_else(|| os::close_message("goofi"));
            std::thread::sleep(Duration::from_millis(50));
        }
        let told = self.told();
        let Some((text, answer)) = told.first().cloned() else {
            return Err(format!("goofi told the user nothing in {} s; {}", TOLD.as_secs(), self.evidence()));
        };
        if told.len() != 1 || !says.iter().all(|part| text.contains(part)) {
            return Err(format!("goofi must tell once, with {says:?}; it told {told:?}"));
        }
        match (os::sees_messages(), seen) {
            (true, Some(shown)) if says.iter().all(|part| shown.contains(part)) => Ok(format!("a message box showed it and took a close ({answer})")),
            (true, shown) => Err(format!("no message box with {says:?} was seen: {shown:?}; goofi said `{answer}`")),
            (false, _) => Ok(format!("the system answered `{answer}`; this test cannot see the message here")),
        }
    }

    /// The version that serves shows its text in no console window, and no window appeared on
    /// the screen since `before` (where the system lists them). `when`: the start, for the error.
    fn no_console(&mut self, before: &BTreeSet<String>, when: &str) -> Result<(), String> {
        let console = self.json("GET", "/api/version")["console"].clone();
        let new: Vec<String> = os::windows().into_iter().filter(|window| !before.contains(window)).collect();
        match console != "window" && new.is_empty() {
            true => Ok(()),
            false => Err(format!("{when}: the version has a console `{console}`, and these windows appeared: {new:?}; {}", self.evidence())),
        }
    }

    /// No process of this install runs any more, and its port, its session records and its
    /// update lock are free.
    fn gone(&mut self) -> Result<(), String> {
        self.wait("no process of the install runs, and its port and records are free", |run| {
            running_from(run.root.dir()).is_empty() && run.port_is_free() && run.root.sessions().is_ok_and(|s| s.is_empty()) && run.root.try_lock().is_ok()
        })
    }

    /// The pid of the version that serves now.
    fn pid(&self) -> Option<u64> {
        self.json("GET", "/api/version")["pid"].as_u64()
    }

    /// The user quits from the page, or `goofi quit` did (`asked`): the launcher `launcher`
    /// ends with 0 and no goofi serves again, and nothing of the install is left. `pid`: the
    /// version that served.
    fn quits(&mut self, launcher: usize, pid: Option<u64>) -> Result<(), String> {
        self.wait("the launcher ends, or goofi serves again", |run| run.ended(launcher) || run.pid().is_some_and(|now| Some(now) != pid))?;
        if !self.ended(launcher) || self.code(launcher) != Some(0) {
            return Err(format!("goofi did not end with Quit: the launcher ended {}, with {:?}; {}", self.ended(launcher), self.code(launcher), self.evidence()));
        }
        self.gone()
    }

    /// The version that answers on the port now.
    fn serves(&mut self) -> Option<String> {
        let version = self.json("GET", "/api/version")["version"].as_str()?.to_string();
        self.served.insert(version.clone());
        Some(version)
    }

    /// Wait until `done` answers true; else fail with `what`, the records and the logs.
    fn wait(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) -> Result<(), String> {
        let deadline = Instant::now() + WAIT;
        while !done(self) {
            if Instant::now() > deadline {
                return Err(format!("{what}: not in {} s; {}", WAIT.as_secs(), self.evidence()));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    }

    fn wait_serves(&mut self, version: &str) -> Result<(), String> {
        self.wait(&format!("version {version} serves"), |run| run.serves().as_deref() == Some(version))
    }

    /// The process that the fault names died at `point`: its line is in the launcher's output.
    fn killed(&mut self, launcher: usize, point: &str) -> Result<(), String> {
        self.wait(&format!("a process dies at {point}"), |run| run.log(launcher).contains(&format!("fault: killed at {point}")))
    }

    fn exited(&mut self, launcher: usize) -> Result<(), String> {
        self.wait(&format!("launcher {launcher} ends"), |run| run.ended(launcher))
    }

    fn ended(&mut self, launcher: usize) -> bool {
        !matches!(self.launchers[launcher].try_wait(), Ok(None))
    }

    /// The exit code of a launcher that ended; none for one that a signal ended.
    fn code(&mut self, launcher: usize) -> Option<i32> {
        self.launchers[launcher].try_wait().ok().flatten().and_then(|status| status.code())
    }

    /// The launcher ended with `code` and said `text`.
    fn ended_with(&mut self, launcher: usize, code: i32, text: &str) -> Result<(), String> {
        self.exited(launcher)?;
        match (self.code(launcher), self.log(launcher).contains(text)) {
            (Some(with), true) if with == code => Ok(()),
            (with, _) => Err(format!("the launcher must end with {code} and say `{text}`; it ended with {with:?}; {}", self.evidence())),
        }
    }

    fn current(&self) -> Option<String> {
        self.root.current().ok().flatten()
    }

    /// Whether the records say that `version` waits for its trial.
    fn waits(&self, version: &str) -> bool {
        self.pending().is_ok_and(|pending| pending.is_some_and(|(waits, _)| waits == version))
    }

    /// The pending record as it is on the disk: the version that waits, and whether the record
    /// says that a trial of it began. `Err`: the record cannot be read. The matrix reads the
    /// file itself: a build of an older protocol writes a record with no `begun`, and a case
    /// against that build must fail for the defect of the build, not for the form of its record.
    fn pending(&self) -> Result<Option<(String, bool)>, ()> {
        let text = match goofi_update::os::read(&self.root.dir().join("next.json")) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(()),
        };
        let record: Value = serde_json::from_slice(&text).map_err(drop)?;
        let version = record["version"].as_str().ok_or(())?;
        Ok(Some((version.to_string(), record["begun"] == Value::Bool(true))))
    }

    /// Whether a record says that a version waits, or the record cannot be read.
    fn something_waits(&self) -> bool {
        !matches!(self.pending(), Ok(None))
    }

    /// Nothing was decided about `version`, and every trial of it that began has a written end:
    /// the next start tries it and asks nobody.
    fn on_trial(&self, version: &str, old: &str) -> Result<(), String> {
        self.undecided(version, old, true)
    }

    /// Nothing was decided about `version`: it waits for its trial, its tree is there, the old
    /// version is current and no failure is written. `ended`: no trial of it is without an end.
    fn undecided(&self, version: &str, old: &str, ended: bool) -> Result<(), String> {
        let mut wrong = Vec::new();
        if !self.waits(version) {
            wrong.push(format!("version {version} does not wait for its trial any more"));
        }
        if !self.root.version(version).join(exe(PROGRAM)).is_file() {
            wrong.push(format!("the tree of {version} is gone"));
        }
        if self.current().as_deref() != Some(old) {
            wrong.push(format!("`current` is not {old}"));
        }
        if !matches!(self.root.failure(), Ok(None)) {
            wrong.push("a failure is written".into());
        }
        if ended && self.begun() {
            wrong.push("the record says that a trial began and has no end".into());
        }
        match wrong.is_empty() {
            true => Ok(()),
            false => Err(format!("JUDGED: {}; {}", wrong.join(", "), self.evidence())),
        }
    }

    /// Whether the pending record says that a trial began and no end of it is written.
    fn begun(&self) -> bool {
        self.pending().is_ok_and(|pending| pending.is_some_and(|(_, begun)| begun))
    }

    /// A start with no fault finds a trial of `version` that ended with no record of its end.
    /// It must not try the version again and must not remove it: `old` serves, its page asks
    /// the user, and the launcher says the same. Answers the number of the launcher.
    fn asks(&mut self, version: &str, old: &str, faults: &[(&str, &str)]) -> Result<usize, String> {
        let launcher = self.serve("v2", faults)?;
        self.asked(launcher, version, old)
    }

    /// [`Run::asks`] for a launcher that the case started.
    fn asked(&mut self, launcher: usize, version: &str, old: &str) -> Result<usize, String> {
        self.wait("the launcher ends, or a version serves", |run| run.ended(launcher) || run.serves().is_some())?;
        let serves = self.serves();
        let status = self.json("GET", "/api/update/status");
        let mut wrong = Vec::new();
        if serves.as_deref() != Some(old) {
            wrong.push(format!("the start must serve {old}; it serves {serves:?}"));
        }
        if status["unfinished"] != version || !status["question"].as_str().is_some_and(|q| q.contains(version) && q.contains("did not finish its first start")) {
            wrong.push(format!("the page does not ask about {version}: {status}"));
        }
        if !self.log(launcher).contains("did not finish its first start") {
            wrong.push("the launcher does not say that the first start did not finish".into());
        }
        if !self.waits(version) || !self.root.version(version).join(exe(PROGRAM)).is_file() || self.current().as_deref() != Some(old) || !matches!(self.root.failure(), Ok(None)) {
            wrong.push(format!("version {version} must wait, whole, with no verdict"));
        }
        match wrong.is_empty() {
            true => Ok(launcher),
            false => Err(format!("NOT ASKED: {}; {}", wrong.join(", "), self.evidence())),
        }
    }

    /// How many times a process of this case said `text`, in all the logs.
    fn said(&self, text: &str) -> usize {
        (0..self.launchers.len()).map(|n| self.log(n).matches(text).count()).sum()
    }

    /// Stop every process of this install, by pid: the launchers this case started, then the
    /// versions that outlived them.
    fn stop(&mut self) {
        self.halt();
    }

    /// The same, and answer the port, held: no process of this install can take it after.
    fn halt(&mut self) -> Option<TcpListener> {
        for launcher in &mut self.launchers {
            let _ = launcher.kill();
            let _ = launcher.wait();
        }
        let (begun, mut by_path) = (Instant::now(), false);
        while begun.elapsed() < WAIT {
            let sessions = self.root.sessions().unwrap_or_default();
            if let (true, Ok(port)) = (sessions.is_empty(), TcpListener::bind(("127.0.0.1", self.port))) {
                return Some(port);
            }
            sessions.iter().for_each(|s| os::kill(s.pid));
            // A version that serves with no record says its process itself.
            let said = self.http_within("GET", "/api/version", Duration::from_secs(1)).and_then(|body| serde_json::from_str::<Value>(&body).ok());
            if let Some(pid) = said.and_then(|said| said["pid"].as_u64()) {
                os::kill(pid as u32);
            }
            // A process that holds the port with no record and no answer: the system names
            // every process that runs from this install root. The case says that it was so.
            if begun.elapsed() > Duration::from_secs(5) && !by_path {
                by_path = true;
                let found = running_from(self.root.dir());
                println!("    [matrix] a process held port {} with no record and no answer; by its path: {found:?}; {}", self.port, self.evidence());
                found.iter().for_each(|(pid, _)| os::kill(*pid));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    }

    fn port_is_free(&self) -> bool {
        TcpListener::bind(("127.0.0.1", self.port)).is_ok()
    }

    fn line(&self, name: &str) -> String {
        fs::read_to_string(self.root.dir().join(name)).map(|t| t.split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_else(|_| "absent".into())
    }

    fn trees(&self) -> Vec<String> {
        let mut trees: Vec<String> = fs::read_dir(self.root.versions()).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        trees.sort();
        trees
    }

    /// The records of the root, in one line.
    fn state(&self) -> String {
        let records = ["current", "previous", "next.json", "ready", "update-error.json"].map(|name| format!("{name}={}", self.line(name)));
        format!("{} trees={}", records.join(" "), self.trees().join(","))
    }

    fn evidence(&self) -> String {
        let logs: Vec<String> = (0..self.launchers.len()).map(|n| format!("launcher {n} said: {}", self.log(n))).collect();
        let log = fs::read_to_string(self.root.dir().join("log").join("update.log")).unwrap_or_default().trim().replace('\n', " / ");
        format!("{}; {}; update.log: {log}", self.state(), logs.join("; "))
    }

    /// What is wrong with the records when `want` must be the current version over `old`.
    fn wrong(&self, want: &str, old: &str) -> Vec<String> {
        let mut wrong = Vec::new();
        let program = |v: &str| self.root.version(v).join(exe(PROGRAM)).is_file();
        if self.current().as_deref() != Some(want) {
            wrong.push(format!("`current` is not {want}"));
        }
        if !program(want) {
            wrong.push(format!("the tree of the current version {want} is missing"));
        }
        if want != old && (self.root.previous().ok().flatten().as_deref() != Some(old) || !program(old)) {
            wrong.push(format!("the version before, {old}, is not kept"));
        }
        if self.something_waits() {
            wrong.push("a pending record is left".into());
        }
        if self.root.dir().join("ready").exists() {
            wrong.push("a ready mark is left".into());
        }
        if fs::read_dir(self.root.staging()).is_ok_and(|mut d| d.next().is_some()) {
            wrong.push("staging is not empty".into());
        }
        if fs::read_dir(self.root.dir()).into_iter().flatten().flatten().any(|e| e.path().extension().is_some_and(|x| x == "part")) {
            wrong.push("a part of a pointer is left".into());
        }
        wrong
    }

    /// A version that answered a request must be the current one.
    fn lost(&self, new: &str) -> Result<(), String> {
        match self.served.contains(new) && self.current().as_deref() != Some(new) {
            true => Err(format!("LOST: version {new} served, and it is not the current version; {}", self.evidence())),
            false => Ok(()),
        }
    }

    /// Stop everything, start goofi again with no fault, and hold the rule: `want` serves, it is
    /// the current version over `old`, its trees are whole and nothing waits. Answers the state.
    fn settled(&mut self, want: &str, old: &str, new: &str) -> Result<String, String> {
        self.stop();
        let launcher = self.serve("v2", &[])?;
        let deadline = Instant::now() + WAIT;
        let mut quiet: Option<Instant> = None;
        loop {
            let serves = self.serves();
            let wrong = self.wrong(want, old);
            if serves.as_deref() == Some(want) && wrong.is_empty() {
                break;
            }
            let waits = self.something_waits();
            // Another version serves and nothing waits, or the launcher ended and nothing
            // serves: this root does not change any more.
            let other = serves.as_deref().is_some_and(|v| v != want) && !waits;
            let ended = serves.is_none() && self.ended(launcher) && self.serves().is_none();
            // The wanted version serves and nothing waits: only the cleanup is still at work.
            if serves.is_some() && !waits {
                quiet.get_or_insert_with(Instant::now);
            }
            // A version serves and the one that waits is not tried: the start asks the user.
            let begun = self.pending().ok().flatten().filter(|(_, begun)| *begun).map(|(version, _)| version);
            let asks = serves.is_some() && begun.is_some() && serves != begun && !self.root.dir().join("ready").exists();
            if other || ended || asks || Instant::now() > deadline || quiet.is_some_and(|since| since.elapsed() > CLEANUP) {
                return Err(format!("after the restart: serves {serves:?}, wanted {want}; wrong: {}; {}", wrong.join(", "), self.evidence()));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        self.lost(new)?;
        // Every file of every tree against its description: once, on the settled root.
        match faults(&self.root) {
            wrong if wrong.is_empty() => Ok(format!("serves {want}; {}", self.state())),
            wrong => Err(format!("after the restart: {}; {}", wrong.join(", "), self.evidence())),
        }
    }

    /// The failure record names `version` with `kind`, and the page has a sentence for it.
    fn failure(&mut self, version: &str, kind: &str) -> Result<(), String> {
        let status = self.json("GET", "/api/update/status");
        let failure = &status["last_failure"];
        match failure["version"] == version && failure["kind"] == kind && status["failure_message"].as_str().is_some_and(|m| m.contains(version)) {
            true => Ok(()),
            false => Err(format!("the page does not say that {version} has the failure `{kind}`: {status}; {}", self.evidence())),
        }
    }
}

/// A kill of the version in `apply`, by the button. `lands`: the pending record was written, so
/// the next start tries the version. Else the old version stays, and the next click updates.
fn apply_kill(run: &mut Run, point: &str, lands: bool) -> Result<String, String> {
    run.install()?;
    let launcher = run.serve("v2", &[(KILL, point)])?;
    run.wait_serves(V1)?;
    let _ = run.http("POST", "/api/update/apply");
    run.killed(launcher, point)?;
    run.exited(launcher)?;
    if lands {
        return run.settled(V2, V1, V2);
    }
    run.settled(V1, V1, V2)?;
    // No trial began: a kill in `apply` is no failure of the version.
    if !matches!(run.root.failure(), Ok(None)) {
        return Err(format!("a failure is written after a kill in apply; {}", run.evidence()));
    }
    let answer = run.json("POST", "/api/update/apply");
    if answer["ok"] != Value::Bool(true) {
        return Err(format!("the click after the kill did not update: {answer}; {}", run.evidence()));
    }
    run.wait_serves(V2)?;
    run.settled(V2, V1, V2)
}

/// A kill of the version in `apply`, by the button, and `apply` again with no start between:
/// the second one must not take what the first one left for a whole tree.
fn apply_twice(run: &mut Run, point: &str) -> Result<String, String> {
    run.install()?;
    let launcher = run.serve("v2", &[(KILL, point)])?;
    run.wait_serves(V1)?;
    let _ = run.http("POST", "/api/update/apply");
    run.killed(launcher, point)?;
    run.exited(launcher)?;
    run.apply(V1, "v2")?;
    run.settled(V2, V1, V2)
}

/// A kill in the trial of a staged 2.0.0, at a serve start. `answers`: the version that must
/// answer before the restart: 2.0.0 when the version outlives its launcher, 1.0.0 when the
/// launcher lives and goes back. `want`: the version that is current after the restart.
fn trial_kill(run: &mut Run, point: &str, answers: Option<&str>, want: &str) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let launcher = run.serve("v2", &[(KILL, point)])?;
    run.killed(launcher, point)?;
    if let Some(version) = answers {
        run.wait_serves(version)?;
    }
    let state = run.settled(want, V1, V2)?;
    if want == V1 {
        run.failure(V2, "abandoned")?;
    }
    Ok(state)
}

/// `goofi update retry`, as a user types it: it must end with success and leave the version to
/// be tried at the next start.
fn retry(run: &mut Run) -> Result<(), String> {
    let (code, answer) = run.command_line("v2", &["update", "retry"])?;
    if code != 0 || run.begun() {
        return Err(format!("`goofi update retry` ended with {code} and said `{answer}`; {}", run.evidence()));
    }
    Ok(())
}

/// The launcher dies between the record that the trial began and the start of the version. No
/// process of the version ran, and nothing says so: the next start must not try again by
/// itself. It serves the version before and asks. `goofi update retry` is the user's word, and
/// the start after it tries the version.
fn begun_then_died(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let launcher = run.serve("v2", &[(KILL, "trial-begun")])?;
    run.killed(launcher, "trial-begun")?;
    run.exited(launcher)?;
    run.asks(V2, V1, &[])?;
    run.stop();
    retry(run)?;
    run.on_trial(V2, V1)?;
    run.settled(V2, V1, V2)
}

/// The launcher is killed twice before the version could answer, and each time the user says
/// "try again". The third start tries it: no count of starts is a verdict.
fn killed_twice(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    for _ in 0..2 {
        let launcher = run.serve("v2", &[(KILL, "trial-begun")])?;
        run.killed(launcher, "trial-begun")?;
        run.exited(launcher)?;
        retry(run)?;
    }
    run.settled(V2, V1, V2)
}

/// The version and its launcher die after the ready mark is on the disk and before any process
/// made the version current. The mark decides, not the record that the trial began: the next
/// start makes the version current and serves it, with no question.
fn died_after_the_mark(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let launcher = run.serve("v2", &[(KILL, "ready-written,ready-seen")])?;
    run.killed(launcher, "ready-written")?;
    run.killed(launcher, "ready-seen")?;
    run.exited(launcher)?;
    if !run.begun() || run.line("ready") != V2 {
        return Err(format!("the case did not make its state: a trial that began, and the mark; {}", run.evidence()));
    }
    let next = run.serve("v2", &[])?;
    run.wait("the launcher ends, or a version serves", |run| run.ended(next) || run.serves().is_some())?;
    if run.serves().as_deref() != Some(V2) {
        return Err(format!("LOST: version {V2} wrote its ready mark and the next start serves {:?}; {}", run.serves(), run.evidence()));
    }
    run.settled(V2, V1, V2)
}

/// A version outlives its launcher and serves. No launcher is left to make it current, and a
/// second start does not join a trial any more: the version does it itself, with no other start.
fn outlived(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let launcher = run.serve("v2", &[(KILL, "trial-spawned")])?;
    run.killed(launcher, "trial-spawned")?;
    run.wait_serves(V2)?;
    let begun = Instant::now();
    while run.current().as_deref() != Some(V2) || run.something_waits() {
        if begun.elapsed() > CLEANUP {
            return Err(format!("version {V2} serves with no launcher and is not the current version after {} s; {}", CLEANUP.as_secs(), run.evidence()));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    run.settled(V2, V1, V2)
}

/// The write of the record that the trial began is refused. A trial with no such record could
/// be tried at every start: the launcher must not start the version. It ends with the code of a
/// refusal and says why. The version waits, and the next start tries it.
fn begin_refused(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let launcher = run.serve("v2", &[(FAIL, "write-next.json")])?;
    run.wait("the launcher ends, or a version serves", |run| run.ended(launcher) || run.serves().is_some())?;
    if run.serves().is_some() || run.said("serves http") != 0 {
        return Err(format!("a version started with no record that its trial began; {}", run.evidence()));
    }
    run.ended_with(launcher, REFUSED, "cannot write to its install folder")?;
    run.on_trial(V2, V1)?;
    run.settled(V2, V1, V2)
}

/// The system refuses to run the program of the version at its trial (`os::unrunnable`: this
/// stands for a file that another program changed or holds back, or that a policy of the system
/// does not let run). No process of the version ran, so the launcher saw nothing of the version:
/// no verdict. The start serves the version before, and the page asks. "Discard" removes the
/// version.
fn spawn_refused(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let program = run.root.version(V2).join(exe(PROGRAM));
    os::unrunnable(&program).map_err(|e| format!("change the program of {V2}: {e}"))?;
    let launcher = run.asks(V2, V1, &[])?;
    if !run.log(launcher).contains("the system refused to run version") {
        return Err(format!("the launcher does not say that the system refused the program; {}", run.evidence()));
    }
    let answer = run.json("POST", "/api/update/cancel");
    if answer["ok"] != Value::Bool(true) || answer["version"] != V2 || run.something_waits() {
        return Err(format!("the page did not discard the update: {answer}; {}", run.evidence()));
    }
    run.failure(V2, "cancelled")?;
    run.settled(V1, V1, V2)
}

/// The launcher keeps the update lock from the refused start to its next decision. The case
/// asks for the lock between the two, as another process can: on macOS the child that the
/// system made for the refused start held it there, and the launcher started the version before
/// with no question (1 of 5 in run 48823339368). The lock must not be free there, and the start
/// must ask.
fn spawn_refused_lock_asked(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let program = run.root.version(V2).join(exe(PROGRAM));
    os::unrunnable(&program).map_err(|e| format!("change the program of {V2}: {e}"))?;
    let hold = Hold::new(run, "hold-launcher");
    let launcher = run.serve("v2", &hold.faults("start-again"))?;
    hold.reached(run, "start-again")?;
    let taken = run.root.try_lock().ok();
    hold.release()?;
    // The other process lets the lock go only when the launcher decided.
    let decided = run.wait("the launcher ends, or a version serves", |run| run.ended(launcher) || run.serves().is_some());
    let free = taken.is_some();
    drop(taken);
    decided?;
    if free {
        return Err(format!("the update lock was free between the refused start and the next decision; launcher said: {}; {}", run.log(launcher), run.evidence()));
    }
    run.asked(launcher, V2, V1)?;
    let answer = run.json("POST", "/api/update/cancel");
    if answer["ok"] != Value::Bool(true) || answer["version"] != V2 || run.something_waits() {
        return Err(format!("the page did not discard the update: {answer}; {}", run.evidence()));
    }
    run.failure(V2, "cancelled")?;
    run.settled(V1, V1, V2)
}

/// A serve start while another process holds the update lock and a version waits: the start
/// serves the current version and says that it did not check the version that waits. Nothing
/// is decided about that version, and the next start tries it.
fn busy_start(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let lock = run.root.try_lock().map_err(|e| format!("take the update lock: {}", e.message))?;
    let launcher = run.serve("v2", &[])?;
    let served = run.wait_serves(V1);
    let said = run.log(launcher);
    let untouched = run.waits(V2) && !run.begun() && run.current().as_deref() == Some(V1);
    drop(lock);
    served?;
    if !said.contains("did not check the update that waits") || !untouched {
        return Err(format!("the start must serve {V1}, say that it did not check the update and leave {V2} waiting; launcher said: {said}; {}", run.evidence()));
    }
    run.settled(V2, V1, V2)
}

/// The measured defect. The button applies 2.0.0; the launcher dies right after it started the
/// version, which lives on, serves and holds the port. A second launcher starts on that port.
fn second_start(run: &mut Run) -> Result<String, String> {
    run.install()?;
    let first = run.serve("v2", &[(KILL, "trial-spawned")])?;
    run.wait_serves(V1)?;
    let _ = run.http("POST", "/api/update/apply");
    run.killed(first, "trial-spawned")?;
    run.wait_serves(V2)?;
    // The process that the second launcher starts dies at its start: a launcher that takes it
    // for the version on trial sees that version fail.
    let second = run.serve("v2", &[(KILL, "serve-begun")])?;
    run.exited(second)?;
    let serves = run.serves();
    run.lost(V2)?;
    if serves.as_deref() != Some(V2) || !run.root.version(V2).is_dir() {
        return Err(format!("the version that outlived its launcher serves {serves:?}; {}", run.evidence()));
    }
    run.settled(V2, V1, V2)
}

/// The same without a kill point, for a build that has none there: the case holds the port, so
/// the version on trial waits for it; the case kills the launcher, then gives the port away.
fn second_start_from_outside(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let held = TcpListener::bind(("127.0.0.1", run.port)).map_err(|e| format!("hold the port: {e}"))?;
    let first = run.serve("v2", &[])?;
    // No record says that the launcher started its version. Four seconds, of the ten that the
    // version waits for the port.
    std::thread::sleep(Duration::from_secs(4));
    let _ = run.launchers[first].kill();
    let _ = run.launchers[first].wait();
    drop(held);
    run.wait_serves(V2)?;
    let second = run.serve("v2", &[])?;
    run.exited(second)?;
    let serves = run.serves();
    run.lost(V2)?;
    if serves.as_deref() != Some(V2) || !run.root.version(V2).is_dir() {
        return Err(format!("the version that outlived its launcher serves {serves:?}; {}", run.evidence()));
    }
    Ok(format!("serves {V2}; {}", run.state()))
}

/// A process waits at a hold point until the case lets it go.
struct Hold(PathBuf);

impl Hold {
    fn new(run: &Run, name: &str) -> Hold {
        Hold(run.dir.join(name))
    }

    fn faults<'a>(&'a self, point: &'a str) -> [(&'a str, &'a str); 2] {
        [(HOLD, point), (HOLD_FILE, self.0.to_str().expect("a path of the case"))]
    }

    fn reached(&self, run: &mut Run, point: &str) -> Result<(), String> {
        let mut at = self.0.clone().into_os_string();
        at.push(".at");
        run.wait(&format!("a process waits at {point}"), |_| Path::new(&at).exists())
    }

    fn release(&self) -> Result<(), String> {
        fs::write(&self.0, "go").map_err(|e| format!("let the process go: {e}"))
    }
}

/// The version reports ready in the instant in which a launcher goes back from it. A version
/// outlived its launcher and holds the port; it waits before its ready report. The process that
/// a second launcher starts dies at its start, and that launcher waits after it decided to go
/// back. Then the version reports ready, then the launcher goes on. The version that answers a
/// request after this must be the current one.
fn ready_while_going_back(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let (version, launcher) = (Hold::new(run, "hold-version"), Hold::new(run, "hold-launcher"));
    let first = run.serve("v2", &version.faults("ready-bound"))?;
    version.reached(run, "ready-bound")?;
    let _ = run.launchers[first].kill();
    let _ = run.launchers[first].wait();
    // The trial ended with no record of its end: only the user's word makes a second launcher
    // try the version, while the process of the first trial still lives.
    retry(run)?;
    let [hold, file] = launcher.faults("abandon-decided");
    run.serve("v2", &[hold, file, (KILL, "serve-begun")])?;
    launcher.reached(run, "abandon-decided")?;
    version.release()?;
    run.wait("the version that was held serves or ends", |run| run.serves().is_some() || run.port_is_free())?;
    launcher.release()?;
    run.wait("the launcher decides", |run| !run.something_waits())?;
    run.lost(V2)?;
    run.settled(V2, V1, V2)
}

/// The write of `current` is refused. The version serves and the page says why; a start under
/// the same refusal serves the version again; a start without it ends the commit.
fn commit_refused(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    for _ in 0..2 {
        run.serve("v2", &[(FAIL, "write-current")])?;
        run.wait_serves(V2)?;
        run.wait("the page says that the commit failed, or the records changed", |run| run.failure(V2, "commit").is_ok() || !run.waits(V2))?;
        if run.current().as_deref() != Some(V1) || !run.waits(V2) {
            return Err(format!("the refused commit changed the records; {}", run.evidence()));
        }
        run.stop();
    }
    let state = run.settled(V2, V1, V2)?;
    match run.root.failure() {
        Ok(None) => Ok(state),
        failure => Err(format!("the failure record is left after the commit: {failure:?}")),
    }
}

/// The install folder refuses a write that the version needs before it serves (`point`): its
/// ready mark, the record of its session. The version must not serve, and it must say that the
/// folder is the cause. That is no verdict about the version: it stays on trial, and the next
/// start, with the folder as it must be, makes it current.
fn write_refused(run: &mut Run, point: &str) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let launcher = run.serve("v2", &[(FAIL, point)])?;
    run.wait("the launcher ends or decides, or a version serves", |run| run.ended(launcher) || !run.waits(V2) || run.serves().is_some())?;
    if run.served.contains(V2) {
        return Err(format!("version {V2} answered with no record of it; {}", run.evidence()));
    }
    run.on_trial(V2, V1)?;
    run.ended_with(launcher, REFUSED, "cannot write to its install folder")?;
    run.settled(V2, V1, V2)
}

/// A kill while the trial of a 2.0.0 that ends at its start is abandoned. `decided`: the reason
/// of the launcher was on the disk when it died. Then the next start ends the removal and does
/// not start the version a second time. Else no record says how the trial ended: the next start
/// asks, the user says "try again", and the launcher that lives sees the version fail.
fn abandon_kill(run: &mut Run, point: &str, decided: bool) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2bad")?;
    let launcher = run.serve("v2bad", &[(KILL, point)])?;
    run.killed(launcher, point)?;
    if !decided {
        run.exited(launcher)?;
        run.asks(V2, V1, &[])?;
        run.stop();
        retry(run)?;
    }
    let state = run.settled(V1, V1, V2)?;
    run.failure(V2, "abandoned")?;
    let starts = run.said("this version ends at start");
    match starts == if decided { 1 } else { 2 } {
        true => Ok(state),
        false => Err(format!("the version on trial started {starts} times; {}", run.evidence())),
    }
}

/// The pending record of a 2.0.0 that ends at its start cannot be removed. The launcher must
/// end and say why, not start the version again and again; the next start ends the work.
fn abandon_refused(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2bad")?;
    let launcher = run.serve("v2bad", &[(FAIL, "remove-next.json")])?;
    run.wait("the launcher ends, or a version serves", |run| run.ended(launcher) || run.serves().is_some())?;
    let said = run.log(launcher);
    if !run.ended(launcher) || said.matches("ends at start").count() != 1 || !said.contains("cannot write to its install folder") {
        return Err(format!("the launcher did not end after one trial with the reason; {}", run.evidence()));
    }
    let state = run.settled(V1, V1, V2)?;
    run.failure(V2, "abandoned")?;
    Ok(state)
}

/// A kill in the cleanup after the commit of 3.0.0, while the tree of 1.0.0 leaves.
fn sweep_kill(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    run.serve("v2", &[])?;
    run.wait_serves(V2)?;
    run.wait("2.0.0 is current", |run| !run.something_waits())?;
    run.stop();
    run.apply(V2, "v3")?;
    let launcher = run.serve("v3", &[(KILL, "sweep-moved")])?;
    run.killed(launcher, "sweep-moved")?;
    run.wait_serves(V3)?;
    run.settled(V3, V2, V3)
}

/// A stop request reaches goofi while the version on trial is not ready yet: the version waits
/// before its ready report. The launcher that got the request must not judge the version: it
/// stays on trial, and the next start makes it current.
fn stop_before_ready(run: &mut Run, stop: Stop) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let hold = Hold::new(run, "hold-version");
    let launcher = run.serve_apart("v2", &hold.faults("ready-bound"), stop)?;
    hold.reached(run, "ready-bound")?;
    os::ask(&run.launchers[launcher], stop)?;
    run.wait("the launcher ends or decides", |run| run.ended(launcher) || !run.waits(V2))?;
    run.on_trial(V2, V1)?;
    run.exited(launcher)?;
    run.settled(V2, V1, V2)
}

/// The stop request comes in the instant in which goofi starts again for an update: the old
/// version ended and the new one is not started yet, so no version takes the request. The
/// launcher must not start one: the user ended goofi. The new version stays on trial.
fn stop_while_restarting(run: &mut Run) -> Result<String, String> {
    run.install()?;
    let hold = Hold::new(run, "hold-launcher");
    let launcher = run.serve_apart("v2", &hold.faults("start-again"), Stop::Interrupt)?;
    run.wait_serves(V1)?;
    let _ = run.http("POST", "/api/update/apply");
    hold.reached(run, "start-again")?;
    os::ask(&run.launchers[launcher], Stop::Interrupt)?;
    hold.release()?;
    run.wait("the launcher ends, or a version serves", |run| run.ended(launcher) || run.serves().is_some())?;
    if !run.ended(launcher) || run.serves().is_some() {
        return Err(format!("goofi started again after the stop request; {}", run.evidence()));
    }
    run.on_trial(V2, V1)?;
    run.settled(V2, V1, V2)
}

/// The version takes the interrupt key itself and ends at once, before its ready report, and
/// the launcher sees that end before its own handler ran (on Windows a handler is a thread of
/// its own: the case makes the one of the launcher late). The launcher then knows only the exit
/// code. A version that takes a stop request ends with success, and success before ready is no
/// verdict: the version stays on trial.
fn stop_taken_by_the_version(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2own")?;
    let hold = Hold::new(run, "hold-version");
    let [point, file] = hold.faults("ready-bound");
    let launcher = run.serve_apart("v2own", &[point, file, (SLOW, "stop-taken"), (SLOW_MS, "3000")], Stop::Interrupt)?;
    hold.reached(run, "ready-bound")?;
    os::ask(&run.launchers[launcher], Stop::Interrupt)?;
    run.wait("the launcher ends or decides", |run| run.ended(launcher) || !run.waits(V2))?;
    run.on_trial(V2, V1)?;
    run.exited(launcher)?;
    run.settled(V2, V1, V2)
}

/// `goofi --version` is the first start after an update: the version prints and ends with
/// success, before any ready report. That says nothing about whether the version serves.
fn prints_and_ends(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let (code, said) = run.command_line("v2", &["--version"])?;
    if code != 0 || !said.contains("goofi-app") {
        return Err(format!("`goofi --version` ended with {code}; {}", run.evidence()));
    }
    run.on_trial(V2, V1)?;
    run.settled(V2, V1, V2)
}

/// The user stops goofi from the page right after the new version came up: the launcher sees
/// the end of the version before it saw the ready mark. It must end with the version, not start
/// goofi again, and the version that served is the current one.
fn stop_from_the_page(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let hold = Hold::new(run, "hold-launcher");
    let launcher = run.serve("v2", &hold.faults("trial-waits"))?;
    hold.reached(run, "trial-waits")?;
    run.wait_serves(V2)?;
    let _ = run.http("POST", "/api/quit");
    run.wait("the version ends", |run| run.serves().is_none() && run.port_is_free())?;
    hold.release()?;
    run.wait("the launcher ends, or a version serves again", |run| run.ended(launcher) || run.serves().is_some())?;
    if !run.ended(launcher) || run.code(launcher) != Some(0) {
        return Err(format!("the launcher did not end with the version that the user stopped (exit {:?}); {}", run.code(launcher), run.evidence()));
    }
    run.lost(V2)?;
    run.settled(V2, V1, V2)
}

/// Another program holds the port at the first start of the new version. The version must say
/// so and end with the code of a refused start; the launcher must not go back from it.
fn port_taken(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let held = TcpListener::bind(("127.0.0.1", run.port)).map_err(|e| format!("hold the port: {e}"))?;
    let launcher = run.serve("v2", &[(PORT_WAIT_MS, "300")])?;
    run.wait("the launcher ends or decides", |run| run.ended(launcher) || !run.waits(V2))?;
    run.on_trial(V2, V1)?;
    run.ended_with(launcher, REFUSED, "is not free")?;
    drop(held);
    run.settled(V2, V1, V2)
}

/// A goofi serves; an update is staged; the user starts goofi a second time on the same port.
/// The second start cannot serve. It must say that goofi already runs, and decide nothing.
fn second_goofi(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.serve("v2", &[])?;
    run.wait_serves(V1)?;
    run.apply(V1, "v2")?;
    let second = run.serve("v2", &[(PORT_WAIT_MS, "300")])?;
    run.wait("the second launcher ends or decides", |run| run.ended(second) || !run.waits(V2))?;
    run.on_trial(V2, V1)?;
    run.ended_with(second, REFUSED, "already runs there")?;
    if run.serves().as_deref() != Some(V1) {
        return Err(format!("the first goofi does not serve any more; {}", run.evidence()));
    }
    run.settled(V2, V1, V2)
}

/// The loop. A 2.0.0 never becomes ready and takes the launcher with it at its start (the kill
/// stands for a machine that goes down, or a session that is ended). No launcher lives to judge
/// it. The second start has the same fault in its environment: if it tried the version, it
/// would die too. It must not try: it serves the version before, three times, and asks. The
/// user discards the update from the page. The version on trial started once.
fn asked_after_a_dead_start(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2bad")?;
    let launcher = run.serve("v2bad", &[(KILL, "trial-spawned")])?;
    run.killed(launcher, "trial-spawned")?;
    run.exited(launcher)?;
    for _ in 0..3 {
        run.asks(V2, V1, &[(KILL, "trial-spawned")])?;
        run.stop();
    }
    run.asks(V2, V1, &[])?;
    let answer = run.json("POST", "/api/update/cancel");
    if answer["ok"] != Value::Bool(true) || answer["version"] != V2 || run.something_waits() || run.root.version(V2).exists() {
        return Err(format!("the page did not discard the update: {answer}; {}", run.evidence()));
    }
    run.failure(V2, "cancelled")?;
    let starts = run.said("this version ends at start");
    if starts != 1 {
        return Err(format!("the version on trial started {starts} times; {}", run.evidence()));
    }
    run.settled(V1, V1, V2)
}

/// The same start that dies with its launcher, and "Try again" from the page of the version
/// before: goofi starts again into the trial, and the version, which is a good one here (the
/// machine went down, not the version), becomes current.
fn retried_from_the_page(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let launcher = run.serve("v2", &[(KILL, "trial-begun")])?;
    run.killed(launcher, "trial-begun")?;
    run.exited(launcher)?;
    run.asks(V2, V1, &[])?;
    let answer = run.json("POST", "/api/update/retry");
    if answer["ok"] != Value::Bool(true) || answer["version"] != V2 {
        return Err(format!("the page did not take \"Try again\": {answer}; {}", run.evidence()));
    }
    run.wait_serves(V2)?;
    run.settled(V2, V1, V2)
}

/// A trial ended with no record of its end, and `update apply` runs again for the same version
/// (a download in the background does that). That is not the user's word: the version must not
/// be tried again because of it. The op refuses and names the two that decide.
fn apply_is_not_the_word(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let launcher = run.serve("v2", &[(KILL, "trial-begun")])?;
    run.killed(launcher, "trial-begun")?;
    run.exited(launcher)?;
    match run.apply(V1, "v2") {
        Err(said) if said.contains("unfinished") && said.contains("update retry") => {}
        other => return Err(format!("`update apply` must refuse and name `update retry`: {other:?}; {}", run.evidence())),
    }
    run.asks(V2, V1, &[])?;
    run.stop();
    retry(run)?;
    run.settled(V2, V1, V2)
}

/// A 2.0.0 that takes the launcher with it at its start, and `goofi update cancel` on a command
/// line with no start between: the op is reachable when no version serves, and a second one
/// says that nothing waits.
fn cancel_after_a_dead_start(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2bad")?;
    let launcher = run.serve("v2bad", &[(KILL, "trial-spawned")])?;
    run.killed(launcher, "trial-spawned")?;
    run.exited(launcher)?;
    let (code, answer) = run.command_line("v2bad", &["update", "cancel"])?;
    if code != 0 || run.something_waits() || run.root.version(V2).exists() {
        return Err(format!("`goofi update cancel` ended with {code} and said `{answer}`; {}", run.evidence()));
    }
    let (code, answer) = run.command_line("v2bad", &["update", "cancel"])?;
    if code == 0 || !answer.contains("nothing_waits") {
        return Err(format!("a second `goofi update cancel` ended with {code} and said `{answer}`; {}", run.evidence()));
    }
    let state = run.settled(V1, V1, V2)?;
    run.failure(V2, "cancelled")?;
    Ok(state)
}

/// The user cancels while a process of the version still runs: it outlived its launcher and
/// waits before its ready report. When it goes on, it must not serve: its version is forgotten.
fn cancel_under_a_version(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let hold = Hold::new(run, "hold-version");
    let first = run.serve("v2", &hold.faults("ready-bound"))?;
    hold.reached(run, "ready-bound")?;
    let _ = run.launchers[first].kill();
    let _ = run.launchers[first].wait();
    let (code, answer) = run.command_line("v2", &["update", "cancel"])?;
    if code != 0 || run.something_waits() {
        return Err(format!("`goofi update cancel` ended with {code} and said `{answer}`; {}", run.evidence()));
    }
    hold.release()?;
    run.wait("the version that was held serves or ends", |run| run.serves().is_some() || run.port_is_free())?;
    if run.served.contains(V2) {
        return Err(format!("LOST: version {V2} serves after the user cancelled it; {}", run.evidence()));
    }
    let state = run.settled(V1, V1, V2)?;
    run.failure(V2, "cancelled")?;
    Ok(state)
}

/// The page stages an update and the user cancels it there, before any restart.
fn cancel_from_the_page(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.serve("v2", &[])?;
    run.wait_serves(V1)?;
    let staged = run.json("POST", "/api/update/download");
    if staged["ok"] != Value::Bool(true) {
        return Err(format!("the page did not stage the update: {staged}; {}", run.evidence()));
    }
    run.on_trial(V2, V1)?;
    let answer = run.json("POST", "/api/update/cancel");
    if answer["ok"] != Value::Bool(true) || answer["version"] != V2 || run.something_waits() {
        return Err(format!("the page did not cancel the update: {answer}; {}", run.evidence()));
    }
    run.failure(V2, "cancelled")?;
    run.settled(V1, V1, V2)
}

/// A goofi serves and an update is staged. The user starts goofi a second time from an icon:
/// no terminal, no output. The second start must not serve and must not refuse: it opens the
/// page of the goofi that serves and ends with success, at once, and it judges nothing. The
/// first start, from an icon too, opened its own page once.
fn second_icon_start(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.serve_icon("v2", &[])?;
    run.wait_serves(V1)?;
    let page = run.page();
    run.wait("the first start opens its page", |run| !run.opened().is_empty())?;
    run.shown(1, Some(&page), &["goofi stand-in", V1])?;
    run.apply(V1, "v2")?;
    let second = run.serve_icon("v2", &[])?;
    run.exited(second)?;
    if run.code(second) != Some(0) {
        return Err(format!("the second start from an icon ended with {:?}; it must end with 0; {}", run.code(second), run.evidence()));
    }
    run.shown(2, Some(&page), &["goofi stand-in", V1])?;
    if run.serves().as_deref() != Some(V1) {
        return Err(format!("the first goofi does not serve any more; {}", run.evidence()));
    }
    run.on_trial(V2, V1)?;
    run.settled(V2, V1, V2)
}

/// What an icon start cannot do, and where its user reads why.
#[derive(Clone, Copy, PartialEq)]
enum Refused {
    /// Another program holds the port: the version refuses.
    Port,
    /// `current` is damaged: the launcher refuses, and the installer is the repair.
    Record,
    /// No version tree can start: the launcher refuses.
    Trees,
}

/// A start from an icon that cannot serve. Its user has no terminal: the reason must be on a
/// page that the default browser is asked to open, with the action that repairs it. After the
/// repair goofi starts.
fn icon_refused(run: &mut Run, what: Refused) -> Result<String, String> {
    run.install()?;
    let (current, tree, away) = (run.root.dir().join("current"), run.root.version(V1), run.dir.join("away"));
    let (held, code, says): (Option<TcpListener>, i32, &[&str]) = match what {
        Refused::Port => (Some(TcpListener::bind(("127.0.0.1", run.port)).map_err(|e| format!("hold the port: {e}"))?), REFUSED, &["is not free", "another program uses it"]),
        Refused::Record => {
            fs::write(&current, [0u8; 64]).map_err(|e| format!("damage current: {e}"))?;
            (None, 70, &["is damaged", "Install goofi again"])
        }
        Refused::Trees => {
            fs::rename(&tree, &away).map_err(|e| format!("take the tree away: {e}"))?;
            (None, 70, &["holds no goofi version that can start", "run the goofi installer"])
        }
    };
    let launcher = run.serve_icon("v2", &[(PORT_WAIT_MS, "300")])?;
    run.exited(launcher)?;
    drop(held);
    run.shown(1, None, says)?;
    if run.code(launcher) != Some(code) || run.serves().is_some() {
        return Err(format!("the start must end with {code} and serve nothing; it ended with {:?}; {}", run.code(launcher), run.evidence()));
    }
    match what {
        Refused::Port => {}
        Refused::Record => {
            let (code, answer) = run.command_line("v2", &["--adopt", V1])?;
            if code != 0 {
                return Err(format!("`goofi --adopt` ended with {code} and said `{answer}`; {}", run.evidence()));
            }
        }
        Refused::Trees => fs::rename(&away, &tree).map_err(|e| format!("give the tree back: {e}"))?,
    }
    run.settled(V1, V1, V2)
}

/// The icon entry of this system starts goofi: the page opens, and no console window shows,
/// at the first start, after the update by the button (the launcher starts the new version)
/// and after one version back. Quit from the page ends it.
fn icon_entry(run: &mut Run) -> Result<String, String> {
    run.install()?;
    let before: BTreeSet<String> = os::windows().into_iter().collect();
    let port = run.port.to_string();
    let entry = run.launch("v2", &["--port", &port], &[], From::Entry)?;
    run.wait_serves(V1)?;
    let page = run.page();
    run.shown(1, Some(&page), &["goofi stand-in", V1])?;
    if os::icon_is_the_entry() {
        run.exited(entry)?;
        if run.code(entry) != Some(0) {
            return Err(format!("the icon entry must end with 0; it ended with {:?}", run.code(entry)));
        }
    }
    run.no_console(&before, "the first start")?;
    let answer = run.json("POST", "/api/update/apply");
    if answer["ok"] != Value::Bool(true) {
        return Err(format!("the button did not update: {answer}; {}", run.evidence()));
    }
    run.wait_serves(V2)?;
    // The update ends when its launcher let the records and the lock go: a step before that
    // is refused as busy, as the page says to the user.
    run.wait("version 2.0.0 is current, nothing waits and the update lock is free", |run| {
        run.current().as_deref() == Some(V2) && !run.something_waits() && run.root.try_lock().is_ok()
    })?;
    run.no_console(&before, "after the update")?;
    let answer = run.json("POST", "/api/update/rollback");
    if answer["ok"] != Value::Bool(true) {
        return Err(format!("one version back did not start: {answer}; {}", run.evidence()));
    }
    run.wait_serves(V1)?;
    run.wait("version 1.0.0 is current", |run| run.current().as_deref() == Some(V1))?;
    run.no_console(&before, "after one version back")?;
    let _ = run.http("POST", "/api/quit");
    run.gone()?;
    run.settled(V1, V2, V1)
}

/// Quit from the page of a goofi that an icon started: the version and its launcher end, and
/// the port, the session records and the update lock are free. The next icon start serves and
/// opens the page again.
fn quit_from_the_page(run: &mut Run) -> Result<String, String> {
    run.install()?;
    let launcher = run.serve_icon("v2", &[])?;
    run.wait_serves(V1)?;
    let pid = run.pid();
    let answer = run.json("POST", "/api/quit");
    if answer["ok"] != Value::Bool(true) {
        return Err(format!("Quit was refused: {answer}"));
    }
    run.quits(launcher, pid)?;
    run.serve_icon("v2", &[])?;
    run.wait_serves(V1)?;
    let page = run.page();
    run.shown(2, Some(&page), &["goofi stand-in", V1])?;
    run.settled(V1, V1, V2)
}

/// `goofi quit` on the command line ends the goofi that an icon started, as Quit on the page
/// does, and answers when it ended.
fn quit_from_the_command_line(run: &mut Run) -> Result<String, String> {
    run.install()?;
    let launcher = run.serve_icon("v2", &[])?;
    run.wait_serves(V1)?;
    let pid = run.pid();
    let (code, said) = run.command_line("v2", &["quit"])?;
    if code != 0 || !said.contains(r#""ok":true"#) {
        return Err(format!("`goofi quit` ended with {code} and said `{said}`; {}", run.evidence()));
    }
    // It answers after goofi ended: nothing waits for the case.
    if run.serves().is_some() || !run.port_is_free() {
        return Err(format!("`goofi quit` answered while goofi still serves; {}", run.evidence()));
    }
    run.quits(launcher, pid)?;
    run.serve_icon("v2", &[])?;
    run.wait_serves(V1)?;
    run.settled(V1, V1, V2)
}

/// Quit while a recording runs: the page and `goofi quit` are refused, goofi serves on; the
/// user confirms (`force=1`, `goofi quit --force`) and goofi ends.
fn quit_while_recording(run: &mut Run) -> Result<String, String> {
    run.install()?;
    let launcher = run.serve_icon("v2", &[])?;
    run.wait_serves(V1)?;
    let pid = run.pid();
    let _ = run.http("POST", "/api/recording/start");
    let page = run.json("POST", "/api/quit");
    let (code, said) = run.command_line("v2", &["quit"])?;
    if page["refused"] != "recording" || code != 1 || !said.contains(r#""refused":"recording""#) || run.serves().as_deref() != Some(V1) {
        return Err(format!("Quit while recording must be refused and goofi must serve on: the page answered {page}, `goofi quit` ended with {code} and said `{said}`; {}", run.evidence()));
    }
    let (code, said) = run.command_line("v2", &["quit", "--force"])?;
    if code != 0 {
        return Err(format!("`goofi quit --force` ended with {code} and said `{said}`; {}", run.evidence()));
    }
    run.quits(launcher, pid)?;
    run.settled(V1, V1, V2)
}

/// An icon start whose browser does not open: the program that opens the page ends with a
/// failure. goofi serves, and tells the user in the native way that the browser did not open,
/// with the URL of its page.
fn browser_fails(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.serve_icon("v2", &[(OPEN_FAILS, "1")])?;
    run.wait_serves(V1)?;
    let page = run.page();
    let seen = run.told_once(&["the browser did not open", &page])?;
    if run.serves().as_deref() != Some(V1) {
        return Err(format!("goofi does not serve after it told the user; {}", run.evidence()));
    }
    let state = run.settled(V1, V1, V2)?;
    Ok(format!("{seen}; {state}"))
}

/// An icon start that is refused (another program holds the port) and whose browser does not
/// open for the notice: goofi tells the user the reason in the native way, then ends.
fn refusal_untold(run: &mut Run) -> Result<String, String> {
    run.install()?;
    let held = TcpListener::bind(("127.0.0.1", run.port)).map_err(|e| format!("hold the port: {e}"))?;
    let launcher = run.serve_icon("v2", &[(OPEN_FAILS, "1"), (PORT_WAIT_MS, "300")])?;
    let seen = run.told_once(&["is not free", "another program uses it"])?;
    run.exited(launcher)?;
    drop(held);
    if run.code(launcher) != Some(REFUSED) {
        return Err(format!("the refused start must end with {REFUSED}; it ended with {:?}; {}", run.code(launcher), run.evidence()));
    }
    let state = run.settled(V1, V1, V2)?;
    Ok(format!("{seen}; {state}"))
}

/// The commands of goofi, typed in the shell of the system on a terminal: `goofi` says the URL
/// and serves, and the prompt comes back only after the interrupt key ended it; `goofi help` and
/// `goofi update status` write their text there, and the prompt comes back after it. The
/// defect `entry-typed` types the icon entry; `one-program` makes that entry the one program of
/// both, a GUI program that takes the console of its parent.
fn terminal(run: &mut Run) -> Result<String, String> {
    run.install()?;
    let program = match run.breaks {
        Some("entry-typed" | "one-program") => run.world.bins.entry.clone().ok_or("this build has no icon entry")?,
        _ => run.world.bins.launcher.clone(),
    };
    let mut shell = os::Shell::start(&run.environment("v2"))?;
    run.wait("the shell shows its prompt", |_| shell.screen().contains(os::PROMPT))?;
    let typed = format!("{} --port {}", os::quoted(&program), run.port);
    let says = format!("serves {}", run.page());
    shell.line(&typed)?;
    // What the terminal shows, not the server: the text reaches the screen after the port
    // answers, through every process between the version and the terminal.
    run.wait("the terminal says that goofi serves, or the prompt comes back", |_| {
        let screen = after(&shell.screen(), &typed);
        screen.contains(&says) || screen.contains(os::PROMPT)
    })
    .map_err(|e| format!("{e}; the terminal shows `{}`", shell.screen()))?;
    let screen = after(&shell.screen(), &typed);
    if screen.contains(os::PROMPT) || !screen.contains(&says) {
        return Err(format!("`goofi`: the terminal must show `{says}` and no prompt while goofi serves; it shows `{screen}`"));
    }
    shell.interrupt()?;
    run.wait("the prompt comes back after the interrupt key", |run| after(&shell.screen(), &typed).contains(os::PROMPT) && run.port_is_free())?;
    run.gone()?;
    for (words, says) in [("help", "goofi quit [--force]"), ("update status", r#""ok":true"#)] {
        let typed = format!("{} {words}", os::quoted(&program));
        shell.line(&typed)?;
        run.wait(&format!("the prompt comes back after `goofi {words}`"), |_| after(&shell.screen(), &typed).contains(os::PROMPT))?;
        let screen = after(&shell.screen(), &typed);
        if !screen.split(os::PROMPT).next().is_some_and(|before| before.contains(says)) {
            return Err(format!("`goofi {words}`: the terminal must show `{says}` before the prompt comes back; it shows `{screen}`"));
        }
    }
    drop(shell);
    run.settled(V1, V1, V2)
}

/// What the terminal shows after the last time that `typed` was echoed there.
fn after(screen: &str, typed: &str) -> String {
    screen.rfind(typed).map_or(String::new(), |at| screen[at + typed.len()..].to_string())
}

/// The uninstaller runs while a version waits for its trial: every record of the install goes,
/// the pending one and the tree of the version that waited too. Nothing of the install is left.
fn uninstall_while_waiting(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let (code, answer) = run.command_line("v2", &["--uninstall"])?;
    let left: Vec<String> = fs::read_dir(run.root.dir()).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    match code == 0 && left.is_empty() {
        true => Ok("removed: nothing is left of the install".into()),
        false => Err(format!("`goofi --uninstall` ended with {code}, said `{answer}` and left {left:?}")),
    }
}

/// The uninstaller and a second run of the installer come while a version is on trial: its
/// launcher holds the lock and is about to start it. Both must be refused and change nothing,
/// and the trial goes on to its end.
fn installers_during_a_trial(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let hold = Hold::new(run, "hold-launcher");
    run.serve("v2", &hold.faults("trial-begun"))?;
    hold.reached(run, "trial-begun")?;
    let before = run.state();
    for words in [&["--uninstall"][..], &["--adopt", V1]] {
        let (code, answer) = run.command_line("v2", words)?;
        if code == 0 || !answer.contains("another goofi process") || run.state() != before {
            return Err(format!("`goofi {}` during a trial must be refused and change nothing; it ended with {code} and said `{answer}`; before: {before}; {}", words.join(" "), run.evidence()));
        }
    }
    hold.release()?;
    run.wait_serves(V2)?;
    run.settled(V2, V1, V2)
}

/// The installer of the installed version runs again while a newer version waits for its trial
/// (a repair, or the same download opened twice). It must change nothing: the version that
/// waits still waits, and the next start tries it.
fn second_install_while_waiting(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let before = run.state();
    let (code, answer) = run.command_line("v2", &["--adopt", V1])?;
    if code != 0 || run.state() != before {
        return Err(format!("`goofi --adopt {V1}` ended with {code}, said `{answer}` and changed the records; before: {before}; {}", run.evidence()));
    }
    run.on_trial(V2, V1)?;
    run.settled(V2, V1, V2)
}

/// A trial ended with no record of its end, and the user runs the installer of that version.
/// That is the user's word for this version, as "Try again" is: the next start tries it.
fn installer_of_the_unfinished(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let launcher = run.serve("v2", &[(KILL, "trial-begun")])?;
    run.killed(launcher, "trial-begun")?;
    run.exited(launcher)?;
    run.asks(V2, V1, &[])?;
    run.stop();
    let (code, answer) = run.command_line("v2", &["--adopt", V2])?;
    if code != 0 {
        return Err(format!("`goofi --adopt {V2}` ended with {code} and said `{answer}`; {}", run.evidence()));
    }
    run.on_trial(V2, V1)?;
    run.settled(V2, V1, V2)
}

/// The failure record is damaged and nothing waits. goofi starts: the record decides nothing
/// then. The page names the file, and `update cancel` from the page removes it.
fn failure_record_damaged(run: &mut Run) -> Result<String, String> {
    run.install()?;
    let path = run.root.dir().join("update-error.json");
    fs::write(&path, [0u8; 64]).map_err(|e| format!("damage the failure record: {e}"))?;
    run.serve("v2", &[])?;
    run.wait_serves(V1)?;
    let status = run.json("GET", "/api/update/status");
    let said = status["failure_message"].as_str().unwrap_or_default();
    if status["refused"] != "damaged" || !said.contains(&*path.to_string_lossy()) || !said.contains("is damaged") || !path.exists() {
        return Err(format!("the page must say that the failure record is damaged: {status}; {}", run.evidence()));
    }
    let answer = run.json("POST", "/api/update/cancel");
    if answer["ok"] != Value::Bool(true) || answer["removed"][0] != "update-error.json" || path.exists() {
        return Err(format!("the page did not remove the damaged record: {answer}; {}", run.evidence()));
    }
    let status = run.json("GET", "/api/update/status");
    if status["ok"] != Value::Bool(true) || !status["failure_message"].is_null() {
        return Err(format!("the page still names a failure: {status}; {}", run.evidence()));
    }
    run.settled(V1, V1, V2)
}

/// How a record cannot be read.
#[derive(Clone, Copy, PartialEq)]
enum Unread {
    /// The system refuses the read: a directory has the name of the file.
    Refused,
    /// The file holds zeros, as a file that was not flushed can after a power loss.
    Damaged,
}

/// The record `file` cannot be read at a start. goofi must not start from it as from an absent
/// record: it ends, names the file, and removes nothing. With the record readable again, or
/// repaired by the action that the message names, the next start goes on.
fn unreadable_record(run: &mut Run, file: &str, how: Unread) -> Result<String, String> {
    run.install()?;
    let staged = file == "next.json";
    if staged {
        run.apply(V1, "v2")?;
    }
    let (path, kept) = (run.root.dir().join(file), run.dir.join("kept"));
    let io = |e: std::io::Error| format!("make {file} unreadable: {e}");
    match how {
        Unread::Refused => fs::rename(&path, &kept).and_then(|()| fs::create_dir(&path)).map_err(io)?,
        Unread::Damaged => fs::write(&path, [0u8; 64]).map_err(io)?,
    }
    let trees = run.trees();
    let launcher = run.serve("v2", &[])?;
    run.wait("the launcher ends, or a version serves", |run| run.ended(launcher) || run.serves().is_some())?;
    if let Some(version) = run.serves() {
        return Err(format!("goofi serves {version} from a record that it could not read; {}", run.evidence()));
    }
    let said = run.log(launcher);
    let named = said.contains(&*path.to_string_lossy()) && said.contains(if how == Unread::Refused { "cannot read" } else { "is damaged" });
    if run.code(launcher) == Some(0) || !named || run.trees() != trees {
        return Err(format!("goofi must end, name {file} and remove nothing (trees before: {}); {}", trees.join(","), run.evidence()));
    }
    match (how, staged) {
        (Unread::Refused, _) => fs::remove_dir(&path).and_then(|()| fs::rename(&kept, &path)).map_err(|e| format!("give {file} back: {e}"))?,
        // The messages name these two repairs.
        (Unread::Damaged, true) => {
            let (code, answer) = run.command_line("v2", &["update", "cancel"])?;
            if code != 0 || !said.contains("goofi update cancel") {
                return Err(format!("`goofi update cancel` ended with {code} and said `{answer}`; {}", run.evidence()));
            }
        }
        (Unread::Damaged, false) => {
            let (code, answer) = run.command_line("v2", &["--adopt", V1])?;
            if code != 0 || !said.contains("Install goofi again") {
                return Err(format!("`goofi --adopt` ended with {code} and said `{answer}`; {}", run.evidence()));
            }
        }
    }
    match (how, staged) {
        (Unread::Refused, true) => run.settled(V2, V1, V2),
        _ => run.settled(V1, V1, V2),
    }
}

/// The ready mark cannot be read when the trial's time is over, and the version serves. The
/// launcher does not know that the version is silent: it must not stop it and must not go back.
fn mark_unreadable(run: &mut Run) -> Result<String, String> {
    run.install()?;
    run.apply(V1, "v2")?;
    let hold = Hold::new(run, "hold-launcher");
    let [point, file] = hold.faults("trial-waits");
    let launcher = run.serve("v2", &[point, file, (TRIAL_SECONDS, "2")])?;
    hold.reached(run, "trial-waits")?;
    run.wait_serves(V2)?;
    let (mark, kept) = (run.root.dir().join("ready"), run.dir.join("kept"));
    fs::rename(&mark, &kept).and_then(|()| fs::create_dir(&mark)).map_err(|e| format!("make the mark unreadable: {e}"))?;
    hold.release()?;
    run.wait("the launcher passes its deadline", |run| run.log(launcher).contains("does not know whether") || run.ended(launcher) || !run.waits(V2))?;
    if !run.log(launcher).contains("does not know whether") || run.serves().as_deref() != Some(V2) {
        return Err(format!("LOST: the launcher judged a version whose mark it could not read; {}", run.evidence()));
    }
    // The trial has no end yet: the version serves, and its launcher waits for it.
    run.undecided(V2, V1, false)?;
    fs::remove_dir(&mark).and_then(|()| fs::rename(&kept, &mark)).map_err(|e| format!("give the mark back: {e}"))?;
    run.settled(V2, V1, V2)
}

/// The events of a trace file, in the order in which they were written, with their times in
/// microseconds.
fn events(trace: &Path) -> Vec<(u128, String)> {
    let text = fs::read_to_string(trace).unwrap_or_default();
    text.lines().filter_map(|line| {
        let mut words = line.splitn(3, ' ');
        let at = words.next()?.parse().ok()?;
        Some((at, words.nth(1)?.to_string()))
    }).collect()
}

/// `wanted` is in `events`, in this order. Answers the first event that is not.
fn in_order(events: &[(u128, String)], wanted: &[&str]) -> Result<(), String> {
    let mut rest = events.iter();
    for name in wanted {
        if !rest.any(|(_, event)| event == name) {
            let all: Vec<&str> = events.iter().map(|(_, event)| event.as_str()).collect();
            return Err(format!("`{name}` is not in its place in the order {wanted:?}; the trace: {}", all.join(", ")));
        }
    }
    Ok(())
}

/// One update with a trace of every flush, every durable rename and every removal.
fn traced(run: &mut Run, release: &str) -> Result<Vec<(u128, String)>, String> {
    run.install()?;
    let trace = run.dir.join("trace");
    run.apply_with(V1, release, &[(TRACE, trace.as_os_str())])?;
    run.serve(release, &[(TRACE, trace.to_str().expect("a path of the case"))])?;
    run.wait_serves(V2)?;
    run.wait("2.0.0 is current", |run| !run.something_waits())?;
    // The launcher writes the end of the commit after the last record of it is gone.
    run.wait("the trace has the end of the commit", |_| events(&trace).iter().any(|(_, event)| event == "commit-end"))?;
    Ok(events(&trace))
}

/// The order in which an update reaches the disk. This reads the calls, not the disk: it shows
/// that each step is flushed before the step that relies on it, not that a flush holds.
fn flush_order(run: &mut Run) -> Result<String, String> {
    let events = traced(run, "v2")?;
    // The tree is whole on the disk before it has its name; it has its name before the record
    // that names it is written.
    in_order(&events, &["apply-begin", "unpacked", "write-out asset.txt", "flush-tree", "durable 2.0.0", "flush next.json", "durable next.json", "apply-end"])?;
    // The mark is on the disk before the version answers.
    in_order(&events, &["flush ready", "durable ready", "serves"])?;
    // `previous` before `current`, `current` before the removal of the mark and of the pending
    // record: every prefix of this is a state that the next start ends.
    in_order(&events, &["durable ready", "commit-begin", "flush previous", "durable previous", "flush current", "durable current", "remove ready", "remove next.json", "commit-end"])?;
    run.settled(V2, V1, V2)
}

type Body = Box<dyn Fn(&mut Run) -> Result<String, String>>;

/// What a case does against the build of the protocol before round 12.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Base {
    /// It needs a hook that the build does not have: it does not run there.
    No,
    /// It shows a defect of that build: it must fail there.
    Fails,
    /// That build holds the case on this system, for the reason given: the row is printed.
    Holds(&'static str),
}

/// One row of the matrix.
pub struct Case {
    pub group: &'static str,
    pub name: String,
    /// The defect that is on. The case must then fail.
    pub breaks: Option<&'static str>,
    pub base: Base,
    /// The stop request that the case gives: the machine must have the means for it.
    pub needs: Option<Stop>,
    /// Why this BROKEN row is no control on this system: it is printed and must not fail.
    pub tells: Option<&'static str>,
    body: Body,
}

/// Every case, in the order of an update: apply and staging, trial, commit, cleanup, the
/// refused writes, the stop requests, the refused starts, the cancel, the unreadable records
/// and the flush order. A case runs with no defect and then with each defect of `breaks`: those
/// BROKEN rows must fail.
pub fn cases() -> Vec<Case> {
    let mut all: Vec<Case> = Vec::new();
    let mut add = |group: &'static str, name: &str, base: Base, breaks: &[&'static str], body: fn(&mut Run) -> Result<String, String>| {
        for breaks in [None].into_iter().chain(breaks.iter().copied().map(Some)) {
            // The one request that a machine with no desktop may have no means for.
            let needs = name.starts_with("the close of the terminal").then_some(Stop::Close);
            // Where a stop request interrupts the one thread of the launcher, the launcher
            // cannot see the end of its version before its handler ran.
            let tells = match breaks {
                Some("stop-fails") if !os::handler_is_a_thread() => Some("the handler of a stop request interrupts the thread of the launcher that reads the end of the version, so the launcher always knows of the request"),
                // A program of a Unix system has a terminal only by its session, and a shell
                // waits for every program: one program serves the terminal and the icon.
                Some("entry-console" | "one-program") if !os::console_windows() => Some("a program of this system gets no console window from the system, and its shell waits for every program"),
                _ => None,
            };
            all.push(Case { group, name: name.to_string(), breaks, base: if breaks.is_none() { base } else { Base::No }, needs, tells, body: Box::new(body) });
        }
    };
    add("apply", "kill the version at download-mid", Base::No, &[], |run| apply_kill(run, "download-mid", false));
    add("apply", "kill the version at download-done", Base::No, &["early-pending"], |run| apply_kill(run, "download-done", false));
    add("staging", "kill the version at unpack-mid", Base::No, &[], |run| apply_kill(run, "unpack-mid", false));
    add("staging", "kill the version at unpack-mid, apply again with no start between", Base::No, &["inplace"], |run| apply_twice(run, "unpack-mid"));
    add("staging", "kill the version at staged", Base::No, &[], |run| apply_kill(run, "staged", false));
    add("staging", "kill the version at renamed", Base::No, &[], |run| apply_kill(run, "renamed", false));
    add("apply", "kill the version at part-next.json", Base::No, &["inplace"], |run| apply_kill(run, "part-next.json", false));
    add("apply", "kill the version at pending-written", Base::No, &[], |run| apply_kill(run, "pending-written", true));
    // A trial that ended with no record of its end: the next start asks, and tries nothing.
    add("trial", "kill the launcher at trial-begun: the next start asks, `goofi update retry` tries again", Base::No, &["try-unfinished", "no-retry"], begun_then_died);
    add("trial", "kill the launcher at trial-begun, twice, each with `goofi update retry`", Base::No, &["count-starts"], killed_twice);
    add("trial", "refuse the write of the record that the trial began", Base::No, &["begun-unchecked"], begin_refused);
    add("trial", "the system refuses to run the version on trial", Base::No, &["spawn-is-verdict"], spawn_refused);
    add("trial", "a refused start of the version on trial, and another process asks for the update lock before the next decision", Base::No, &["relock"], spawn_refused_lock_asked);
    add("trial", "a serve start while another process holds the update lock", Base::No, &["busy-silent"], busy_start);
    add("trial", "kill the launcher at trial-spawned", Base::No, &[], |run| trial_kill(run, "trial-spawned", Some(V2), V2));
    add("trial", "a version that outlived its launcher makes itself current", Base::No, &["no-self-settle"], outlived);
    add("trial", "the version and its launcher die after the ready mark", Base::No, &["mark-second"], died_after_the_mark);
    // The mark of one launcher: the control needs a version that does not make itself current.
    add("trial", "kill the launcher at trial-spawned, start a second one on the port", Base::No, &["private-ready,no-self-settle"], second_start);
    add("trial", "kill the version at part-ready", Base::No, &[], |run| trial_kill(run, "part-ready", Some(V1), V1));
    add("trial", "kill the version at ready-written", Base::No, &[], |run| trial_kill(run, "ready-written", None, V2));
    add("commit", "kill the launcher at ready-seen", Base::No, &[], |run| trial_kill(run, "ready-seen", Some(V2), V2));
    add("commit", "kill the launcher at part-previous", Base::No, &[], |run| trial_kill(run, "part-previous", Some(V2), V2));
    add("commit", "kill the launcher at commit-previous", Base::No, &["pending-first"], |run| trial_kill(run, "commit-previous", Some(V2), V2));
    add("commit", "kill the launcher at part-current", Base::No, &[], |run| trial_kill(run, "part-current", Some(V2), V2));
    add("commit", "kill the launcher at commit-current", Base::No, &[], |run| trial_kill(run, "commit-current", Some(V2), V2));
    add("commit", "kill the launcher at commit-logged", Base::No, &[], |run| trial_kill(run, "commit-logged", Some(V2), V2));
    add("commit", "refuse the write of current", Base::No, &["commit-unchecked"], commit_refused);
    add("trial", "the version reports ready while the launcher goes back", Base::No, &["one-read"], ready_while_going_back);
    add("cleanup", "kill the launcher at part-update-error.json", Base::No, &[], |run| abandon_kill(run, "part-update-error.json", false));
    add("cleanup", "kill the launcher at abandon-decided", Base::No, &[], |run| abandon_kill(run, "abandon-decided", true));
    add("cleanup", "kill the launcher at abandon-noted", Base::No, &["reason-last"], |run| abandon_kill(run, "abandon-noted", true));
    add("cleanup", "kill the launcher at abandon-moved", Base::No, &[], |run| abandon_kill(run, "abandon-moved", true));
    add("cleanup", "refuse the removal of the pending record", Base::No, &["abandon-unchecked"], abandon_refused);
    add("cleanup", "kill the launcher at sweep-moved", Base::No, &["gc-inuse"], sweep_kill);
    // A stop request before ready. A launcher of the build before takes no stop request: where
    // the system's own answer ends it, it cannot judge, and the case holds there by that.
    let plain = |stop: Stop| if stop.ends_a_plain_launcher() { Base::Holds("the request ends the launcher of that build with its version") } else { Base::Fails };
    add("stop", "the interrupt key before the version is ready", plain(Stop::Interrupt), &["judge-stopped", "end-unrecorded"], |run| stop_before_ready(run, Stop::Interrupt));
    add("stop", "the quit key before the version is ready", plain(Stop::Quit), &["judge-stopped"], |run| stop_before_ready(run, Stop::Quit));
    add("stop", "the close of the terminal before the version is ready", plain(Stop::Close), &["judge-stopped"], |run| stop_before_ready(run, Stop::Close));
    add("stop", "the interrupt key while goofi starts again for the update", Base::No, &["start-stopped"], stop_while_restarting);
    add("stop", "`goofi --version` is the first start after the update", Base::Fails, &["judge-stopped"], prints_and_ends);
    add("stop", "a stop from the page before the launcher saw the ready mark", Base::No, &["judge-stopped"], stop_from_the_page);
    add("stop", "the version takes the interrupt key itself and ends before the handler of the launcher ran", Base::No, &["stop-fails"], stop_taken_by_the_version);
    // A start that the environment refuses.
    add("refused", "another program holds the port", Base::Fails, &["refusal-is-verdict", "end-unrecorded"], port_taken);
    add("refused", "a second goofi on the port of one that serves", Base::Fails, &["refusal-is-verdict"], second_goofi);
    add("refused", "refuse the write of the ready mark", Base::Fails, &["refusal-is-verdict", "serve-unmarked"], |run| write_refused(run, "write-ready"));
    add("refused", "refuse the write of the session record", Base::No, &["refusal-is-verdict", "serve-unmarked"], |run| write_refused(run, "write-session"));
    // A version that never becomes ready and takes the launcher with it.
    add("cancel", "a start that dies with the launcher: three more starts serve the version before and ask; discard from the page", Base::Fails, &["try-unfinished", "begun-late"], asked_after_a_dead_start);
    add("cancel", "a start that dies with the launcher, then \"Try again\" from the page", Base::No, &["no-retry"], retried_from_the_page);
    add("cancel", "a start that dies with the launcher, then `update apply` again: it is not the user's word", Base::No, &["apply-rearms"], apply_is_not_the_word);
    add("cancel", "a start that dies with the launcher, then `goofi update cancel`", Base::Fails, &["no-cancel"], cancel_after_a_dead_start);
    add("cancel", "cancel while a process of the version waits before its ready report", Base::No, &["serve-forgotten"], cancel_under_a_version);
    add("cancel", "cancel from the page before the restart", Base::No, &[], cancel_from_the_page);
    // A record that cannot be read.
    add("record", "the system refuses the read of current", Base::Fails, &["absent-unreadable"], |run| unreadable_record(run, "current", Unread::Refused));
    add("record", "the system refuses the read of next.json", Base::Fails, &["absent-unreadable"], |run| unreadable_record(run, "next.json", Unread::Refused));
    add("record", "current is damaged, the installer repairs it", Base::Fails, &["absent-unreadable"], |run| unreadable_record(run, "current", Unread::Damaged));
    add("record", "next.json is damaged, `goofi update cancel` removes it", Base::Fails, &["absent-unreadable"], |run| unreadable_record(run, "next.json", Unread::Damaged));
    add("record", "the ready mark cannot be read when the time of the trial is over", Base::No, &["absent-unreadable"], mark_unreadable);
    add("record", "the failure record is damaged and nothing waits", Base::No, &["absent-unreadable"], failure_record_damaged);
    // A user with no terminal: what a start from an icon shows, and where.
    add("icon", "a second start from an icon opens the page of the goofi that serves", Base::No, &["second-refused"], second_icon_start);
    add("icon", "another program holds the port at a start from an icon", Base::No, &["silent-refusal"], |run| icon_refused(run, Refused::Port));
    add("icon", "current is damaged at a start from an icon", Base::No, &["silent-refusal"], |run| icon_refused(run, Refused::Record));
    add("icon", "no version can start at a start from an icon", Base::No, &[], |run| icon_refused(run, Refused::Trees));
    add("icon", "the icon entry: the page opens and no console window shows, at the first start, after the update and after one version back", Base::No, &["entry-console"], icon_entry);
    add("icon", "the browser does not open at a start from an icon: goofi tells the URL in the native way", Base::No, &["untold"], browser_fails);
    add("icon", "a refused start from an icon whose browser does not open: goofi tells why in the native way", Base::No, &["untold"], refusal_untold);
    add("terminal", "`goofi`, `goofi help` and `goofi update status` in the shell of the system: the text, then the prompt", Base::No, &["entry-typed", "one-program"], terminal);
    // Quit: one op from the page and from the command line.
    add("quit", "Quit from the page: nothing of goofi is left, and the next icon start serves", Base::No, &["quit-restarts"], quit_from_the_page);
    add("quit", "`goofi quit` ends the goofi that an icon started", Base::No, &["no-quit"], quit_from_the_command_line);
    add("quit", "Quit while a recording runs is refused until the user confirms", Base::No, &["quit-records"], quit_while_recording);
    // The installer and the uninstaller beside an update.
    add("install", "the uninstaller while a version waits for its trial", Base::No, &["uninstall-short"], uninstall_while_waiting);
    add("install", "the uninstaller and the installer while a version is on trial", Base::No, &["nolock"], installers_during_a_trial);
    add("install", "the installer of the installed version while a newer version waits", Base::No, &[], second_install_while_waiting);
    add("install", "the installer of a version whose first start did not finish", Base::No, &[], installer_of_the_unfinished);
    // Durability: the order of the calls.
    add("durable", "the order of the flushes of an update", Base::No, &["lazy-rename", "no-sync", "no-barrier"], flush_order);
    all
}

/// The case for a build that has no kill point after the start of the version.
pub fn outside_case() -> Case {
    Case { group: "trial", name: "kill the launcher from outside after it started the version, start a second one on the port".into(), breaks: None, base: Base::No, needs: None, tells: None, body: Box::new(second_start_from_outside) }
}

/// How one row must end.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Must {
    /// Hold in every run.
    Hold,
    /// Fail in every run: a BROKEN row, or a row against a build with the defect.
    Fail,
    /// Nothing: the row is printed for the record.
    Tell,
}

/// Run `case` `runs` times. Answers whether it did what it `must`, and the lines to print. A
/// case whose stop request this machine cannot give does not run: its line says why.
pub fn run(world: &World, case: &Case, runs: u32, must: Must) -> (bool, Vec<String>) {
    let label = format!("{}{}: {}", case.group, case.breaks.map(|b| format!(" BROKEN({b})")).unwrap_or_default(), case.name);
    if let Some(Err(why)) = case.needs.map(os::can) {
        return (true, vec![format!("[matrix] {label}: NOT RUN: {why}")]);
    }
    let must = if case.tells.is_some() { Must::Tell } else { must };
    let begun = Instant::now();
    let results: Vec<Result<String, String>> = (0..runs).map(|_| Run::new(world, case.breaks).and_then(|mut run| (case.body)(&mut run))).collect();
    let took = begun.elapsed().as_secs();
    let good = results.iter().filter(|r| r.is_ok()).count() as u32;
    let mut lines = Vec::new();
    let ok = match must {
        Must::Hold => {
            lines.push(format!("[matrix] {label}: held {good} of {runs} ({took} s)"));
            good == runs
        }
        Must::Fail => {
            lines.push(format!("[matrix] {label}: failed {} of {runs} ({took} s)", runs - good));
            good == 0
        }
        Must::Tell => {
            lines.push(format!("[matrix] {label}: observed, held {good} of {runs} ({took} s)"));
            true
        }
    };
    lines.extend(case.tells.map(|why| format!("    not a control on this system: {why}")));
    let mut seen = BTreeSet::new();
    for result in &results {
        let text = match result {
            Ok(state) => format!("    held: {state}"),
            Err(why) => format!("    failed: {why}"),
        };
        // Process ids and times differ from run to run: one line for each kind of result.
        let kind: String = text.chars().filter(|c| !c.is_ascii_digit()).collect();
        if seen.insert(kind) {
            lines.push(text);
        }
    }
    (ok, lines)
}

/// The forms of the flush of a tree that `cost` measures: a short name, what it is, and the
/// switches that make it.
pub const FORMS: [(&str, &str, Option<&str>); 7] = [
    ("round12", "round 12: the whole flush of each file after its write, one thread", Some("flush-each")),
    ("after-1", "the whole flush of each file after all the writes, one thread", Some("flush-full,pool-1")),
    ("after-8", "the whole flush of each file after all the writes, 8 threads", Some("flush-full")),
    // On Linux and Windows the two calls are one: these forms are the two above.
    ("split-1", "each file given to the drive after all the writes, one thread, then one whole flush", Some("pool-1")),
    ("split-8", "as it is: each file given to the drive after all the writes, 8 threads, then one whole flush", None),
    ("split-32", "as it is, with 32 threads", Some("pool-32")),
    ("none", "BROKEN(no-sync): nothing flushed", Some("no-sync")),
];

/// What a durable `apply` costs: the time of `apply`, of its two passes over the tree and of the
/// commit, for a version of `BIG_FILES` files, `runs` times in each of `forms`. Answers the
/// lines to print.
pub fn cost(world: &World, runs: u32, forms: &[String]) -> Result<Vec<String>, String> {
    let span = |events: &[(u128, String)], from: &str, to: &str| -> Result<u128, String> {
        let at = |name: &str| events.iter().find(|(_, event)| event == name).map(|(at, _)| *at).ok_or_else(|| format!("the trace has no `{name}`"));
        Ok(at(to)?.saturating_sub(at(from)?))
    };
    let mut lines = Vec::new();
    for (name, what, breaks) in FORMS.into_iter().filter(|(name, ..)| forms.is_empty() || forms.iter().any(|form| form == name)) {
        let (mut applies, mut writes, mut flushes, mut commits, mut counts) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), String::new());
        for _ in 0..runs {
            let mut run = Run::new(world, breaks)?;
            let events = traced(&mut run, "v2big")?;
            applies.push(span(&events, "apply-begin", "apply-end")?);
            writes.push(span(&events, "unpack-begin", "unpacked")?);
            flushes.push(span(&events, "unpacked", "flushed")?);
            commits.push(span(&events, "commit-begin", "commit-end")?);
            let count = |prefix: &str| events.iter().filter(|(_, event)| event.starts_with(prefix)).count();
            counts = format!("{} whole flushes of a file, {} files given to the drive", count("flush-file") + count("flush-tree"), count("write-out "));
        }
        let ms = |micros: Option<&u128>| micros.copied().unwrap_or(0) as f64 / 1000.0;
        let range = |times: &[u128]| format!("{:.0} to {:.0} ms", ms(times.iter().min()), ms(times.iter().max()));
        lines.push(format!("[cost] {name} ({what}): apply {}, of that the writes {} and the flushes {}; commit {} ({runs} runs; {BIG_FILES} files; {counts})", range(&applies), range(&writes), range(&flushes), range(&commits)));
    }
    Ok(lines)
}

/// What the opener of this system does with the page of goofi, and with a notice: a start from
/// an icon, a second one, and one that the port refuses, with no program in place of the
/// browser. An observation: it says what happened on this machine and judges nothing. Answers
/// the lines to print.
pub fn opener(world: &World) -> Vec<String> {
    let mut lines = Vec::new();
    let mut run = match Run::new(world, None) {
        Ok(run) => run,
        Err(e) => return vec![format!("[opener] not run: {e}")],
    };
    let readers = |run: &Run| -> Vec<String> { run.json("GET", "/api/seen")["seen"].as_array().map(|all| all.iter().filter_map(|one| one.as_str().map(str::to_string)).collect()).unwrap_or_default() };
    let read_by = |run: &Run, more_than: usize, wait: Duration| -> (Vec<String>, u64) {
        let begun = Instant::now();
        while readers(run).len() <= more_than && begun.elapsed() < wait {
            std::thread::sleep(Duration::from_millis(250));
        }
        (readers(run), begun.elapsed().as_secs())
    };
    let mut observe = || -> Result<(), String> {
        run.install()?;
        let port = run.port.to_string();
        let first = run.launch("v1", &["open", "--port", &port], &[], From::Desktop)?;
        run.wait_serves(V1)?;
        let (read, after) = read_by(&run, 0, Duration::from_secs(60));
        lines.push(format!("[opener] a start from an icon: after {after} s the page was read by {read:?}; the launcher said `{}`", run.log(first)));
        let second = run.launch("v1", &["open", "--port", &port], &[], From::Desktop)?;
        run.exited(second)?;
        let (again, after) = read_by(&run, read.len(), Duration::from_secs(30));
        lines.push(format!("[opener] a second start from an icon: it ended with {:?}; after {after} s the page was read by {again:?}; it said `{}`", run.code(second), run.log(second)));
        run.stop();
        run.wait("the first goofi ends", |run| run.ended(first))?;
        let held = TcpListener::bind(("127.0.0.1", run.port)).map_err(|e| format!("hold the port: {e}"))?;
        let begun = Instant::now();
        let third = run.launch("v1", &["open", "--port", &port], &[(PORT_WAIT_MS, "500")], From::Desktop)?;
        run.exited(third)?;
        drop(held);
        lines.push(format!("[opener] a start from an icon while another program holds the port: it ended with {:?} after {} s and said `{}`", run.code(third), begun.elapsed().as_secs(), run.log(third)));
        Ok(())
    };
    if let Err(e) = observe() {
        lines.push(format!("[opener] the observation stopped: {e}"));
    }
    lines
}

/// The program that stands for the default browser (`--opened <url>`): read the page at `url`
/// and write the URL and what was read as one line of the file that `GOOFI_OPEN_LOG` names.
pub fn opened(url: &str) -> u8 {
    if std::env::var_os(OPEN_FAILS).is_some() {
        return 1;
    }
    let read = || -> Option<String> {
        let (address, path) = url.strip_prefix("http://")?.split_once('/')?;
        let mut stream = TcpStream::connect(address).ok()?;
        stream.set_read_timeout(Some(Duration::from_secs(10))).ok()?;
        write!(stream, "GET /{path} HTTP/1.1\r\nHost: {address}\r\nUser-Agent: update-matrix\r\nConnection: close\r\n\r\n").ok()?;
        let mut answer = String::new();
        stream.read_to_string(&mut answer).ok()?;
        answer.split_once("\r\n\r\n").map(|(_, body)| body.to_string())
    };
    let line = serde_json::json!({ "url": url, "body": read().unwrap_or_default() }).to_string();
    let Some(log) = std::env::var_os(OPEN_LOG) else { return 2 };
    match File::options().append(true).create(true).open(log).and_then(|mut log| log.write_all(format!("{line}\n").as_bytes())) {
        Ok(()) => 0,
        Err(_) => 3,
    }
}
