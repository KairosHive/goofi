//! The CLI session: the serve command line the binary parses, then the client library against the
//! real `/exec` door — target resolution over the machine's sessions, every phrase reachable, the
//! batch as one undo step, and the raw read round-tripped through NPY. The spawned
//! binary's argv-to-process path is e2e's.

use goofi_bridge::text::Style;
use goofi_cli::client;
use goofi_supervisor::session;
use goofi_tests::Goofi;

fn lines(cmds: &[&str]) -> Vec<String> {
    cmds.iter().map(|c| c.to_string()).collect()
}

/// One entry's rendered text, for a command that must succeed.
fn ok(url: &str, cmd: &str) -> String {
    let entries = client::exec(url, &lines(&[cmd]), Style::COMPACT)
        .unwrap_or_else(|e| panic!("`{cmd}` was refused: {e}"));
    entries.into_iter().next().map(|e| e["text"].as_str().unwrap_or_default().to_string()).unwrap_or_default()
}

#[test]
fn the_serve_command_line_reads_its_flags_and_names_what_it_refuses() {
    let parse = |args: &[&str]| goofi_cli::parse_args(args.iter().map(|s| s.to_string()));
    let bare = parse(&[]).expect("no arguments is a valid invocation");
    assert_eq!((bare.port, bare.bind.as_str()), (None, "127.0.0.1"), "the port is the doors' to decide");
    let cli = parse(&["--port", "9001", "--extra-nodes", "theirs", "--bind", "a",
                      "--extra-nodes", "mine", "--bind", "0.0.0.0", "--load", "patch.gfi"])
        .expect("a well-formed invocation");
    assert_eq!((cli.port, cli.bind.as_str(), cli.load.as_deref()), (Some(9001), "0.0.0.0", Some("patch.gfi")),
               "a repeated --bind replaces");
    assert_eq!(cli.extra_nodes, ["theirs", "mine"], "…while --extra-nodes adds");
    assert!(!cli.boot_only && !cli.help, "the boot-only door is the environment's, never a flag");
    for flag in ["--port", "--bind", "--extra-nodes", "--load"] {
        let err = parse(&[flag]).expect_err(&format!("`{flag}` alone must not be ignored"));
        assert!(err.contains(flag), "the message names the flag: {err}");
    }
    assert!(parse(&["--port", "nope"]).unwrap_err().contains("--port"));
    assert!(parse(&["--frobnicate"]).unwrap_err().contains("unknown argument `--frobnicate`"));

    for safe in ["127.0.0.1", "localhost", "::1", "127.0.0.53"] {
        assert!(goofi_cli::exposure_warning(safe).is_none(), "`{safe}` is this machine");
    }
    for open in ["0.0.0.0", "::", "192.168.7.5", "goofi.local"] {
        let warn = goofi_cli::exposure_warning(open).unwrap_or_else(|| panic!("`{open}` warns"));
        assert!(warn.contains(open) && warn.contains("shell") && warn.contains("no authentication"),
                "the warning names the address, the exposure and that nothing else guards it: {warn}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_shell_finds_its_server_and_drives_the_whole_vocabulary_through_exec() {
    // The one test here that touches the process-global env, so it is nobody else's.
    let tmp = goofi_tests::scratch("cli-home");
    let _ = std::fs::remove_dir_all(&tmp);
    std::env::set_var("GOOFI_HOME", &tmp);
    std::env::remove_var("GOOFI_SESSION");

    // The server is in-process (`serve_app`): the harness holds THIS process's session, and the
    // record under test is written here, as the binary's serve path writes its own.
    let g = Goofi::new();
    let base = g.serve().await;
    let url = format!("http://{}", base.trim_start_matches("ws://"));
    let _sole = goofi_tests::sole_session();
    let id = goofi_tests::session_id();
    goofi_tests::session().0.lock().record_url(&url);

    // A record nobody holds is DEAD: not listed, and left for the server's sweep; the held one
    // is listed. Records are named per process: another run of this suite shares the listing.
    let gone = format!("long_gone_{}", std::process::id());
    let dead = session::system_dir(&gone);
    std::fs::create_dir_all(&dead).unwrap();
    std::fs::write(dead.join("session.json"), format!(r#"{{"id":"{gone}","url":"http://127.0.0.1:1"}}"#)).unwrap();
    let rows = session::sessions();
    assert!(rows.iter().any(|s| s.id == id && s.url == url), "{rows:?}");
    assert!(rows.iter().all(|s| s.id != gone) && dead.exists(), "a list reads only: {rows:?}");
    goofi_supervisor::session::sweep_dead();
    assert!(!dead.exists(), "the sweep removes it; the live one stays");

    // The listing is machine-wide, so only named rows are asserted. A second held session makes
    // the bare resolution ambiguous, and it says so by naming both.
    let peer = session::Session::hold().unwrap();
    let busy = peer.id().to_string();
    peer.record_url("http://127.0.0.1:1");
    let listed = |who: &str| session::sessions().iter().any(|s| s.id == who);
    assert!(listed(&busy) && listed(&id), "both alive: {:?}", session::sessions());
    session::sweep_dead();
    assert!(listed(&busy) && listed(&id), "cleanup keeps both published sessions: {:?}", session::sessions());
    let why = client::resolve_target().unwrap_err();
    assert!(why.contains("several") && why.contains(&busy) && why.contains(&id), "{why}");
    // GOOFI_SESSION breaks the tie — and one naming NOTHING is refused by pointing at
    // the listing.
    std::env::set_var("GOOFI_SESSION", "no_such_goofi");
    let why = client::resolve_target().unwrap_err();
    assert!(why.contains("no_such_goofi") && why.contains("session list"), "{why}");
    std::env::set_var("GOOFI_SESSION", &id);
    let target = client::resolve_target().unwrap();
    assert_eq!(target.id, id);
    // Released cleanly: gone from the listing at once.
    drop(peer);
    assert!(!listed(&busy) && listed(&id), "{:?}", session::sessions());

    // Every phrase is reachable through the real door: `--help` on each resolves and answers.
    let ops: serde_json::Value = serde_json::from_str(&ok(&url, "op list")).unwrap();
    let all: Vec<String> = ops["ops"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["op"].as_str().unwrap().to_string())
        .collect();
    assert!(all.len() > 40, "the whole registry rides the index: {}", all.len());
    for phrase in &all {
        let text = ok(&url, &format!("{phrase} --help"));
        assert!(text.contains(phrase) && text.contains("answers:"),
                "`{phrase} --help` explains itself, result shape included: {text}");
    }
    // The reserved client set is pinned AS the list, and help teaches the door words.
    assert_eq!(
        goofi_bridge::ops::RESERVED,
        ["help", "session list", "completions"]
    );
    let top = ok(&url, "help");
    assert!(top.contains("session list") && top.contains("node"), "{top}");
    let group = ok(&url, "help node");
    assert!(group.contains("node param edit"), "a group listing: {group}");
    let err = client::exec(&url, &lines(&["frobnicate"]), Style::COMPACT).unwrap_err();
    assert!(err.contains("unknown op"), "{err}");

    // Completion is a vocabulary read: every candidate is `word<TAB>doc`, and the walk follows
    // the phrase tree — groups with their own doc line, then an op's flags.
    let complete = |line: &str| ok(&url, &format!("op complete --line '{line}'"));
    let top = complete("");
    assert!(top.lines().any(|l| l.starts_with("node\t") && l.contains("one node instance")),
            "a group word completes with its own doc: {top}");

    // A param edit lands on the graph, and a multi-line batch is ONE undo step.
    let born: serde_json::Value =
        serde_json::from_str(&ok(&url, "node add --type LFO --name osc")).unwrap();
    let uid = born["uid"].as_str().unwrap().to_string();
    ok(&url, &format!("node param edit {uid} lfo/sfreq --value 99"));
    assert_eq!(
        g.doc()["nodes"][&uid]["params"]["lfo"]["sfreq"]["value"], 99.0,
        "the edit reached the graph"
    );
    // …and completion turns LIVE: a `uid` position offers the patch's own nodes, by the NAME a
    // human types, with the uid riding in the doc column.
    assert!(ok(&url, "op complete --line 'node edit '")
                .contains(&format!("osc\t(signal:LFO) {uid}")),
            "a uid position completes from the graph");
    // A node reference is the uid OR the unique name — resolved server-side, in the one
    // namespace nd() reads, so every transport takes both and the endpoint's node half follows.
    ok(&url, "node param edit osc lfo/sfreq --value 55");
    assert_eq!(
        g.doc()["nodes"][&uid]["params"]["lfo"]["sfreq"]["value"], 55.0,
        "the name reached the same node"
    );
    let why = client::exec(&url, &lines(&["node state nosuch"]), Style::COMPACT).unwrap_err();
    assert!(why.contains("names no node"), "{why}");
    let batch = lines(&[
        "node add --type Buffer --name win",
        "node add --type Buffer --name sink",
    ]);
    assert_eq!(client::exec(&url, &batch, Style::COMPACT).unwrap().len(), 2);
    // Both halves of a wire spelled by name, made and taken back — the round-trip proves both
    // endpoint spellings resolve to the same wire.
    ok(&url, "link add osc/out win/input");
    let gone: serde_json::Value =
        serde_json::from_str(&ok(&url, "link remove osc/out win/input")).unwrap();
    assert_eq!(gone["removed"], true, "the named wire was there to remove");
    // One history for every shell: an undo takes back the last write whoever made it, and the
    // batch is one step of it.
    let d: serde_json::Value = serde_json::from_str(&ok(&url, "node add --type Buffer")).unwrap();
    ok(&url, "undo");
    assert!(g.doc()["nodes"][d["uid"].as_str().unwrap()].is_null(), "the undo took back the last add");
    assert_eq!(g.doc()["nodes"].as_object().unwrap().len(), 3, "the three adds before it still stand");
    ok(&url, "undo"); // the named wire's removal
    ok(&url, "undo"); // the named wire
    ok(&url, "undo"); // the batch, as one step
    assert_eq!(
        g.doc()["nodes"].as_object().unwrap().len(), 1,
        "one undo took back the whole batch"
    );

    // `--raw` round-trips: the entry's rendered form IS the NPY bytes, ready for a pipe.
    let npy = g.until("a frame to reach the raw read", |_| {
        let entries =
            client::exec(&url, &lines(&[&format!("node snapshot {uid}/out --raw")]), Style::COMPACT).unwrap();
        Some(client::rendered(&entries[0])).filter(|bytes| bytes.starts_with(b"\x93NUMPY"))
    });
    let hlen = u16::from_le_bytes([npy[8], npy[9]]) as usize;
    assert!((npy.len() - 10 - hlen).is_multiple_of(4) && npy.len() > 10 + hlen, "a whole f32 payload");

    // goofi's Python environments, through the same door. One that its variable moves is made
    // at that place and wiped at that place, and the other stays as it was.
    let row = |name: &str| {
        let envs: serde_json::Value = serde_json::from_str(&ok(&url, "env list")).unwrap();
        envs["envs"].as_array().unwrap().iter().find(|e| e["name"] == name).cloned().unwrap_or_else(|| panic!("no `{name}` in {envs}"))
    };
    assert!(row("nodes")["made"] == true && row("expressions")["made"] == true, "the build made both");
    let moved = tmp.join("expressions elsewhere");
    std::env::set_var("GOOFI_ENV_EXPRESSIONS", &moved);
    assert_eq!(row("expressions")["path"].as_str(), moved.to_str(), "the variable names the place");
    assert_eq!(row("expressions")["made"], false);
    ok(&url, "env create expressions");
    assert_eq!(row("expressions")["made"], true, "made where the variable says");
    assert!(ok(&url, "env packages expressions").contains("numpy"), "with what goofi needs in it");
    // A goofi that runs uses its environments: a wipe is for a shell with none running, and
    // a shell that names a goofi that is not there is not that shell.
    let why = client::exec(&url, &lines(&["env wipe expressions"]), Style::COMPACT).unwrap_err();
    assert!(why.contains("stop it") && moved.exists(), "{why}");
    std::env::set_var(goofi_supervisor::session::ENV, "no such goofi");
    assert!(!client::alone(), "a goofi runs, whichever one the shell names");
    std::env::remove_var(goofi_supervisor::session::ENV);
    let (expressions, runtime) = (goofi_supervisor::layout::PythonEnv::Expressions, goofi_supervisor::layout::runtime());
    // An environment that goofi made is goofi's to make again where it stands. On the Python
    // of another version's tree, which this start removes, it is made on this version's.
    #[cfg(unix)]
    {
        let (other, config) = (runtime.root().join(format!("0.0.0-cli-{}", std::process::id())), moved.join("pyvenv.cfg"));
        std::os::unix::fs::symlink(runtime.versioned(), &other).unwrap();
        let on_other = std::fs::read_to_string(&config).unwrap().replace(runtime.versioned().to_str().unwrap(), other.to_str().unwrap());
        std::fs::write(&config, on_other).unwrap();
        let made = goofi_build::python::ensure(expressions);
        std::fs::remove_file(&other).unwrap();
        made.expect("made again on this version's Python");
        assert!(goofi_supervisor::layout::venv_prefix(&moved).is_some_and(|python| python.starts_with(runtime.versioned())), "it stands on this version's Python");
    }
    // And with its interpreter gone, as after that tree went.
    std::fs::remove_file(goofi_supervisor::layout::venv_python(&moved).expect("its interpreter")).unwrap();
    goofi_build::python::ensure(expressions).expect("made again where it stood");
    assert_eq!(row("expressions")["made"], true);
    // Two environments at one place would each remove the other.
    std::env::set_var("GOOFI_ENV_NODES", &moved);
    let one = goofi_build::python::ensure(expressions);
    std::env::remove_var("GOOFI_ENV_NODES");
    assert!(one.is_err_and(|why| why.contains("GOOFI_ENV_NODES")), "one place for two environments is refused");
    goofi_build::python::wipe(expressions).expect("an environment is removed");
    assert!(!moved.exists() && row("nodes")["made"] == true, "the wipe took that one alone");
    // The variable can name any directory: one that holds files and is no environment stays.
    std::fs::create_dir_all(&moved).unwrap();
    std::fs::write(moved.join("notes.txt"), "mine").unwrap();
    let why = goofi_build::python::wipe(expressions).unwrap_err();
    assert!(why.contains("no Python environment") && moved.join("notes.txt").exists(), "{why}");
    assert!(goofi_build::python::ensure(expressions).is_err() && moved.join("notes.txt").exists(), "nor does the making of one remove it");
    // One place has one path: a name that goes through goofi's environments and out again
    // is the directory it reaches.
    let beside = moved.strip_prefix(runtime.root().parent().unwrap()).expect("the scratch is beside the runtime");
    std::env::set_var("GOOFI_ENV_EXPRESSIONS", runtime.versioned().join("python").join("../../..").join(beside));
    assert_eq!(runtime.python(expressions), moved, "a path through goofi's tree is no place in it");
    std::env::set_var("GOOFI_ENV_EXPRESSIONS", &moved);
    // Nor an environment that goofi did not make: there its removal is the user's word.
    std::fs::write(moved.join("pyvenv.cfg"), "").unwrap();
    let why = goofi_build::python::ensure(expressions).unwrap_err();
    assert!(why.contains("env wipe expressions") && moved.join("notes.txt").exists(), "{why}");
    // Among goofi's own environments all is goofi's: what a making left half done goes.
    let own = runtime.versioned().join("python").join(format!("half made {}", std::process::id()));
    std::env::set_var("GOOFI_ENV_EXPRESSIONS", &own);
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("lib"), "").unwrap();
    goofi_build::python::wipe(expressions).expect("the remainder goes");
    assert!(!own.exists());
    let why = client::exec(&url, &lines(&["env wipe nothing"]), Style::COMPACT).unwrap_err();
    assert!(why.contains("expressions") && why.contains("nodes"), "the refusal names what there is: {why}");
    std::env::remove_var("GOOFI_ENV_EXPRESSIONS");
    // A shell with no goofi to ask runs an `env` op itself, and no other op.
    let alone = goofi_bridge::ops::env::run("env list", serde_json::json!({})).expect("an env op").expect("the list");
    assert_eq!(alone["envs"].as_array().map(Vec::len), Some(2), "{alone}");
    assert!(goofi_bridge::ops::env::run("node add", serde_json::json!({})).is_none());

    let _ = std::fs::remove_dir_all(&tmp);
}
