//! Editing a patch, with two people in it: what a write answers, what a refusal teaches, and how
//! every change comes back.

use serde_json::{Map, Value};

use goofi_tests::{Client, Goofi, ep, hex, j};

/// The arrangement flattened to an id-keyed map with a `parent` on each node.
fn entries(g: &Goofi) -> Map<String, Value> {
    fn down(n: &Value, parent: &str, out: &mut Map<String, Value>) {
        let mut e = n.as_object().cloned().unwrap_or_default();
        let id = e["id"].as_str().unwrap().to_string();
        e.insert("parent".into(), Value::from(parent));
        if let Some(kids) = n["children"].as_array() {
            for k in kids {
                down(k, &id, out);
            }
        }
        out.insert(id, Value::Object(e));
    }
    let mut out = Map::new();
    let arrangement = g.doc()["arrangement"].clone();
    for (i, t) in arrangement["tabs"].as_array().cloned().unwrap_or_default().iter().enumerate() {
        let id = t["id"].as_str().unwrap().to_string();
        out.insert(
            id.clone(),
            j!({ "kind": "tab", "name": t["name"].clone(), "order": i }),
        );
        down(&t["root"], &id, &mut out);
    }
    out
}

fn panels(g: &Goofi) -> Vec<String> {
    let mut v: Vec<String> =
        entries(g).iter().filter(|(_, e)| e["kind"] == "panel").map(|(id, _)| id.clone()).collect();
    v.sort();
    v
}

/// The id of the tab LABELLED `name`, resolved as the UI does.
fn tab_id(g: &Goofi, name: &str) -> String {
    entries(g).iter().find(|(_, e)| e["name"] == name).map(|(id, _)| id.clone())
        .unwrap_or_else(|| panic!("no tab labelled `{name}`"))
}

/// The manager's own loader, asked to open what the manager just saved.
fn reload_warning(g: &Goofi) -> Value {
    let yaml = g.call("session manifest", j!({}))["yaml"].as_str().unwrap().to_string();
    g.call("session load", j!({ "content": yaml }))["warnings"][0].clone()
}

fn split(g: &Goofi, panel: &str) -> String {
    g.call("layout panel add", j!({ "beside": panel, "side": "right" }))["id"]
        .as_str().expect("a placement answers what it placed").to_string()
}

fn first_panel(g: &Goofi) -> String {
    panels(g).first().cloned().expect("the default tab's one panel")
}

/// A uid that names nothing, which every refusal path is asked about.
const GHOST: &str = "ffffffffffff";

#[test]
fn a_session_of_edits_walks_all_the_way_back_and_forward_again() {
    let g = Goofi::new();
    let osc = g.add("LFO");
    let buf = g.add("Buffer");
    g.link(osc, "out", buf, "input");
    g.set_param(buf, "buffer", "size", 512);
    // ONE step, whatever it carries: a rename, a move and a viewer in a single node edit.
    g.call("node edit", j!({ "node": hex(osc), "name": "carrier", "pos": [40.0, 60.0],
                             "viewer": [{ "slot": "out", "kind": "line" }] }));
    g.set_param(osc, "lfo", "sfreq", 128.0);
    g.call("variable entry add", j!({ "name": "patch.subj", "value": "P01" }));
    // Every variable is in a group, so a bare name names nothing and is refused.
    let why = g.refuse("variable entry add", j!({ "name": "loose", "value": 1.0 }));
    assert!(why.contains("group"), "an ungrouped variable names the rule: {why}");
    // A rename is a compound: set the new name, delete the old, ONE undo step.
    g.call("compound", j!({ "ops": [
        { "op": "variable entry add", "payload": { "name": "patch.participant", "value": "P01" } },
        { "op": "variable entry remove", "payload": { "name": "patch.subj" } },
    ] }));
    // A rename of an element or of its group follows into every expression that reads it, and
    // each is ONE command with an exact inverse.
    g.call("node param edit", j!({ "node": hex(osc), "param": "lfo/amplitude",
                                   "expression": "vars.patch.participant * 2" }));
    let expr = |g: &Goofi| g.doc()["nodes"][hex(osc)]["params"]["lfo"]["amplitude"]["expression"].clone();
    g.call("variable entry rename", j!({ "name": "patch.participant", "to": "patch.handle" }));
    assert_eq!(expr(&g), j!("vars.patch.handle * 2"), "the element rename followed");
    g.call("variable group rename", j!({ "from": "patch", "to": "desk" }));
    assert_eq!(expr(&g), j!("vars.desk.handle * 2"), "the group rename followed");
    assert!(g.doc()["variables"]["desk.handle"].is_object(), "the member moved with its group");
    let why = g.refuse("variable entry rename", j!({ "name": "desk.handle", "to": "loose" }));
    assert!(why.contains("group"), "a rename out of every group is refused: {why}");

    // A compound is a UNIT: a refused step takes back the one that landed, and records nothing.
    let why = g.refuse("compound", j!({ "ops": [
        { "op": "variable entry add", "payload": { "name": "patch.tmp", "value": 1.0 } },
        { "op": "node edit", "payload": { "node": GHOST, "name": "renamed" } },
    ] }));
    assert!(why.contains("step 1"), "the refusal names the step that failed: {why}");
    assert!(g.doc()["variables"]["patch.tmp"].is_null(), "the step that landed was taken back: {why}");
    g.call("nodes group", j!({ "nodes": [hex(osc), hex(buf)], "pos": [0.0, 0.0] }));
    let built = g.doc();

    while g.call("undo", j!({}))["changed"] == true {}
    assert!(g.nodes().is_empty() && g.instances().is_empty(), "back to an empty patch");
    assert!(g.doc()["variables"]["desk.handle"].is_null() && g.doc()["variables"]["patch.subj"].is_null());

    while g.call("redo", j!({}))["changed"] == true {}
    assert_eq!(g.doc(), built, "redo rebuilt the patch it undid, uid for uid");

    // A fresh command discards the redo run.
    g.call("undo", j!({}));
    let spare = g.add("Buffer");
    let r = g.call("redo", j!({}));
    assert_eq!(r["changed"], false, "the redo run went with the new command");
    assert!(r["redo"].is_null(), "{r}");

    // One history for every client: an undo takes back the last write, whoever made it.
    let peer = g.client("s2");
    peer.call("node remove", j!({ "node": hex(spare) }));
    assert_eq!(g.call("undo", j!({}))["changed"], true, "the peer's removal is the last write");
    assert!(g.nodes().contains(&hex(spare)), "…and the undo puts the buffer back");
    assert_eq!(peer.call("redo", j!({}))["changed"], true, "…and forward again, from either client");
    assert!(!g.nodes().contains(&hex(spare)));

    // A deleted sub-patch comes back whole, with the panel that named one of its members.
    let inst = g.group(&[hex(osc), hex(buf)]);
    let panel = first_panel(&g);
    g.call("layout panel edit", j!({ "panel": panel, "type": "viewer",
                                     "state": { "node": hex(osc) } }));
    g.call("node remove", j!({ "node": inst }));
    assert!(g.nodes().is_empty() && g.instances().is_empty(), "the subtree went with the scope");
    assert_eq!(entries(&g)[&panel]["state"], j!({ "node": null }), "and the binding with it");
    g.call("undo", j!({}));
    assert_eq!(g.instances(), vec![inst], "the scope is back at the same uid");
    assert_eq!(g.nodes().len(), 2, "with both members");
    assert_eq!(entries(&g)[&panel]["state"], j!({ "node": hex(osc) }),
               "and the panel names its node again");
}

/// A knob turn is many previews and one commit: the op each time, but the history keeps one entry
/// whose way back is the state before the drag, the patch stays clean until the commit, a peer
/// sees every step, and a socket cut mid-drag leaves the last committed value.
#[tokio::test]
async fn a_drag_previews_and_commits_as_one_step_and_a_cut_socket_takes_it_back() {
    let g = Goofi::new();
    let osc = g.add("LFO");
    g.set_param(osc, "lfo", "amplitude", 1.0);
    let dir = tempfile::tempdir().unwrap();
    g.call("session save", j!({ "path": dir.path().join("drag.gfi").to_string_lossy() }));
    let amp = |g: &Goofi| g.doc()["nodes"][hex(osc)]["params"]["lfo"]["amplitude"]["value"].clone();
    let dirty = |g: &Goofi| g.call("session status", j!({}))["dirty"] == true;
    let edit = |v: f64| j!({ "node": hex(osc), "param": "lfo/amplitude", "value": v });
    assert!(!dirty(&g));

    for v in [0.2, 0.4, 0.6] {
        g.preview("node param edit", edit(v));
        assert_eq!(amp(&g), j!(v), "a preview moves the graph for real");
    }
    assert!(!dirty(&g), "a preview is not an edit of the patch");
    g.call("node param edit", edit(0.7));
    assert!(dirty(&g), "the commit is");
    assert_eq!(g.call("undo", j!({}))["changed"], true);
    assert_eq!(amp(&g), j!(1), "ONE undo returns to before the drag, not to its last preview");
    assert_eq!(g.call("redo", j!({}))["changed"], true);
    assert_eq!(amp(&g), j!(0.7));

    // An undo with a drag in flight takes the drag back first, then flips.
    g.preview("node param edit", edit(0.3));
    assert_eq!(g.call("undo", j!({}))["changed"], true);
    assert_eq!(amp(&g), j!(1));
    assert_eq!(g.call("redo", j!({}))["changed"], true);
    assert_eq!(amp(&g), j!(0.7));

    // Over the socket: a peer's replica follows each step, and the socket's close ends the drag.
    let base = g.serve().await;
    let (mut peer, _) = Client::connect_as(&base, "peer").await;
    let (mut tab, _) = Client::connect_as(&base, "tab").await;
    tab.preview("node param edit", edit(0.1), "lfo/amplitude").await;
    peer.until_doc(|d| d.to_json()["nodes"][hex(osc)]["params"]["lfo"]["amplitude"]["value"] == j!(0.1)).await;
    drop(tab);
    peer.until_doc(|d| d.to_json()["nodes"][hex(osc)]["params"]["lfo"]["amplitude"]["value"] == j!(0.7)).await;
    assert!(dirty(&g), "the commit before the drag is still an edit");

    // A write a peer lands during a drag keeps its place: the undo walks both back in order.
    let (a, b) = (g.client("a"), g.client("b"));
    let other = g.add("LFO");
    g.call("node edit", j!({ "node": hex(other), "pos": [10.0, 10.0] }));
    let pos = |g: &Goofi| g.doc()["nodes"][hex(other)]["pos"].clone();
    a.preview("node param edit", edit(0.2));
    a.preview("node param edit", edit(0.4));
    b.call("node edit", j!({ "node": hex(other), "pos": [50.0, 50.0] }));
    assert_eq!((amp(&g), pos(&g)), (j!(0.4), j!([50.0, 50.0])), "the write lands under the drag");
    a.preview("node param edit", edit(0.6));
    a.call("node param edit", edit(0.9));
    assert_eq!(g.call("undo", j!({}))["changed"], true);
    assert_eq!((amp(&g), pos(&g)), (j!(0.7), j!([50.0, 50.0])), "the drag's undo keeps the move that landed during it");
    assert_eq!(g.call("undo", j!({}))["changed"], true);
    assert_eq!((amp(&g), pos(&g)), (j!(0.7), j!([10.0, 10.0])), "the move's undo takes back the move alone");
    assert_eq!(g.call("redo", j!({}))["changed"], true);
    assert_eq!((amp(&g), pos(&g)), (j!(0.7), j!([50.0, 50.0])));
    assert_eq!(g.call("redo", j!({}))["changed"], true);
    assert_eq!((amp(&g), pos(&g)), (j!(0.9), j!([50.0, 50.0])));
}

/// One history undoes layout: every SHAPE a layout write comes in, each followed by a peer's
/// writes and one undo, and the op list from the REGISTRY proves no op slipped past. The undo
/// takes back the last write whoever made it, and what it leaves is an arrangement the manager
/// can itself open. Then a drag as one step.
#[test]
fn one_history_undoes_every_layout_shape_whoever_wrote_last_and_a_drag_is_one_step() {
    let ops: Vec<&str> = goofi_bridge::ops::registry().iter()
        .filter(|o| o.handler.is_write() && o.name.starts_with("layout "))
        .map(|o| o.name)
        .collect();
    assert!(ops.contains(&"layout remove") && ops.contains(&"layout move"),
            "the registry filter still finds the layout write ops: {ops:?}");

    // (shape, the op it goes out as). One row per way a caller can spell a layout write — the
    // SHAPES are the truth here and the op names are not.
    const SHAPES: &[(&str, &str)] = &[
        ("a fresh tab", "layout panel add"),
        ("a tab built around a subtree", "layout move"),
        ("a split", "layout panel add"),
        ("a tab's name", "layout tab edit"),
        ("a panel's type", "layout panel edit"),
        ("a split's shares", "layout split edit"),
        ("a move into a split", "layout move"),
        ("a move beside a panel", "layout move"),
        ("a move within the strip", "layout move"),
        ("a closed panel", "layout remove"),
        ("a closed tab", "layout remove"),
    ];
    for op in &ops {
        assert!(SHAPES.iter().any(|(_, o)| o == op),
                "`{op}` is a layout write op with no shape here — drive it through this guard");
    }

    // One manager: every shape starts from the same arrangement, which its three undos restore.
    let one = Goofi::new();
    let two = one.client("s2");
    let a = first_panel(&one);
    let b = split(&one, &a);
    one.call("layout panel add", j!({}));
    let c = panels(&one).into_iter().find(|p| *p != a && *p != b).expect("the tab's panel");
    let e = split(&one, &c);
    let far = entries(&one)[&e]["parent"].as_str().unwrap().to_string();
    let near = entries(&one)[&b]["parent"].as_str().unwrap().to_string();
    let two_id = tab_id(&one, "Tab 2");
    for (shape, op) in SHAPES {
        let before = entries(&one);

        one.call(op, match *shape {
            "a fresh tab" => j!({}),
            "a tab built around a subtree" => j!({ "entry": b }),
            "a split" => j!({ "beside": a }),
            "a tab's name" => j!({ "tab": two_id, "name": "Deux" }),
            "a panel's type" => j!({ "panel": b, "type": "console" }),
            "a split's shares" => j!({ "split": near, "fraction": [0.3, 0.7] }),
            "a move into a split" => j!({ "entry": b, "in": far, "index": 0 }),
            "a move beside a panel" => j!({ "entry": b, "beside": c, "side": "bottom" }),
            "a move within the strip" => j!({ "entry": two_id, "index": 0 }),
            "a closed panel" => j!({ "entry": b }),
            "a closed tab" => j!({ "entry": two_id }),
            new => panic!("`{new}` is a shape with no payload here"),
        });
        let after = entries(&one);
        // The peer writes after; each undo takes back the last write, so three put the shape back.
        two.call("layout panel add", j!({}));
        two.call("layout panel add", j!({ "beside": a }));
        assert_eq!(one.call("undo", j!({}))["changed"], true, "{shape}: the undo flipped nothing");
        assert_eq!(one.call("undo", j!({}))["changed"], true, "{shape}: the second undo flipped nothing");
        assert_eq!(entries(&one), after, "{shape}: two undos took back the peer's two writes alone");
        assert_eq!(two.call("undo", j!({}))["changed"], true, "{shape}: the third undo flipped nothing");
        assert_eq!(entries(&one), before, "{shape}: the third undo took the shape back, from the peer's side");
        assert_eq!(reload_warning(&one), Value::Null,
                   "{shape}: an undo left an arrangement the manager cannot itself open");
    }

    // One history: a redo, pressed by either client, puts back what the last undo took.
    let mine = split(&one, &a);
    let theirs = split(&two, &mine);
    assert_eq!(one.call("undo", j!({}))["changed"], true);
    assert!(!panels(&one).contains(&theirs), "the undo took back the peer's split, the last write");
    assert_eq!(two.call("redo", j!({}))["changed"], true);
    assert!(panels(&one).contains(&theirs), "the peer's redo put it back");
    assert_eq!(reload_warning(&one), Value::Null);

    // The drag feel is FROZEN UX; as primitive ops one drop would cost three to five commands.
    let mover = split(&one, &a);
    let known = panels(&one);
    one.call("layout panel add", j!({ "name": "Drops", "index": 0 }));
    let target = panels(&one).into_iter().find(|p| !known.contains(p)).expect("its panel");
    let before = entries(&one);

    one.call("layout move", j!({ "entry": mover, "beside": target,
                                 "side": "top", "ratio": 0.3 }));
    assert_ne!(entries(&one), before, "the drop moved something");
    // The SIDE really landed: `top` means a column split with the mover FIRST.
    let parent = entries(&one)[&mover]["parent"].as_str().unwrap().to_string();
    let split = &entries(&one)[&parent];
    assert_eq!(split["axis"], "column", "a `top` drop splits vertically: {split}");
    assert_eq!(split["children"][0]["id"], j!(mover.as_str()),
               "…with the mover on the side it was dropped on: {split}");
    one.refuse("layout move", j!({ "entry": mover, "beside": target, "side": "sideways" }));
    assert_eq!(one.call("undo", j!({}))["changed"], true);
    assert_eq!(entries(&one), before, "ONE ctrl-Z put the whole drag back");

    one.call("layout move", j!({ "entry": mover, "name": "Torn off", "index": 0 }));
    assert_eq!(one.doc()["arrangement"]["tabs"][0]["root"]["id"], mover.as_str(),
               "the dragged panel is the new tab's whole root");
    one.call("undo", j!({}));
    assert_eq!(entries(&one), before, "and one ctrl-Z put that back too");
}

#[test]
fn an_expression_binds_carries_its_error_and_follows_the_rename_of_what_it_names() {
    let g = Goofi::new();
    let consumer = g.add("LFO");

    // A binding that cannot compile is STORED, so the refusal has to travel in the reply.
    // An expression given with no `mode` binds: that is what writing one means.
    let param = |g: &Goofi, spec: serde_json::Value| {
        let mut payload = j!({ "node": hex(consumer), "param": "common/max_frequency" });
        payload.as_object_mut().unwrap().extend(spec.as_object().unwrap().clone());
        g.call("node param edit", payload)
    };
    assert!(param(&g, j!({ "expression": "@@ not an expression @@" }))["error"].as_str().is_some_and(|e| !e.is_empty()),
            "the compile error must ride the reply");
    assert!(param(&g, j!({ "expression": "" }))["error"].is_null(), "an empty expression clears the binding");

    let mut ev = g.events();
    // The record is the document's; `error` is runtime-derived and read back through `node state`.
    let line = |g: &Goofi| {
        let text = g.call("node state", j!({ "node": hex(consumer) }))["text"].as_str().unwrap().to_string();
        text.lines().find(|l| l.contains("common.max_frequency")).unwrap_or("").to_string()
    };
    let reads = |what: &str, expr: &str| {
        g.until(what, |g| {
            let l = line(g);
            (l.contains(&format!("expr: {expr}")) && !l.contains("[error")).then_some(())
        })
    };
    let field = |what: &str, want: &dyn Fn(&serde_json::Value) -> bool| {
        g.until(what, |g| {
            let d = g.doc()["nodes"][hex(consumer)]["params"]["common"]["max_frequency"].clone();
            want(&d).then_some(d)
        })
    };

    // A BARE expression — one target, an optional index — never enters Python: the one frame is
    // copied on arrival, in Rust. The text is RETAINED across a mode switch, which is never destructive.
    let level = g.add("_TestScalar");
    g.call("node edit", j!({ "node": hex(level), "name": "level" }));
    g.call("node param edit", j!({ "node": hex(level), "param": "control/value", "value": 0.25 }));
    for bad in ["nd('nosuch')", "nd('level').out.nope", "nd('level').nope", "nd('a b')"] {
        let why = param(&g, j!({ "expression": bad }))["error"].clone();
        assert!(why.as_str().is_some_and(|e| !e.is_empty()), "`{bad}` is refused or unresolvable: {why}");
    }
    // A generated name is goofi's own: spelled by hand it is a reference that names nothing.
    for own in ["__v0", "__v3[1]", "__v0 + nd('level')"] {
        let why = param(&g, j!({ "expression": own }))["error"].clone();
        assert!(why.as_str().is_some_and(|e| e.contains("reserved")), "`{own}` names the rule: {why}");
    }
    g.call("variable entry add", j!({ "name": "desk.own", "value": 0.0 }));
    let why = g.refuse("variable entry edit", j!({ "name": "desk.own", "expression": "__v0" }));
    assert!(why.contains("reserved"), "a variable's expression is held to the same spelling: {why}");
    let bound = param(&g, j!({ "expression": "nd('level')" }));
    assert!(bound["error"].is_null(), "a bare read of a running scalar producer binds: {bound}");
    let d = field("the record shows the expression", &|d| d["expression"] == j!("nd('level')"));
    assert_eq!(d["mode"], j!("expression"), "{d}");
    reads("the bare read carries no error", "nd('level')");
    // The value lands with NO evaluator in this process: the runtime copied the frame's one element.
    g.until("the bare value lands", |_| {
        (ev.next("param_values")["nodes"][hex(consumer)]["values"]["common"]["max_frequency"] == j!(0.25)).then_some(())
    });
    // …on the live plane alone: a streamed value never enters the document.
    assert_ne!(g.doc()["nodes"][hex(consumer)]["params"]["common"]["max_frequency"]["value"], j!(0.25));
    // A rename follows into the text.
    g.call("node edit", j!({ "node": hex(level), "name": "gain" }));
    field("the expression followed the rename", &|d| d["expression"] == j!("nd('gain')"));
    let wide = g.add("_TestConst");
    g.call("node edit", j!({ "node": hex(wide), "name": "wide" }));
    g.set_param(wide, "constant", "value", 0.75);
    g.set_param(wide, "constant", "length", 8);
    param(&g, j!({ "expression": "nd('wide')[7]" }));
    g.until("an indexed bare read takes one element of a wide frame without Python", |_| {
        (ev.next("param_values")["nodes"][hex(consumer)]["values"]["common"]["max_frequency"] == j!(0.75)).then_some(())
    });
    g.call("node edit", j!({ "node": hex(wide), "name": "bank" }));
    field("the indexed read follows a rename", &|d| d["expression"] == j!("nd('bank')[7]"));
    param(&g, j!({ "expression": "nd('bank')[8]" }));
    g.until("an out-of-range index reports an error", |g| line(g).contains("outside frame").then_some(()));

    // A sub-patch is read through its port's name, and a rename of either follows into the text.
    let inst = g.group(&[hex(wide)]);
    let outp = g.add_in("OutArray", &inst);
    g.call("node edit", j!({ "node": outp, "name": "sink" }));
    g.call("link add", j!({ "from": ep(hex(wide), "out"), "to": ep(&outp, "value") }));
    param(&g, j!({ "expression": "nd('subpatch0').out.sink" }));
    reads("the port's name is the sub-patch's slot", "nd('subpatch0').out.sink");
    g.call("node edit", j!({ "node": inst, "name": "chain" }));
    field("the reference followed the sub-patch", &|d| d["expression"] == j!("nd('chain').out.sink"));
    g.call("node edit", j!({ "node": outp, "name": "drain" }));
    field("the reference followed the port", &|d| d["expression"] == j!("nd('chain').out.drain"));

    param(&g, j!({ "expression": "nd('gain')" }));
    reads("the bare read is live again", "nd('gain')");
    // A deleted producer leaves the expression standing with its error; undo clears it.
    g.call("node remove", j!({ "node": hex(level) }));
    let l = g.until("the producer is gone", |g| Some(line(g)).filter(|l| l.contains("no node named `gain`")));
    assert!(l.contains("expr: nd('gain')"), "the expression stands while its producer is gone: {l}");
    g.call("undo", j!({}));
    reads("undo brought the producer back", "nd('gain')");
}

#[test]
fn a_deleted_node_hands_its_wires_through() {
    // A chain stays a chain: what fed the deleted node feeds whatever it fed, by the first wired
    // input whose kind fits, and one undo brings the node and its own wires back.
    let g = Goofi::new();
    let (src, mid, sink) = (g.add("signal:Constant"), g.add("Smoothing"), g.add("Smoothing"));
    g.link(src, "out", mid, "input");
    g.link(mid, "out", sink, "input");
    let wires = |g: &Goofi| -> Vec<(String, String)> {
        let links = g.doc()["links"].as_object().map(|l| l.values().cloned().collect::<Vec<_>>()).unwrap_or_default();
        links.iter().map(|l| (l["node_out"].as_str().unwrap().into(), l["node_in"].as_str().unwrap().into())).collect()
    };
    g.call("node remove", j!({ "node": hex(mid) }));
    assert_eq!(wires(&g), vec![(hex(src), hex(sink))], "the source now feeds the sink directly");
    g.call("undo", j!({}));
    assert_eq!(wires(&g), vec![(hex(src), hex(mid)), (hex(mid), hex(sink))], "one undo restores the chain");
    g.call("redo", j!({}));
    assert_eq!(wires(&g), vec![(hex(src), hex(sink))], "and redo bridges again");

    // The bridge stands where the deleted node's cable stood, so a multi input keeps its order.
    let (first, pass, last, sw) = (g.add("LFO"), g.add("Smoothing"), g.add("LFO"), g.add("signal:Switch"));
    g.link(first, "out", pass, "input");
    g.link(pass, "out", sw, "input");
    g.link(last, "out", sw, "input");
    g.call("node remove", j!({ "node": hex(pass) }));
    let into: Vec<String> = wires(&g).into_iter().filter(|(_, to)| *to == hex(sw)).map(|(from, _)| from).collect();
    assert_eq!(into, vec![hex(first), hex(last)], "the bridged wire is still the first");
}

#[test]
fn a_cable_is_placed_moved_and_converted_as_one_act() {
    let g = Goofi::new();
    let (a, b, c, d) = (g.add("LFO"), g.add("LFO"), g.add("LFO"), g.add("LFO"));
    let sw = g.add("signal:Switch");
    let order = |g: &Goofi, node: goofi_graph::Uid| -> Vec<String> {
        let links = g.doc()["links"].as_object().map(|l| l.values().cloned().collect::<Vec<_>>()).unwrap_or_default();
        links.iter().filter(|l| l["node_in"] == hex(node)).map(|l| l["node_out"].as_str().unwrap().to_string()).collect()
    };
    let wire = |from, to, slot: &str| j!({ "from": ep(hex(from), "out"), "to": ep(hex(to), slot) });
    let with = |mut base: Value, more: Value| {
        base.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        base
    };
    g.link(a, "out", sw, "input");
    g.link(b, "out", sw, "input");

    // A multi input has a wire order. A new wire is last, or at the place `at` names; a wire that
    // is there already moves to `at`, and is left alone without one.
    assert_eq!(g.call("link add", with(wire(c, sw, "input"), j!({ "at": 0 })))["at"], 0);
    assert_eq!(order(&g, sw), vec![hex(c), hex(a), hex(b)], "placed first");
    g.call("link add", with(wire(c, sw, "input"), j!({ "at": 2 })));
    assert_eq!(order(&g, sw), vec![hex(a), hex(b), hex(c)], "moved last");
    assert_eq!(g.call("link add", wire(a, sw, "input"))["at"], 0, "the wire that is there answers its place");
    assert_eq!(order(&g, sw), vec![hex(a), hex(b), hex(c)], "and stays in it");

    // A cable moved onto another source keeps its place, and it is one undo step.
    let moved = g.call("link move", with(wire(b, sw, "input"), j!({ "new_from": ep(hex(d), "out") })));
    assert_eq!(moved["at"], 1, "{moved}");
    assert_eq!(order(&g, sw), vec![hex(a), hex(d), hex(c)], "the new source took the old wire's place");
    g.call("undo", j!({}));
    assert_eq!(order(&g, sw), vec![hex(a), hex(b), hex(c)], "one undo puts the cable back where it was");

    // Onto another input it is that input's last wire, and a single input gives up what it held.
    let (one, other) = (g.add("Smoothing"), g.add("Smoothing"));
    g.link(d, "out", one, "input");
    g.call("link move", with(wire(a, sw, "input"), j!({ "new_to": ep(hex(one), "input") })));
    assert_eq!(order(&g, one), vec![hex(a)], "the single input holds the moved cable alone");
    assert_eq!(order(&g, sw), vec![hex(b), hex(c)], "and the multi input closed the gap");
    let why = g.refuse("link add", with(wire(b, other, "input"), j!({ "at": 0 })));
    assert!(why.contains("one cable"), "a single input has no wire order: {why}");
    let why = g.refuse("link move", with(wire(a, sw, "input"), j!({ "new_from": ep(hex(d), "out") })));
    assert!(why.contains("no such link"), "a cable that is not there cannot move: {why}");

    // A cable between two planes needs a node that carries one onto the other. Bare, it is
    // refused; with `convert` the manager adds the seam node and wires through it.
    let level = g.add("graphics:Level");
    let why = g.refuse("link add", wire(a, level, "input"));
    assert!(why.contains("different data types"), "{why}");
    assert_eq!(order(&g, level), Vec::<String>::new(), "a refusal leaves nothing behind");
    let made = g.call("link add", with(wire(a, level, "input"), j!({ "convert": true, "pos": [96.0, 48.0] })));
    let via = made["converter"]["uid"].as_str().expect("the converter is answered").to_string();
    assert_eq!(g.doc()["nodes"][&via]["type"], "graphics:SignalIn", "{made}");
    assert_eq!(g.doc()["nodes"][&via]["pos"], j!([96.0, 48.0]));
    assert_eq!(order(&g, level), vec![via.clone()], "the converter feeds the input");
    assert_eq!(order(&g, goofi_graph::Uid::from_hex(&via).unwrap()), vec![hex(a)], "and the source feeds the converter");
    g.call("undo", j!({}));
    assert!(g.doc()["nodes"].get(&via).is_none() && order(&g, level).is_empty(), "one undo takes the converter and both cables");
}

/// Where the document has a node.
fn pos_of(g: &Goofi, uid: &str) -> [f64; 2] {
    let p = &g.doc()["nodes"][uid]["pos"];
    [p[0].as_f64().unwrap(), p[1].as_f64().unwrap()]
}

#[test]
fn a_node_without_a_place_is_packed_clear_and_arrange_lays_a_scope_out_by_dataflow() {
    let g = Goofi::new();
    const GRID: f64 = goofi_graph::canvas::GRID;
    let on_grid = |p: [f64; 2]| p[0] % GRID == 0.0 && p[1] % GRID == 0.0;

    let src = g.call("node add", j!({ "type": "LFO" }))["uid"].as_str().unwrap().to_string();
    let win = g.call("node add", j!({ "type": "Buffer" }))["uid"].as_str().unwrap().to_string();
    let tap = g.call("node add", j!({ "type": "Buffer" }))["uid"].as_str().unwrap().to_string();
    let shelf = pos_of(&g, &tap);

    // `arrange` lays the scope out by dataflow: a source left of what it feeds, on the grid.
    g.call("link add", j!({ "from": ep(&src, "out"), "to": ep(&win, "input") }));
    g.call("link add", j!({ "from": ep(&src, "out"), "to": ep(&tap, "input") }));
    let moved = g.call("nodes arrange", j!({}))["moved"].as_u64().unwrap();
    assert!(moved >= 1, "the shelf is not a flow");
    let (a, b, c) = (pos_of(&g, &src), pos_of(&g, &win), pos_of(&g, &tap));
    assert!(on_grid(a) && on_grid(b) && on_grid(c), "arranged onto the grid: {a:?} {b:?} {c:?}");
    assert!(b[0] > a[0] && c[0] > a[0], "the source sits left of both sinks: {a:?} {b:?} {c:?}");
    assert_eq!(b[0], c[0], "the two sinks share a column: {b:?} {c:?}");
    assert_ne!(b[1], c[1], "…and not a row");
    assert_eq!(g.call("nodes arrange", j!({}))["moved"], 0, "arrange is idempotent");
    // One step, taken back whole.
    g.call("undo", j!({}));
    assert_eq!(pos_of(&g, &tap), shelf, "undo restores the shelf");

    // A fan-out stacks in the order of the outputs it hangs from, whatever order its nodes were
    // made in, and a lead cable runs level: from its port to a port on the same row.
    let add = |ty: &str| g.call("node add", j!({ "type": ty }))["uid"].as_str().unwrap().to_string();
    let (low, mid, high, bus, next) = (add("_TestSink"), add("_TestSink"), add("_TestBus"), add("_TestBus"), add("_TestSink"));
    g.call("link add", j!({ "from": ep(&bus, "z"), "to": ep(&low, "input") }));
    g.call("link add", j!({ "from": ep(&bus, "y"), "to": ep(&mid, "input") }));
    g.call("link add", j!({ "from": ep(&bus, "x"), "to": ep(&high, "c") }));
    g.call("link add", j!({ "from": ep(&high, "x"), "to": ep(&next, "input") }));
    g.call("nodes arrange", j!({}));
    let at = |uid: &str| pos_of(&g, uid);
    assert!(at(&bus)[0] < at(&high)[0] && at(&high)[0] < at(&next)[0], "a column per depth: {:?} {:?} {:?}", at(&bus), at(&high), at(&next));
    assert!(at(&high)[0] == at(&mid)[0] && at(&mid)[0] == at(&low)[0], "what the bus feeds shares a column");
    assert!(at(&high)[1] < at(&mid)[1] && at(&mid)[1] < at(&low)[1],
            "the fan-out stacks as the outputs x, y, z do: {:?} {:?} {:?}", at(&high), at(&mid), at(&low));
    // `x` is the bus's first port and `c` the third of what it feeds, two slot units down.
    assert_eq!(at(&high)[1] + 2.0 * GRID, at(&bus)[1], "the cable from x into c runs level");
    assert_eq!(at(&next)[1], at(&high)[1], "…and so does the one out of it");
    assert_eq!(g.call("nodes arrange", j!({}))["moved"], 0, "arrange is idempotent");
}
