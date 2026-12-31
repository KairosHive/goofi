//! Python nodes, driven the way a user drives them: a `.py` file in the patch's workspace, probed,
//! registered, added to the graph and run in a child of its own.

use goofi_tests::{f32s, hex, install, require_python, j, text, Goofi, Uid};

/// Set a consumer to free-run, so it produces with nothing wired upstream.
fn free_run(g: &Goofi, uid: Uid, hz: f64) {
    g.set_param(uid, "common", "autotrigger", true);
    g.set_param(uid, "common", "max_frequency", hz);
}

const AFFINE: &str = r#"
import goofi
class Affine(goofi.SignalNode):
    INPUTS = {"data": goofi.DataType.ARRAY}
    OUTPUTS = {"out": goofi.DataType.ARRAY}
    PARAMS = {"gain": {"factor": goofi.NumParam(1, 0, 100, int=True)}}
    def setup(self):
        self._base = 10
    def process(self, data):
        return {"out": data.data * self.params.gain.factor + self._base}
"#;

#[test]
fn a_python_file_in_the_workspace_becomes_a_node_that_runs_and_takes_its_params() {
    let _py = require_python();
    let g = Goofi::new();
    let ty = install(&g, "affine.py", AFFINE);
    assert_eq!(ty, "Affine", "the type is named after the file stem");

    let row = g.row("signal:Affine");
    assert_eq!(row["input_slots"]["data"], "ARRAY", "{row}");
    assert_eq!(row["output_slots"]["out"], "ARRAY", "{row}");
    assert_eq!(row["params"]["gain"]["factor"]["value"], 1, "{row}");

    let src = g.add("_TestConst");
    g.set_param(src, "constant", "value", 1.0);
    let node = g.add("Affine");
    let probe = g.probe(node, "out");
    g.set_param(node, "gain", "factor", 3);
    g.link(src, "out", node, "data");

    // 1*3 + 10 = 13: the 10 proves `setup` ran in the child, the 3 that a live param crossed.
    g.until("the affine node's frame", |_| probe.latest().filter(|d| f32s(d)[0] == 13.0));

    g.set_param(node, "gain", "factor", 0);
    g.until("the re-parameterized node", |_| {
        probe.latest().filter(|d| f32s(d)[0] == 10.0).map(|_| ())
    });
    assert!(g.error(node).is_none(), "a healthy python node carries no error");
}

/// A node that launches an agent of its own: the harness plane from a node.
const SPAWNER: &str = r#"
import goofi
class Spawner(goofi.SignalNode):
    OUTPUTS = {"out": goofi.DataType.STRING}
    PRODUCER = True
    def setup(self):
        self.id = goofi.agent.spawn("_sh")
    def process(self):
        return {"out": self.id}
"#;

#[test]
fn a_python_node_reaches_the_harness_plane_and_the_server_sees_what_it_spawned() {
    // The harness plane is the SESSION's, whichever process spawned into it: what the node's own
    // process launches, the server lists and stops.
    let _py = require_python();
    let g = Goofi::new();
    let at = goofi_supervisor::layout::config_file();
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(&at, format!("{}\n[[agents]]\nname = \"_sh\"\ncommand = \"sh\"\n", goofi_supervisor::layout::DEFAULT_CONFIG)).unwrap();
    install(&g, "spawner.py", SPAWNER);
    let node = g.add("Spawner");
    let probe = g.probe(node, "out");
    let id = g.until("the node's instance id", |_| probe.latest().and_then(|d| text(&d).map(str::to_string)));
    let roster = g.call("agent list", j!({}));
    let row = roster["instances"].as_array().unwrap().iter().find(|i| i["id"] == id)
        .unwrap_or_else(|| panic!("the server does not list the node's instance: {roster}")).clone();
    assert_eq!(row["harness"], "_sh", "{row}");
    assert_eq!(row["state"], "running", "{row}");

    // The server stops it, the owner reaps it, and the roster is where both read the outcome.
    g.call("agent stop", j!({ "instance": id }));
    g.until("the instance exited", |g| {
        g.call("agent list", j!({}))["instances"].as_array().unwrap().iter()
            .find(|i| i["id"] == id).filter(|i| i["state"] == "exited").map(|_| ())
    });
    g.call("agent stop", j!({ "instance": id }));
    g.until("the instance dismissed", |g| {
        (!g.call("agent list", j!({}))["instances"].as_array().unwrap().iter().any(|i| i["id"] == id)).then_some(())
    });
}

#[test]
fn a_python_node_that_raises_reports_it_and_the_child_carries_on() {
    // A raise inside `process` is a per-run error: the SAME child answers the next run.
    let _py = require_python();
    let g = Goofi::new();
    install(&g, "boom.py", r#"
import goofi
import numpy as np
class Boom(goofi.SignalNode):
    INPUTS = {"data": goofi.DataType.ARRAY}
    OUTPUTS = {"out": goofi.DataType.ARRAY}
    def setup(self):
        self._runs = 0
    def process(self, data):
        self._runs += 1
        if data.data[0] < 0:
            raise ValueError("the sensor read negative")
        return {"out": np.array([float(self._runs)], dtype="float32")}
"#);
    let src = g.add("_TestConst");
    let node = g.add("Boom");
    let probe = g.probe(node, "out");
    g.set_param(src, "constant", "value", -1.0);
    g.link(src, "out", node, "data");

    let why = g.until("the raise to surface", |g| g.error(node));
    assert!(why.contains("the sensor read negative"), "the Python exception text rides back: {why}");

    // A count above 1 proves the child never died — a respawn would reset `_runs`.
    g.set_param(src, "constant", "value", 1.0);
    let d = g.until("the recovered node", |_| probe.latest().filter(|d| f32s(d)[0] > 1.0));
    assert!(f32s(&d)[0] > 1.0, "the child survived the raise with its state: {:?}", f32s(&d));
    g.until("the error to clear", |g| g.error(node).is_none().then_some(()));

    // A `setup` that raises is retried on the next wake: a 2 says it ran again on one instance.
    install(&g, "late_boot.py", r#"
import goofi
import numpy as np
class LateBoot(goofi.SignalNode):
    setups = 0
    INPUTS = {"data": goofi.DataType.ARRAY}
    OUTPUTS = {"out": goofi.DataType.ARRAY}
    def setup(self):
        LateBoot.setups += 1
        if LateBoot.setups < 2:
            raise RuntimeError("the device is not open")
    def process(self, data):
        return {"out": np.array([float(LateBoot.setups)], dtype="float32")}
"#);
    let ticks = g.add("_TestCounter");
    let late = g.add("LateBoot");
    let probe = g.probe(late, "out");
    g.link(ticks, "out", late, "data");
    let d = g.until("the retried initialization", |_| probe.latest());
    assert_eq!(f32s(&d)[0], 2.0, "setup ran a second time and the node came up");
}

#[test]
fn a_python_node_writing_to_stdout_does_not_corrupt_the_transport() {
    // Text streams are captured independently of the shared-memory frames.
    let _py = require_python();
    let g = Goofi::new();
    install(&g, "chatty.py", r#"
import sys
import goofi
class Chatty(goofi.SignalNode):
    INPUTS = {"data": goofi.DataType.ARRAY}
    OUTPUTS = {"out": goofi.DataType.ARRAY}
    def process(self, data):
        print("debug from the node", flush=True)
        print("interleaved output", flush=True)
        print("debug from the node", flush=True)
        print("node stderr", file=sys.stderr, flush=True)
        return {"out": data.data * 2.0}
"#);
    let src = g.add("_TestCounter");
    let node = g.add("Chatty");
    let probe = g.probe(node, "out");
    g.link(src, "out", node, "data");

    let first = f32s(&g.until("a frame from the printing node", |_| probe.latest()))[0];
    let second = g.until("a later frame, still in sync", |_| {
        probe.latest().filter(|d| f32s(d)[0] > first)
    });
    assert_eq!(f32s(&second)[0] % 2.0, 0.0, "every frame is the doubled counter: {:?}", f32s(&second));
    assert!(g.error(node).is_none(), "the transport stayed in sync: {:?}", g.error(node));
    g.until("both text streams reach the log with node identity", |g| {
        let snapshot = g.call("log list", j!({}));
        let rows = snapshot["groups"].as_array()?;
        let out = rows.iter().find(|row| row["node"] == hex(node) && row["text"] == "debug from the node" && row["stream"] == "stdout")?;
        rows.iter().find(|row| row["node"] == hex(node) && row["text"] == "node stderr" && row["stream"] == "stderr")?;
        (out["count"].as_u64()? >= 2).then_some(())
    });
}

#[test]
fn a_node_missing_a_dependency_is_listed_greyed_rather_than_vanishing() {
    let py = require_python();
    let g = Goofi::new();
    let dir = g.state.mount().join("nodes_signal");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("needs_scipy.py");
    let module = format!("definitely_not_installed_{}", std::process::id());
    std::fs::write(
        &path,
        format!("import goofi\nimport {module}\n\nclass NeedsScipy(goofi.SignalNode):\n    OUTPUTS = {{\"out\": goofi.DataType.ARRAY}}\n"),
    )
    .unwrap();

    // An environment of the test's own, which reads the packages of the real one: a package
    // comes there, and nothing is written into the real one.
    let real = std::path::Path::new(&py.py).parent().and_then(|bin| bin.parent()).expect("the interpreter's environment");
    let packages = goofi_supervisor::layout::site_packages(real).expect("its site-packages");
    let scratch = tempfile::tempdir().unwrap();
    let interpreter = scratch.path().join(std::path::Path::new(&py.py).strip_prefix(real).unwrap());
    let site = scratch.path().join(packages.strip_prefix(real).unwrap());
    std::fs::create_dir_all(interpreter.parent().unwrap()).unwrap();
    std::fs::create_dir_all(&site).unwrap();
    std::fs::copy(real.join("pyvenv.cfg"), scratch.path().join("pyvenv.cfg")).unwrap();
    std::fs::write(site.join("real.pth"), packages.to_string_lossy().as_bytes()).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&py.py, &interpreter).unwrap();
    #[cfg(windows)]
    std::fs::copy(&py.py, &interpreter).unwrap();

    let memo = tempfile::tempdir().unwrap();
    let python = goofi_runtime::Python { interpreter: interpreter.display().to_string(), memo: memo.path().to_path_buf() };
    let library = goofi_runtime::Library::new(Some(python), None);
    let file = library.read_one(&path).expect("the file names a node type");
    assert_eq!((file.type_name.as_str(), file.engine.as_str()), ("NeedsScipy", "signal"), "a file whose import fails still says its engine");
    let reason = file.read.as_ref().err().expect("a node with a missing import must not probe as loadable");
    assert!(reason.contains(&module), "the reason names the module: {reason}");
    g.graph().scan_root(&dir, &[file]);
    let row = g.row("signal:NeedsScipy");
    assert_eq!(row["available"], false, "{row}");
    assert!(row["doc"].as_str().unwrap().contains(&module), "{row}");
    g.refuse("node add", j!({ "type": "NeedsScipy" }));

    // The package comes, as an install puts it: the same library reads the environment again.
    // An empty directory is a package with no code.
    std::fs::create_dir(site.join(&module)).unwrap();
    std::fs::create_dir(site.join(format!("{module}-1.0.dist-info"))).unwrap();
    let loads = library.read_one(&path).expect("the file names a node type").read.map(drop);
    loads.expect("a node whose package came loads at the next read");
}

#[test]
fn a_python_node_asks_the_one_origin_rule_which_pages_may_reach_its_port() {
    // `goofi.net.allowed` is the rule every node that serves a port shares: no origin and this
    // machine's pages pass, another site's page only where the node's `origins` names it.
    let _py = require_python();
    let g = Goofi::new();
    install(&g, "door.py", r#"
import goofi
class Door(goofi.SignalNode):
    OUTPUTS = {"out": goofi.DataType.STRING}
    PRODUCER = True
    def process(self):
        ask = goofi.net.allowed
        cases = [(None, ""), ("http://localhost:5173", ""), ("http://127.0.0.1:8000", ""), ("http://[::1]:8000", ""),
                 ("https://a.example", ""), ("null", ""), ("https://a.example", "https://b.example, https://a.example/"),
                 ("https://a.example", "*"), ("http://localhost.evil.example", "")]
        return "".join("y" if ask(origin, named) else "n" for origin, named in cases)
"#);
    let node = g.add("Door");
    let probe = g.probe(node, "out");
    free_run(&g, node, 50.0);
    let d = g.until("the node's first frame or an error", |g| probe.latest().map(Ok).or_else(|| g.error(node).map(Err))).expect("the answers, not an error");
    assert_eq!(d.as_str().ok(), Some("yyyynnyyn"));
}

#[test]
fn a_python_node_runs_in_the_environment_that_its_variable_names_and_knows_its_file() {
    let _py = require_python();
    let g = Goofi::new();
    install(&g, "where.py", r#"
import os, sys
import goofi
class Where(goofi.SignalNode):
    OUTPUTS = {"out": goofi.DataType.STRING}
    PRODUCER = True
    def process(self):
        named = os.path.samefile(os.environ["GOOFI_ENV_NODES"], sys.prefix)
        return f"{named} {os.path.isdir(os.environ['GOOFI_ENV_EXPRESSIONS'])} {os.path.basename(__file__)} {os.path.isfile(__file__)}"
"#);
    let node = g.add("Where");
    let probe = g.probe(node, "out");
    free_run(&g, node, 50.0);
    let d = g.until("the node's first frame or an error", |g| probe.latest().map(Ok).or_else(|| g.error(node).map(Err))).expect("the answers, not an error");
    assert_eq!(d.as_str().ok(), Some("True True where.py True"));
}

#[test]
fn a_python_node_runs_with_no_input_and_answers_whole_numbers_as_floats_under_its_input_meta() {
    let _py = require_python();
    let g = Goofi::new();
    install(&g, "whole.py", r#"
import goofi
import numpy as np
class Whole(goofi.SignalNode):
    INPUTS = {"data": goofi.DataType.ARRAY}
    OUTPUTS = {"out": goofi.DataType.ARRAY}
    def process(self, data):
        if data is None:
            return {"out": np.array([-1.0], dtype=np.float32)}
        return {"out": (data.data * 3).astype(np.int32)}
"#);
    let node = g.add("Whole");
    let probe = g.probe(node, "out");
    free_run(&g, node, 50.0);
    // The call carries only the slots that hold a frame, and the child gives the rest as None.
    g.until("the node's own answer to an absent input", |_| probe.latest().filter(|d| f32s(d) == [-1.0]));

    let osc = g.add("LFO");
    g.set_param(osc, "lfo", "sfreq", 64.0);
    g.set_param(osc, "lfo", "mode", "block");
    g.link(osc, "out", node, "data");
    let whole = g.until("a frame under the input's meta", |_| probe.latest().filter(|d| d.meta().sfreq() == Some(64.0)));
    assert!(f32s(&whole).iter().all(|v| v.fract() == 0.0 && v.abs() <= 3.0), "the int32 array came as floats: {:?}", f32s(&whole));
    assert!(g.error(node).is_none(), "{:?}", g.error(node));
}
