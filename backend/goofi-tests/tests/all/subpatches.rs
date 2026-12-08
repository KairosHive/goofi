//! Sub-patches: a flat tree of uids plus stub "symlinks", and no sharing.
//!
//! A boundary is a NAMING indirection — the runtime link is always flat, leaf to leaf. A port is a
//! node to every op that can name one, and the two link acts that look like one crossing are two
//! ordinary links in two scopes: node→facade above, port→member inside.

use serde_json::Value;

use goofi_tests::{Goofi, ep, hex, j};

fn uid(hex: &str) -> goofi_graph::Uid {
    goofi_graph::Uid::from_hex(hex).expect("a uid")
}

fn boundary(g: &Goofi, inst: &str, dir: &str) -> String {
    g.add_in(if dir == "in" { "InArray" } else { "OutArray" }, inst)
}

/// The inner wire of a port, as the op vocabulary spells it: a link inside the sub-patch, with the
/// port on whichever end its direction puts it.
fn wire(g: &Goofi, bnd: &str, dir: &str, node: &str, slot: &str) -> Value {
    let p = match dir {
        "in" => j!({ "from": ep(bnd, "value"), "to": ep(node, slot) }),
        _ => j!({ "from": ep(node, slot), "to": ep(bnd, "value") }),
    };
    g.call("link add", p)
}

/// The port of `inst` whose type is `ty`, and its inner wire.
fn port_of(g: &Goofi, inst: &str, ty: &str) -> (String, Option<(String, String)>) {
    let doc = g.doc();
    let id = g
        .ports(inst)
        .into_iter()
        .find(|p| doc["nodes"][p]["type"] == ty)
        .unwrap_or_else(|| panic!("no {ty} port on {inst}: {}", doc["nodes"]));
    let inner = g.inner(&id);
    (id, inner)
}

#[test]
fn grouping_mints_a_port_for_every_crossing_cable_and_expanding_gives_them_back() {
    let g = Goofi::new();
    let osc = g.add("LFO");
    let buf = g.add("Buffer");
    let sink = g.add("Buffer");
    g.link(osc, "out", buf, "input");
    g.link(buf, "out", sink, "input");

    // The SELECTION is what decides which side of the boundary a cable is on. Grouping the middle
    // node alone leaves both its cables crossing, so grouping has to mint a port for each — the
    // sub-patch would otherwise be born unreachable from the patch it was cut out of.
    let inst = g.group(&[hex(buf)]);
    let rec = g.doc()["nodes"][&inst].clone();
    // A facade is a node record; a TOP-LEVEL one simply names no scope, exactly as a root node does.
    assert_eq!(rec["type"], "SubPatch", "the facade is a node record: {rec}");
    // Its display name is minted from the ONE namespace, so it counts sub-patches — never uids.
    assert_eq!(rec["name"], "subpatch0", "the first sub-patch in a patch is subpatch0: {rec}");
    assert!(rec.get("scope").is_none(), "a top-level scope names no parent: {rec}");

    let ports = g.ports(&inst);
    assert_eq!(ports.len(), 2, "one port per crossing cable, and not one per cable: {ports:?}");
    let (inp, in_inner) = port_of(&g, &inst, "InArray");
    let (outp, out_inner) = port_of(&g, &inst, "OutArray");
    assert_eq!(in_inner, Some((hex(buf), "input".into())), "the incoming cable's port feeds the member slot it crossed at");
    assert_eq!(out_inner, Some((hex(buf), "out".into())), "and the outgoing one drains that one");
    assert_eq!(g.members(&inst), {
        let mut want = vec![hex(buf), inp.clone(), outp.clone()];
        want.sort();
        want
    }, "the member and its two ports are what the scope holds");

    // A crossing cable now STOPS at the port it crosses at, and the port carries it the rest of the
    // way: one wire each side of the wall, both ordinary links. Where the frames really go is the
    // graph's to resolve at plan time, not something the stored link has to spell out.
    let links = g.doc()["links"].as_object().map(|l| l.values().cloned().collect::<Vec<_>>()).unwrap_or_default();
    let wire = |a: &str, b: &str| links.iter().any(|l| l["node_out"] == a && l["node_in"] == b);
    assert!(wire(&hex(osc), &inp), "the cable in stops at the port: {links:?}");
    assert!(wire(&inp, &hex(buf)), "…and the port carries it to the member: {links:?}");
    assert!(wire(&hex(buf), &outp), "the cable out drains into its port: {links:?}");
    assert!(wire(&outp, &hex(sink)), "…and the port carries it onward: {links:?}");
    assert_eq!(links.len(), 4, "two cables, each in two halves, and nothing else: {links:?}");

    // Expanding is the exact inverse: the ports go, the members come back, the cables never moved.
    g.call("nodes ungroup", j!({ "subpatch": inst }));
    assert!(g.instances().is_empty(), "the instance dropped out of the forest");
    assert_eq!(g.nodes().len(), 3, "and every leaf came back to root");
    let after = g.doc()["links"].as_object().map(|l| l.values().cloned().collect::<Vec<_>>()).unwrap_or_default();
    assert_eq!(after.len(), 2, "each cable is whole again, spliced across the vanished ports: {after:?}");
    let whole = |a: &str, b: &str| after.iter().any(|l| l["node_out"] == a && l["node_in"] == b);
    assert!(whole(&hex(osc), &hex(buf)) && whole(&hex(buf), &hex(sink)),
            "and each names the leaves it always ran between: {after:?}");

    // …and UNDOING that expand puts the wall back whole: the ports return as the nodes they are,
    // each cable is two halves again, and the join the wall's removal made is gone. A join left
    // behind is a cable running straight through a restored boundary that both ends face across.
    g.call("undo", j!({}));
    let regrouped = g.doc()["links"].as_object().map(|l| l.values().cloned().collect::<Vec<_>>()).unwrap_or_default();
    let back = |a: &str, b: &str| regrouped.iter().any(|l| l["node_out"] == a && l["node_in"] == b);
    assert_eq!(g.ports(&inst).len(), 2, "both ports came back: {:?}", g.ports(&inst));
    assert!(back(&hex(osc), &inp) && back(&inp, &hex(buf)), "the cable in is two halves again: {regrouped:?}");
    assert!(back(&hex(buf), &outp) && back(&outp, &hex(sink)), "…and so is the cable out: {regrouped:?}");
    assert!(!back(&hex(osc), &hex(buf)), "and the join across the wall is gone: {regrouped:?}");
    assert_eq!(regrouped.len(), 4, "four halves and nothing else: {regrouped:?}");
    // …and REDO is that same list read backwards, so the two orders have to both be legal: the
    // joins may only go back once the wall is down again, which is what refuses if they are not.
    g.call("redo", j!({}));
    assert!(g.instances().is_empty(), "redo expands it again");
    assert_eq!(g.doc()["links"].as_object().map(|l| l.len()), Some(2), "each cable whole once more");

    // Widen the selection and the cable between the two stops crossing, so nothing is minted for it.
    let both = g.group(&[hex(osc), hex(buf)]);
    let (drain, _) = port_of(&g, &both, "OutArray");
    assert_eq!(g.ports(&both), vec![drain.clone()], "only buf→sink still crosses");
    assert!(g.members(&both).contains(&hex(osc)), "both leaves are in the scope");
    assert!(g.members(&both).contains(&hex(buf)));

    // A node added inside a scope stays inside it through undo and redo.
    let inner = g.call("node add", j!({ "type": "Buffer", "inst_id": both, "pos": [10.0, 20.0] }))
        ["uid"].as_str().unwrap().to_string();
    assert!(g.members(&both).contains(&inner), "a DIRECT member of the entered scope");
    g.call("undo", j!({}));
    assert!(!g.nodes().contains(&inner), "undo removed the node");
    g.call("redo", j!({}));
    assert!(g.members(&both).contains(&inner), "redo put it back INSIDE the scope, not at root");

    // A port is authored by hand: its record is the slot, and the inner wire is a separate act.
    let feed = boundary(&g, &both, "in");
    let fresh = g.doc()["nodes"][&feed].clone();
    assert_eq!(fresh["scope"], both, "a port names the sub-patch it is a port of: {fresh}");
    assert_eq!(fresh["type"], "InArray", "…and its type says which way it faces, and at what dtype");
    assert!(g.inner(&feed).is_none(), "…while the inner wire is a separate act it has not had yet");
    assert!(g.members(&both).contains(&feed), "an unwired port is a member like any other");
    // The wire and the label are two node ops — `compound` keeps them one undo step.
    let bnd = boundary(&g, &both, "out");
    g.call("compound", j!({ "ops": [
        { "op": "node edit", "payload": { "node": bnd, "name": "wave", "pos": [12.0, 34.0] } },
        { "op": "link add", "payload": { "from": ep(&inner, "out"), "to": ep(&bnd, "value") } },
    ] }));
    assert_eq!(g.inner(&bnd), Some((inner, "out".into())), "the inner wire is a link");
    assert_eq!(g.doc()["nodes"][&bnd]["name"], "wave", "renamed, and the port's uid is unchanged");
}

#[test]
fn a_sub_patch_is_copied_whole_and_the_copy_owes_the_original_nothing() {
    // Copying a sub-patch copies everything it contains, to any depth. The fragment `nodes copy`
    // reads is the `.gfi`'s own shape: the same pair of ops for a leaf and for a selection.
    let g = Goofi::new();
    let osc = g.add("LFO");
    let buf = g.add("Buffer");
    let sink = g.add("Buffer");
    g.link(osc, "out", buf, "input");
    g.link(buf, "out", sink, "input");

    // An inner sub-patch around the Buffer, then an outer one around that: a copy has to recurse.
    // The Buffer reads its neighbour by name on two params, so the copy has both to get right.
    // A third member is NAMED like a slot: a paste must rename the copied
    // node and never the slot label that happens to spell the same word.
    let lfo = g.add("LFO");
    g.call("node edit", j!({ "node": hex(lfo), "name": "lfo" }));
    g.call("node param edit", j!({ "node": hex(buf), "param": "common/max_frequency",
                                   "expression": "nd('lfo')" }));
    g.call("node param edit", j!({ "node": hex(buf), "param": "buffer/size", "expression": "nd('lfo')" }));
    let decoy = g.add("LFO");
    g.call("node edit", j!({ "node": hex(decoy), "name": "out" }));
    let inner = g.group(&[hex(buf), hex(lfo), hex(decoy)]);
    let outer = g.group(std::slice::from_ref(&inner));
    assert_eq!(g.doc()["nodes"][&outer]["name"], "subpatch1", "the second sub-patch is subpatch1");

    let before_nodes = g.nodes().len();
    let fragment = g.call("nodes copy", j!({ "nodes": [outer] }))["doc"].clone();
    // A fragment holds the whole subtree, and beside it the one cable that feeds it from outside.
    assert_eq!(fragment["inputs"].as_array().map(Vec::len), Some(1), "the LFO's cable into the facade: {fragment}");
    let held = fragment["nodes"].as_object().expect("a nodes map").len();
    assert_eq!(held, 9, "two facades, their four ports, and the three leaves inside: {fragment}");
    assert!(fragment["links"].as_object().is_some_and(|l| !l.is_empty()), "…and its inner wiring: {fragment}");

    let rename = g.call("nodes paste", j!({ "doc": fragment, "pos": [400.0, 0.0] }))["rename"].clone();
    let copy = rename[&outer].as_str().expect("the copy's facade uid").to_string();
    assert_ne!(copy, outer, "a copy is a new node, at a new uid");
    assert_eq!(rename.as_object().map(|m| m.len()), Some(held), "every record was minted: {rename}");

    // The whole shape came with it: a nested scope inside, holding a Buffer, behind its own ports.
    let copied_inner = g.members(&copy).into_iter()
        .find(|m| g.instances().contains(m))
        .expect("the nested sub-patch was copied too");
    assert_ne!(copied_inner, inner, "…as a fresh scope, not a second reference to the original");
    let doc = g.doc();
    let leaf = g.members(&copied_inner).into_iter()
        .find(|m| doc["nodes"][m]["type"] == "signal:Buffer")
        .expect("the innermost member came along");
    assert_ne!(leaf, hex(buf), "at its own uid");
    assert!(g.nodes().len() > before_nodes, "the copy added nodes rather than re-pointing at them");

    // An expression INSIDE the copy names the copy's own node. A fragment carries display names,
    // and a paste mints fresh ones — so a source left spelling the original's name binds the copy
    // to the original, and deleting the original then breaks a sub-patch that only looks separate.
    let doc_now = g.doc();
    let inner_osc = g.members(&copied_inner).into_iter()
        .find(|m| doc_now["nodes"][m]["type"] == "signal:LFO")
        .expect("the copied oscillator");
    let copy_name = doc_now["nodes"][&inner_osc]["name"].as_str().unwrap().to_string();
    let bound = g.call("node state", j!({ "node": leaf }))["text"].as_str().unwrap().to_string();
    assert_eq!(bound.matches(&format!("nd('{copy_name}')")).count(), 2,
               "both params read the copy's OWN oscillator `{copy_name}`, the slot label untouched: {bound}");
    assert!(!bound.contains("no node named"), "…and that name resolves: {bound}");
    assert!(!bound.contains("nd('lfo')"), "…and nothing still reads the original's: {bound}");

    // …and it is ONE undo step, however deep it went.
    assert_eq!(g.call("undo", j!({}))["changed"], true); // the whole copy
    assert!(!g.instances().contains(&copy), "undo took the copied subtree whole");
    assert_eq!(g.nodes().len(), before_nodes, "leaving exactly what was there before: {:?}", g.nodes());

    // A fragment outlives the patch it was read from, which is what makes a paste into a SECOND
    // goofi work — the clipboard carries the shape, never a uid the other side has to still hold.
    // Its outside cable stays behind: the node there with the LFO's uid and name is another node.
    let elsewhere = Goofi::new();
    let twin = elsewhere.add("LFO");
    assert_eq!((hex(twin), elsewhere.doc()["nodes"][hex(twin)]["name"].clone()),
               (hex(osc), g.doc()["nodes"][hex(osc)]["name"].clone()), "the twin wears the LFO's uid and name");
    let pasted = elsewhere.call("nodes paste", j!({ "doc": g.call("nodes copy", j!({ "nodes": [outer] }))["doc"] }));
    assert_eq!(pasted["warnings"].as_array().map(Vec::len), Some(1), "the outside cable is reported dropped: {pasted}");
    let there = elsewhere.doc();
    assert!(there["links"].as_object().is_some_and(|l| l.values().all(|l| l["node_out"] != hex(twin))),
            "…and the twin feeds nothing: {}", there["links"]);
    let landed = elsewhere.call("nodes paste", j!({ "doc": g.call("nodes copy", j!({ "nodes": [inner] }))["doc"] }))
        ["rename"].clone();
    let there = landed[&inner].as_str().expect("the sub-patch landed").to_string();
    assert!(elsewhere.instances().contains(&there), "…as a sub-patch: {:?}", elsewhere.instances());
    assert_eq!(elsewhere.members(&there).len(), g.members(&inner).len(), "with everything it held");
}

#[test]
fn frames_cross_a_boundary_and_stop_when_the_cable_is_cut() {
    // The NODE-TO-NODE plane, which no other test reaches across a sub-patch wall: `running.rs`
    // proves the viewer/reducer plane and would stay green while every frame stopped flowing here.
    // A boundary is bookkeeping — grouping, nesting and expanding must not interrupt a stream.
    let g = Goofi::new();
    let src = g.add("_TestCounter");
    let dst = g.add("_TestEcho");
    g.ready(src);
    g.ready(dst);
    let at_dst = g.probe(dst, "out");
    g.link(src, "out", dst, "input");
    g.until("a frame before any sub-patch exists", |_| at_dst.latest());

    // Collapsing the consumer is pure bookkeeping: the wire is the same wire. Asked as a RISING
    // count, because `latest` is sticky — it answers with the last frame forever, so it cannot
    // tell a running stream from one that stopped a moment ago.
    let inst = g.group(&[hex(dst)]);
    at_dst.flows(&g, "frames after grouping: grouping did not interrupt the stream");

    // A fresh member behind a fresh IN port: nothing feeds it until BOTH sides are wired.
    let mid = g.add_in("_TestEcho", &inst);
    let mid_uid = uid(&mid);
    g.ready(mid_uid);
    let at_mid = g.probe(mid_uid, "out");
    let port = boundary(&g, &inst, "in");
    wire(&g, &port, "in", &mid, "input");

    // Wiring the OUTSIDE is what makes frames cross. This is the step a planner that drops a port
    // endpoint fails, and it fails nowhere else.
    g.call("link add", j!({ "from": ep(hex(src), "out"), "to": ep(&inst, &port) }));
    g.until("a frame to cross the boundary", |_| at_mid.latest());

    // Cutting the outer cable stops it, through the same door. The cut reaches the node OFF the
    // graph lock, so a frame already in flight may still land — the baseline is taken from settled
    // state: re-read until one whole settle window passes with no frame.
    g.call("link remove", j!({ "from": ep(hex(src), "out"), "to": ep(&inst, &port) }));
    at_mid.settled(&g, "the stream to stop after the cut");

    // Re-wire, then nest the whole sub-patch one level deeper. The chain of ports lengthens and the
    // frames must still arrive — a relay walk that stops at the first hop fails here.
    g.call("link add", j!({ "from": ep(hex(src), "out"), "to": ep(&inst, &port) }));
    g.until("frames again after re-wiring", |_| at_mid.latest());
    let outer = g.group(std::slice::from_ref(&inst));
    at_mid.flows(&g, "frames after nesting: nesting kept the stream alive");

    // …and expanding splices the chain back to one hop without dropping a frame.
    g.call("nodes ungroup", j!({ "subpatch": outer }));
    at_mid.flows(&g, "frames after the expand: expanding spliced the cable rather than cutting it");

    // Deleting the SOURCE stops it, and that is a different door from cutting the cable: the wire
    // it drops ends on a PORT, and a re-plan aimed at a port re-plans nothing by itself — what has
    // to be reached is the leaf behind it.
    g.call("node remove", j!({ "node": hex(src) }));
    at_mid.settled(&g, "the stream to stop after the source left");

    // Feed it again, then delete the PORT itself. A port relays, so its removal has to end the
    // relay — dropping its cables without re-planning leaves the member behind it subscribed to a
    // feed that no longer exists, and nothing above notices.
    let src2 = g.add_ready("_TestCounter");
    g.call("link add", j!({ "from": ep(hex(src2), "out"), "to": ep(&inst, &port) }));
    at_mid.flows(&g, "frames from the second source: the sub-patch takes a new feed on the same port");
    g.call("node remove", j!({ "node": port }));
    at_mid.settled(&g, "the stream to stop after the port left");
}
