//! Two engines behind one name: a type id is `engine:Name`, and the bare name is ambiguous.

use goofi_tests::fixtures::LibraryEngine;
use goofi_tests::{hex, j, Goofi};

#[test]
fn a_second_engine_takes_a_name_the_signal_engine_ships() {
    let t = Goofi::new();
    // Both types are advertised, both are addressable, and the bare name is refused as ambiguous.
    t.graph().register_engine(Box::new(LibraryEngine::named("twin", &["LFO"])));

    let rows = t.call("library list", j!({}))["types"].clone();
    let ids: Vec<&str> = rows.as_array().unwrap().iter().map(|r| r["type"].as_str().unwrap()).collect();
    assert!(ids.contains(&"signal:LFO") && ids.contains(&"twin:LFO"), "{ids:?}");

    let why = t.refuse("node add", j!({ "type": "LFO" }));
    assert!(why.contains("signal:LFO") && why.contains("twin:LFO"), "names every candidate: {why}");

    let a = t.add("signal:LFO");
    let b = t.add("twin:LFO");
    let doc = t.doc();
    assert_eq!(doc["nodes"][hex(a)]["type"], "signal:LFO");
    assert_eq!(doc["nodes"][hex(b)]["type"], "twin:LFO");
    assert_eq!(doc["nodes"][hex(a)]["name"], "lfo0", "the minted name is the BARE half");
    assert_eq!(doc["nodes"][hex(b)]["name"], "lfo1");
}
