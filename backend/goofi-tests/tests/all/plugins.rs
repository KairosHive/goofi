//! A folder plugin prepares recordings through the same operations as every client.
use goofi_tests::{j, require_python, Goofi};
use serde_json::Value;
use std::path::Path;

#[test]
fn a_folder_plugin_registers_ops_nodes_hooks_and_persistent_sessions() {
    let _python = require_python();
    let home = tempfile::tempdir().unwrap();
    goofi_tests::fixtures::plugin_package(home.path());
    let goofi = Goofi::with_plugins(home.path());
    let listing = goofi.call("plugin list", j!({}));
    assert!(
        listing["plugins"][0]["error"].is_null(),
        "{listing}; {:?}",
        goofi.call("log list", j!({}))
    );
    assert!(listing["plugins"][0]["frontend"]
        .as_str()
        .unwrap()
        .ends_with("index.js"));
    let ops = goofi.call("op list", j!({"doc": true}));
    let select = ops["ops"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["op"] == "plugin example subject select").expect("the plugin registered its op");
    assert_eq!(select["args"][0], j!({ "name": "subject", "type": "string", "required": true }));
    assert!(select["schema"]["properties"]["tags"].get("type").is_none(), "JSON args permit lists: {select}");
    let lines = vec!["plugin example subject select --subject Alice --tags '[\"fixture\"]'".into()];
    let selected = goofi_bridge::phrase::exec_lines(&goofi.state, &lines, "operator").unwrap();
    assert_eq!(
        selected[0]["subject"],
        "Alice"
    );
    assert_eq!(selected[0]["tags"], j!(["fixture"]), "the plugin receives the advertised JSON argument");
    assert_eq!(
        goofi.call("plugin example subject select", j!({"subject": " Alice "}))["subject"],
        "Alice"
    );
    let completion = goofi.call("op complete", j!({"line": "plugin example subject "}));
    assert!(completion["text"].as_str().unwrap().contains("select"));
    assert_eq!(goofi.call("plugin example host", j!({}))["running"], false);

    // Step: a plugin keeps state with the patch and hears every change of it: an edit, an undo,
    // a new patch and a load.
    let hears = |want: Value| {
        goofi.until("the plugin hears its state", |g| (g.call("plugin example status", j!({}))["heard"].as_array().and_then(|h| h.last()) == Some(&want)).then_some(()))
    };
    assert_eq!(goofi.call("plugin example keep", j!({"note": "first"}))["kept"], j!({"note": "first"}));
    goofi.call("plugin example keep", j!({"note": "second"}));
    assert_eq!(goofi.call("plugin state list", j!({}))["states"], j!({"example": {"note": "second"}}));
    hears(j!({"note": "second"}));
    goofi.call("undo", j!({}));
    hears(j!({"note": "first"}));
    let kept = home.path().join("kept.gfi");
    goofi.call("session save", j!({"path": kept.to_string_lossy()}));
    goofi.call("session new", j!({}));
    hears(Value::Null);
    assert_eq!(goofi.call("plugin state list", j!({}))["states"], j!({}));
    goofi.call("session load", j!({"path": kept.to_string_lossy()}));
    hears(j!({"note": "first"}));
    assert_eq!(goofi.call("plugin example status", j!({}))["kept"], j!({"note": "first"}));
    goofi.call("library refresh", j!({}));
    let node = goofi.add("signal:PluginNumber");
    let echo = goofi.add("signal:PluginEcho");
    goofi.link(node, "out", echo, "input");
    let output = goofi.probe(echo, "out");
    let frame = goofi.until("bundled Rust source through bundled Python node", |_| output.latest());
    assert_eq!(goofi_tests::f32s(&frame), vec![7.0]);
    goofi.call("record arm", j!({"output": format!("{node}/out")}));
    goofi.call("plugin example mode", j!({"mode": "reject"}));
    assert!(goofi.refuse("record start", j!({})).contains("select a session"));
    assert_eq!(goofi.call("record status", j!({}))["running"], false);
    goofi.call("plugin example mode", j!({"mode": "normal"}));
    let started = goofi.call("record start", j!({"root": home.path().join("ignored")}));
    let folder = Path::new(started["folder"].as_str().unwrap());
    assert!(folder.starts_with(home.path().join("plugin-data/example/recordings/Alice")));
    let annotation: serde_json::Value = serde_json::from_slice(
        &std::fs::read(folder.join("annotations/example/session.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(annotation["subject"], "Alice");
    goofi.call("plugin example subject select", j!({"subject": "Bob"}));
    goofi.call("plugin example mode", j!({"mode": "post-fail"}));
    goofi.call("record stop", j!({}));
    assert_eq!(goofi.call("record status", j!({}))["running"], false);
    assert_eq!(
        goofi.call("plugin example status", j!({}))["completed"][0],
        started["folder"]
    );
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(folder.join("manifest.json")).unwrap()).unwrap();
    assert!(manifest["stopped_utc"].is_string());
    drop(goofi);
    assert!(home.path().join("plugin-data/example/stopped").is_file());
    let reopened = Goofi::with_plugins(home.path());
    assert_eq!(
        reopened.call("plugin example status", j!({}))["subject"],
        "Bob"
    );
    assert!(reopened.refuse("plugin example crash", j!({})).contains("stopped"));
    assert!(reopened.call("plugin list", j!({}))["plugins"][0]["error"].is_string());
    assert_eq!(reopened.call("record status", j!({}))["running"], false);
}
