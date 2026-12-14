//! `goofi-app`: the stand-in for a goofi version. It serves one page with its version and the
//! update button's two calls, `/api/update/check` and `/api/update/apply`, and it leaves with the
//! restart code so that the launcher starts the new version on the same port. A start that the
//! environment refuses (the port, the install folder) ends with `REFUSED` and says why. The page
//! asks the user about a version whose first start did not finish (`/api/update/retry`,
//! `/api/update/cancel`), and it shows every text that the launcher has for a user.
//!
//! `goofi-app open` is the start from an icon: when a goofi of this install serves on the port,
//! it opens that page and ends with success; else it serves and opens its own page; and a
//! refusal is a notice in the browser. When the browser does not open, the user reads the URL
//! in the native way of the system.
//!
//! Quit is one op: the page's button (`/api/quit`) and `goofi quit` end every goofi of this
//! install that serves, and the launcher with it. While a recording runs it is refused unless
//! the user confirms (`force=1`, `goofi quit --force`).
//!
//! One program file stands for every version in the tests: it reads its version from the
//! `tree.json` beside it, and a `behaviour.json` beside it can make it a version that fails.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use goofi_update::layout::{Refusal, Session};
use goofi_update::{fault, os, page, update, Root, REFUSED, RESTART};
use serde_json::{json, Value};

struct App {
    root: Root,
    version: String,
    /// The version tree this program runs from.
    here: PathBuf,
    /// Stands for an armed recording: a restart would cut it.
    recording: AtomicBool,
    session: Mutex<Option<Session>>,
    /// Who asked for the page: the `User-Agent` of each request, for a test that looks for a
    /// browser.
    seen: Mutex<Vec<String>>,
}

fn refused(e: &Refusal) -> Value {
    json!({ "ok": false, "refused": e.kind, "message": e.message })
}

fn answer<T: serde::Serialize>(result: Result<T, Refusal>) -> Value {
    match result {
        Ok(value) => {
            let mut value = serde_json::to_value(value).unwrap_or(Value::Null);
            if let Some(map) = value.as_object_mut() {
                map.insert("ok".into(), Value::Bool(true));
            }
            value
        }
        Err(e) => refused(&e),
    }
}

const PAGE: &str = r#"<!doctype html><meta charset="utf-8"><title>goofi stand-in</title>
<h1>goofi stand-in</h1><p>version <b id="version">@VERSION@</b></p>
<button id="update">Check for updates</button> <button id="quit">Quit goofi</button> <span id="say"></span>
<p id="question" hidden><span id="asks"></span>. <button id="retry">Try again</button> <button id="discard">Discard the update</button></p>
<script>
const say = t => document.getElementById('say').textContent = t;
const post = p => fetch(p, { method: 'POST' }).then(r => r.json());
const restarted = () => {
	say('Restarting ...');
	const wait = setInterval(async () => {
		const v = await fetch('/api/version').then(r => r.json()).catch(() => null);
		if (v && v.version !== '@VERSION@') { clearInterval(wait); location.reload(); }
	}, 300);
};
document.getElementById('retry').onclick = async () => {
	const a = await post('/api/update/retry');
	if (!a.ok) return say(a.message);
	document.getElementById('question').hidden = true;
	restarted();
};
document.getElementById('discard').onclick = async () => {
	const a = await post('/api/update/cancel');
	document.getElementById('question').hidden = a.ok;
	say(a.ok ? 'The update was discarded' : a.message);
};
document.getElementById('quit').onclick = async () => {
	let a = await post('/api/quit');
	if (!a.ok && a.refused === 'recording' && confirm(a.message + '. Quit now?')) a = await post('/api/quit?force=1');
	say(a.ok ? 'goofi ended. You can close this page.' : a.message);
};
document.getElementById('update').onclick = async () => {
	const c = await post('/api/update/check');
	if (!c.ok) return say(c.message);
	if (c.state === 'up_to_date' && c.installed === c.running) return say('goofi ' + c.installed + ' is the newest version');
	if (c.state === 'managed') return say('Update with: ' + c.command);
	say('Installing ' + (c.version || c.installed) + ' ...');
	const a = await post('/api/update/apply');
	if (!a.ok) return say(a.message);
	restarted();
};
fetch('/api/update/status').then(r => r.json()).then(s => {
	if (s.failure_message) say(s.failure_message);
	if (s.question) { document.getElementById('asks').textContent = s.question; document.getElementById('question').hidden = false; }
});
</script>"#;

/// Leave with `code`: the answer is on the wire first, and the session's record is released.
/// With `RESTART` the launcher starts again.
fn leave(app: &App, stream: &mut TcpStream, code: i32) -> ! {
    let _ = stream.flush();
    let _ = stream.shutdown(std::net::Shutdown::Both);
    drop(app.session.lock().ok().and_then(|mut s| s.take()));
    std::process::exit(code);
}

/// The current version, when this session runs an older one and no version waits: another
/// session installed it, and this one only has to restart.
fn behind(app: &App) -> Result<Option<String>, Refusal> {
    let waits = app.root.pending()?.is_some();
    Ok(app.root.current()?.filter(|c| *c != app.version && !waits))
}

fn respond(stream: &mut TcpStream, status: &str, kind: &str, body: &str) {
    let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}", body.len());
}

fn handle(app: &App, mut stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut head = Vec::new();
    let mut buf = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") && head.len() < 8192 {
        match stream.read(&mut buf) {
            Ok(n) if n > 0 => head.extend_from_slice(&buf[..n]),
            _ => break,
        }
    }
    let head = String::from_utf8_lossy(&head);
    let mut words = head.split_whitespace();
    let (method, target) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let json_out = |stream: &mut TcpStream, value: &Value| respond(stream, "200 OK", "application/json", &value.to_string());
    match (method, path) {
        ("GET", "/") => {
            let agent = head.lines().find_map(|line| line.split_once(':').filter(|(name, _)| name.eq_ignore_ascii_case("user-agent")).map(|(_, value)| value.trim().to_string()));
            if let Ok(mut seen) = app.seen.lock() {
                seen.push(agent.unwrap_or_default());
            }
            respond(&mut stream, "200 OK", "text/html; charset=utf-8", &PAGE.replace("@VERSION@", &app.version))
        }
        ("GET", "/api/seen") => json_out(&mut stream, &json!({ "seen": *app.seen.lock().expect("the list of readers") })),
        ("GET", "/api/version") => json_out(&mut stream, &json!({ "version": app.version, "pid": std::process::id(), "console": os::console() })),
        // Read from the version tree at request time, as goofi reads shipped nodes and Python
        // files: a tree that is removed under a running session breaks this.
        ("GET", "/asset") => match std::fs::read_to_string(app.here.join("asset.txt")) {
            Ok(text) => respond(&mut stream, "200 OK", "text/plain", &text),
            Err(e) => respond(&mut stream, "500 Internal Server Error", "text/plain", &format!("asset of {}: {e}", app.version)),
        },
        ("GET", "/api/update/status") => {
            let status = update::status(&app.root);
            // A record that cannot be read is what the page says, in place of the last failure.
            let said = match &status {
                Ok(status) => status.last_failure.as_ref().map(|f| f.message()),
                Err(e) => Some(e.message.clone()),
            };
            let mut status = answer(status);
            status["version"] = json!(app.version);
            status["failure_message"] = json!(said);
            status["recording"] = json!(app.recording.load(Ordering::Relaxed));
            json_out(&mut stream, &status)
        }
        // Quit: the user ends goofi. It is a stop request: the launcher ends with the version
        // and judges nothing. The defect `quit-records`: a recording is cut with no question.
        ("POST", "/api/quit") => {
            if app.recording.load(Ordering::Relaxed) && !query.contains("force=1") && !fault::broken("quit-records") {
                let e = Refusal::new("recording", "a recording is running; Quit would end it. Stop the recording, or confirm Quit");
                return json_out(&mut stream, &refused(&e));
            }
            json_out(&mut stream, &json!({ "ok": true }));
            // The defect `quit-restarts`: the version asks its launcher for a new start.
            leave(app, &mut stream, if fault::broken("quit-restarts") { RESTART } else { 0 });
        }
        ("POST", "/api/update/cancel") => json_out(&mut stream, &answer(update::cancel(&app.root))),
        ("POST", "/api/update/check") => {
            let mut value = answer(update::check(&app.root));
            value["running"] = json!(app.version);
            json_out(&mut stream, &value)
        }
        // The background half of the button: fetch and stage, and keep running.
        ("POST", "/api/update/download") => json_out(&mut stream, &answer(update::apply(&app.root))),
        // The user's click: stage if that was not done, then restart into the new version.
        // `retry` is "Try again" for a version whose first start did not finish: the same
        // restart, into the trial.
        ("POST", "/api/update/apply") | ("POST", "/api/update/rollback") | ("POST", "/api/update/retry") => {
            if app.recording.load(Ordering::Relaxed) && !query.contains("force=1") {
                let e = Refusal::new("recording", "a recording is running; a restart would end it. Stop the recording, or confirm the restart");
                return json_out(&mut stream, &refused(&e));
            }
            let result = match (path.rsplit('/').next(), behind(app)) {
                (Some("rollback"), _) => update::rollback(&app.root),
                (Some("retry"), _) => update::retry(&app.root),
                (_, Ok(Some(version))) => Ok(update::Applied { version, from: app.version.clone() }),
                (_, Ok(None)) => update::apply(&app.root),
                (_, Err(e)) => Err(e),
            };
            let done = result.is_ok();
            let mut value = answer(result);
            if done {
                value["restarting"] = json!(true);
            }
            json_out(&mut stream, &value);
            if done {
                leave(app, &mut stream, RESTART);
            }
        }
        ("POST", "/api/recording/start") | ("POST", "/api/recording/stop") => {
            app.recording.store(path.ends_with("start"), Ordering::Relaxed);
            json_out(&mut stream, &json!({ "ok": true, "recording": path.ends_with("start") }))
        }
        _ => respond(&mut stream, "404 Not Found", "text/plain", "no such route"),
    }
}

/// One request to the goofi on `port` of this machine, and its answer.
fn ask(port: u16, method: &str, path: &str, wait: Duration) -> Option<Value> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    stream.set_read_timeout(Some(wait)).ok()?;
    write!(stream, "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").ok()?;
    let mut text = String::new();
    let _ = stream.read_to_string(&mut text);
    serde_json::from_str(text.split_once("\r\n\r\n")?.1).ok()
}

/// Who holds `port`, for the user: a goofi answers with its version.
fn holder(port: u16) -> String {
    let version = ask(port, "GET", "/api/version", Duration::from_secs(2)).and_then(|body| Some(body["version"].as_str()?.to_string()));
    match version {
        Some(version) => format!("goofi {version} already runs there: open http://127.0.0.1:{port}/, or close that goofi first"),
        None => format!("another program uses it: close that program, or start goofi with another port (`goofi --port {}`)", port.wrapping_add(1)),
    }
}

/// The start is refused by the environment: say why, in the browser too for a start from an
/// icon, and answer the exit code of a refusal.
fn refuse(opens: bool, text: &str) -> i32 {
    eprintln!("{text}");
    if opens && !page::notice(text) {
        eprintln!("goofi: no browser read this text");
    }
    REFUSED
}

/// `opens`: the start is from an icon (`goofi open`).
fn serve(app: App, port: u16, behaviour: &Value, opens: bool) -> i32 {
    fault::kill_point("serve-begun");
    if let Some(code) = behaviour["exit_at_start"].as_i64() {
        eprintln!("goofi-app {}: this version ends at start with {code}", app.version);
        return code as i32;
    }
    if behaviour["hang_at_start"].as_bool() == Some(true) {
        loop {
            std::thread::sleep(Duration::from_secs(3600));
        }
    }
    // The version before this one may still hold the port for an instant.
    let deadline = Instant::now() + fault::port_wait(update::PORT_WAIT);
    let listener = loop {
        let e = match TcpListener::bind(("127.0.0.1", port)) {
            Ok(listener) => break listener,
            Err(e) => e,
        };
        // A session record with a held lock is a goofi of this install that serves: no guess
        // from an answer on the port, and no wait. A start from an icon wanted the page: that
        // goofi has it.
        if let Some(runs) = app.root.sessions().ok().and_then(|all| all.into_iter().find(|s| s.port == port)) {
            // The defect `second-refused`: a second start from an icon is a refusal.
            if opens && !fault::broken("second-refused") && page::open(&page::url(port)).is_ok() {
                eprintln!("goofi {} already runs: the browser was asked to open its page {}.", runs.version, page::url(port));
                return 0;
            }
            return refuse(opens, &format!("goofi {} did not start: port {port} is not free ({e}); goofi {} already runs there: open {}, or close that goofi first.", app.version, runs.version, page::url(port)));
        }
        if Instant::now() > deadline {
            return refuse(opens, &format!("goofi {} did not start: port {port} is not free ({e}); {}.", app.version, holder(port)));
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    // A session with no record is a tree that the next sweep removes under it.
    match app.root.hold_session(&app.version, port) {
        Ok(session) => *app.session.lock().expect("the session slot") = Some(session),
        Err(e) if fault::broken("serve-unmarked") => eprintln!("goofi-app {}: no session record: {e}", app.version),
        Err(e) => return refuse(opens, &format!("goofi {} did not start: goofi cannot write to its install folder {} ({e}). Make room on the disk or give the folder back its write right, then start goofi again.", app.version, app.root.dir().display())),
    }
    // Ready means: the server is bound. The report is on the disk before the first answer, so
    // a version that answered is a version that is kept. One that cannot report does not serve.
    if let Err(e) = update::ready(&app.root, &app.version) {
        return refuse(opens, &format!("goofi {} did not start: {}. Start goofi again when that is repaired.", app.version, e.message));
    }
    fault::trace("serves");
    eprintln!("goofi-app {} serves http://127.0.0.1:{port}/ (pid {})", app.version, std::process::id());
    // The page of a version that the launcher started again is open already. The server does
    // not wait for the browser.
    if opens && std::env::var_os(page::SHOWN_ENV).is_none() {
        let (url, version) = (page::url(port), app.version.clone());
        std::thread::spawn(move || {
            if let Err(e) = page::show(&url) {
                eprintln!("goofi {version}: the browser did not open ({e}); the page is {url}");
            }
        });
    }
    let app = Arc::new(app);
    for stream in listener.incoming().flatten() {
        let app = app.clone();
        std::thread::spawn(move || handle(&app, stream));
    }
    0
}

/// How long `goofi quit` waits for the goofi that it ended to let its port and records go.
const QUIT_WAIT: Duration = Duration::from_secs(30);

/// `goofi quit`: the op of the page's Quit, for a terminal. Every goofi of this install that
/// serves ends; this answers when their records and ports are free, or why not.
fn quit(root: &Root, force: bool) -> Value {
    let sessions = match root.sessions() {
        Ok(sessions) => sessions,
        Err(e) => return json!({ "ok": false, "refused": "record", "message": e.message() }),
    };
    let path = if force { "/api/quit?force=1" } else { "/api/quit" };
    for session in &sessions {
        match ask(session.port, "POST", path, Duration::from_secs(10)) {
            Some(answer) if answer["ok"] == json!(true) => {}
            Some(answer) => return answer,
            None => return json!({ "ok": false, "refused": "silent", "message": format!("goofi {} on port {} did not answer", session.version, session.port) }),
        }
    }
    let deadline = Instant::now() + QUIT_WAIT;
    let ended = |root: &Root| {
        let held = root.sessions().unwrap_or_default();
        sessions.iter().all(|s| !held.iter().any(|h| h.pid == s.pid) && TcpListener::bind(("127.0.0.1", s.port)).is_ok())
    };
    while !ended(root) {
        if Instant::now() > deadline {
            return json!({ "ok": false, "refused": "silent", "message": format!("goofi did not end in {} s", QUIT_WAIT.as_secs()) });
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    json!({ "ok": true, "ended": sessions.iter().map(|s| s.version.clone()).collect::<Vec<_>>() })
}

/// What `goofi help` says.
const USAGE: &str = "goofi, the stand-in of the update prototype
  goofi [--port P]        serve, and say the URL of the page
  goofi open [--port P]   serve if no goofi serves, and open the page in the browser
  goofi quit [--force]    end the goofi that serves (--force: also while it records)
  goofi update STEP       check, apply, rollback, retry, cancel, status, verify
  goofi help              this text";

/// `goofi update <step>`: the same steps as the button, for a terminal and for tests.
fn command(root: &Root, step: &str) -> i32 {
    let value = match step {
        "check" => answer(update::check(root)),
        "apply" => answer(update::apply(root)),
        "rollback" => answer(update::rollback(root)),
        "retry" => answer(update::retry(root)),
        // The defect `no-cancel`: goofi has no such step.
        "cancel" if !fault::broken("no-cancel") => answer(update::cancel(root)),
        "status" => answer(update::status(root)),
        "verify" => {
            let faults = update::faults(root);
            json!({ "ok": faults.is_empty(), "faults": faults, "current": root.current().ok().flatten() })
        }
        other => json!({ "ok": false, "refused": "usage", "message": format!("unknown step `{other}`: check, apply, rollback, retry, cancel, status, verify") }),
    };
    println!("{value}");
    i32::from(value["ok"] == json!(false))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let here = std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from)).unwrap_or_default();
    let read = |name: &str| std::fs::read(here.join(name)).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).unwrap_or(Value::Null);
    let version = read("tree.json")["version"].as_str().unwrap_or("0.0.0").to_string();
    let behaviour = read("behaviour.json");
    let root = Root::discover().unwrap_or_else(|_| Root::at("."));
    // A version that takes a stop request itself ends with success: the launcher can see the end
    // of the version before its own handler ran, and an end with a failure is a verdict.
    if behaviour["takes_stop"].as_bool() == Some(true) {
        // The test delays the handler of the launcher alone.
        std::env::remove_var("GOOFI_UPDATE_SLOW_AT");
        os::stop::watch();
        // The defect `stop-fails`: the version ends a stop request with a failure code.
        let code = if fault::broken("stop-fails") { 3 } else { 0 };
        std::thread::spawn(move || loop {
            if os::stop::asked() {
                std::process::exit(code);
            }
            std::thread::sleep(Duration::from_millis(5));
        });
    }
    let code = match args.first().map(String::as_str) {
        Some("--probe") if behaviour["probe_fail"].as_bool() == Some(true) => 9,
        Some("--probe") | Some("--version") => {
            println!("goofi-app {version}");
            0
        }
        Some("update") => command(&root, args.get(1).map_or("status", String::as_str)),
        Some("help") => {
            println!("{USAGE}");
            0
        }
        Some("quit") => {
            // The defect `no-quit`: goofi has no such command.
            let value = match fault::broken("no-quit") {
                true => json!({ "ok": false, "refused": "usage", "message": "unknown command `quit`" }),
                false => quit(&root, args.iter().any(|a| a == "--force")),
            };
            println!("{value}");
            i32::from(value["ok"] != json!(true))
        }
        word => {
            let port = args.iter().position(|a| a == "--port").and_then(|i| args.get(i + 1)).and_then(|p| p.parse().ok()).unwrap_or(8700);
            let app = App { root, version, here, recording: AtomicBool::new(false), session: Mutex::new(None), seen: Mutex::new(Vec::new()) };
            serve(app, port, &behaviour, word == Some(page::OPEN))
        }
    };
    std::process::exit(code);
}
