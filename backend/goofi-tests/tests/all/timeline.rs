//! The timeline: a curve track and a note track written through ops, read through their groups'
//! variables at the clock's position, renamed, saved, reopened and undone.

use std::sync::Arc;

use goofi_runtime::python::inproc::PyExprEvaluator;
use goofi_tests::{hex, j, number, Goofi};
use serde_json::Value;

/// The velocity a note track holds for `pitch` now.
fn held(g: &Goofi, name: &str, pitch: usize) -> f64 {
    g.variable(name)[pitch].as_f64().unwrap_or(f64::NAN)
}

/// Put the paused clock at `time`.
fn at(g: &Goofi, time: f64) {
    g.call("clock set", j!({ "playing": false, "time": time }));
}

#[test]
fn a_track_writes_its_group_at_the_clocks_position() {
    let g = Goofi::new();
    g.graph().set_evaluator(Arc::new(PyExprEvaluator::new().unwrap()));
    at(&g, 0.0);
    // A track's times are beats: at a tempo of 60 a beat is a second.
    g.call("variable entry edit", j!({ "name": "clock.bpm", "value": 60.0 }));

    // A curve track: one value, eased between its keyframes and held outside them.
    let sweep = g.call("timeline track add", j!({ "kind": "curve", "name": "sweep" }));
    assert_eq!(sweep["name"], j!("sweep"));
    let ramp = j!([{ "at": 3.0, "value": 10.0 }, { "at": 1.0, "value": 0.0 }]);
    g.call("timeline track edit", j!({ "track": "sweep", "range": [0.0, 10.0], "keys": ramp }));
    let listed = g.call("variable list", j!({}));
    assert_eq!(listed["groups"]["sweep"]["owner"]["track"], sweep["id"], "the track's group is the track's: {}", listed["groups"]);
    let held_as = g.doc()["timeline"][sweep["id"].as_str().unwrap()].clone();
    assert_eq!((&held_as["keys"][0]["at"], &held_as["range"]), (&j!(1.0), &j!([0.0, 10.0])), "the keyframes are held in time order: {held_as}");
    for (time, value) in [(0.0, 0.0), (1.0, 0.0), (2.0, 5.0), (3.0, 10.0), (9.0, 10.0)] {
        at(&g, time);
        g.until(&format!("the level at {time}"), |g| ((number(g, "sweep.value") - value).abs() < 1e-3).then_some(()));
    }
    // A time follows the tempo: beat 2 is one second at 120 and two at 60.
    at(&g, 1.0);
    g.call("variable entry edit", j!({ "name": "clock.bpm", "value": 120.0 }));
    g.until("the level at beat 2 of a tempo of 120", |g| ((number(g, "sweep.value") - 5.0).abs() < 1e-3).then_some(()));
    g.call("variable entry edit", j!({ "name": "clock.bpm", "value": 60.0 }));
    g.until("the level at beat 1 of a tempo of 60", |g| (number(g, "sweep.value") == 0.0).then_some(()));

    // A note track: the velocity of each note the position is in, as a device's `notes` has it.
    g.call("timeline track add", j!({ "kind": "note", "name": "keys" }));
    g.call("timeline track edit", j!({ "track": "keys", "notes": [{ "at": 1.0, "length": 1.0, "pitch": 60, "velocity": 0.5 }] }));
    for (time, velocity) in [(0.5, 0.0), (1.5, 0.5), (2.5, 0.0)] {
        at(&g, time);
        g.until(&format!("the note at {time}"), |g| (held(g, "keys.notes", 60) == velocity).then_some(()));
    }

    // A rename moves the group with what it holds, and every expression that reads it follows.
    let reader = g.add("_TestScalar");
    g.call("node param edit", j!({ "node": hex(reader), "param": "control/value", "expression": "vars.sweep.value" }));
    at(&g, 2.0);
    g.call("timeline track edit", j!({ "track": "sweep", "to": "rise" }));
    assert_eq!(g.doc()["nodes"][hex(reader)]["params"]["control"]["value"]["expression"], j!("vars.rise.value"));
    g.until("the renamed track's variable", |g| ((number(g, "rise.value") - 5.0).abs() < 1e-3).then_some(()));

    // Saved and opened elsewhere, the tracks come back and play; their variables are theirs to derive.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("timeline.gfi");
    g.call("session save", j!({ "path": path.to_string_lossy() }));
    let manifest = g.call("session manifest", j!({}))["yaml"].as_str().unwrap().to_string();
    assert!(manifest.contains("timeline:") && !manifest.contains("keys.notes"), "{manifest}");
    let mut archive = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
    let files: Vec<String> = (0..archive.len()).map(|i| archive.by_index(i).unwrap().name().unwrap().into_owned()).collect();
    assert!(!files.iter().any(|f| f.contains("keys.notes")), "the file carries no value its owner derives: {files:?}");
    let other = Goofi::new();
    other.graph().set_evaluator(Arc::new(PyExprEvaluator::new().unwrap()));
    other.call("session load", j!({ "path": path.to_string_lossy() }));
    assert_eq!(other.doc()["timeline"], g.doc()["timeline"]);
    at(&other, 1.5);
    other.until("the loaded note", |g| (held(g, "keys.notes", 60) == 0.5).then_some(()));

    // A removed track takes its group; undo walks every edit back.
    g.call("timeline track remove", j!({ "track": "keys" }));
    assert_eq!(g.variable("keys.notes"), Value::Null);
    while g.call("undo", j!({}))["changed"] == true {}
    assert_eq!(g.doc()["timeline"], j!({}));
    assert!(g.call("variable list", j!({}))["groups"].get("rise").is_none());
}

#[test]
fn a_recording_goes_into_its_track() {
    let g = Goofi::new();
    g.graph().set_evaluator(Arc::new(PyExprEvaluator::new().unwrap()));
    at(&g, 0.0);
    g.call("variable entry edit", j!({ "name": "clock.bpm", "value": 60.0 }));
    let track = |g: &Goofi, name: &str| g.call("timeline list", j!({}))["tracks"].as_object().unwrap().values().find(|t| t["name"] == name).unwrap().clone();
    let keys = |g: &Goofi, name: &str| -> Vec<(f64, f64)> { track(g, name)["keys"].as_array().unwrap().iter().map(|k| (k["at"].as_f64().unwrap(), k["value"].as_f64().unwrap())).collect() };
    let record = |g: &Goofi, name: &str, on: bool| {
        g.call("timeline track record", j!({ "track": name, "on": on }));
        g.until("the track to say whether it records", |g| (number(g, &format!("{name}.recording")) == f64::from(u8::from(on))).then_some(()));
    };
    // Play the clock until it has moved on, pause it, and answer the beat it stands at. A seek
    // would begin another pass of a recording; time that goes by does not.
    let play = |g: &Goofi| -> f64 {
        let from = g.call("clock set", j!({ "playing": true }))["time"].as_f64().unwrap();
        g.until("the clock to move on", |g| (g.call("clock set", j!({}))["time"].as_f64().unwrap() > from + 0.2).then_some(()));
        g.call("clock set", j!({ "playing": false }))["time"].as_f64().unwrap()
    };
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;

    // A curve track records its input: an expression as a param's, with no `me`, and none
    // before one is set.
    g.call("variable entry add", j!({ "name": "desk.level", "value": 0.0 }));
    g.call("timeline track add", j!({ "kind": "curve", "name": "take" }));
    assert!(g.refuse("timeline track record", j!({ "track": "take", "on": true })).contains("no `input`"));
    assert!(g.refuse("timeline track edit", j!({ "track": "take", "input": "me.out.gain" })).contains("without `me`"));
    assert!(g.refuse("timeline track edit", j!({ "track": "take", "rate": 0.0 })).contains("1..120"));
    g.call("timeline track edit", j!({ "track": "take", "input": "sm('seq').head_gain" }));
    let before = j!([{ "at": 0.1, "value": 3.0 }, { "at": 500.0, "value": 7.0 }]);
    g.call("timeline track edit", j!({ "track": "take", "input": "vars.desk.level", "rate": 20.0, "keys": before }));
    // The level is 0 while the clock plays from beat 0 to a beat `up`, where it is 10 and the
    // take ends: its keyframes are in place of those of its stretch, and the one past it stays.
    record(&g, "take", true);
    let up = play(&g);
    g.call("variable entry edit", j!({ "name": "desk.level", "value": 10.0 }));
    record(&g, "take", false);
    let first = keys(&g, "take");
    // The stepper may take a sample more on the way: the take's ends hold whatever it sampled.
    let (start, end) = (first[0], first[first.len() - 2]);
    assert!(start == (0.0, 0.0) && near(end.0, up) && end.1 == 10.0 && first[first.len() - 1] == (500.0, 7.0) && !first.contains(&(0.1, 3.0)), "{first:?} for a take that ends at {up}");
    assert_eq!((&track(&g, "take")["range"], &track(&g, "take")["rate"]), (&j!([0.0, 10.0]), &j!(20.0)), "the range holds what came");

    // A note track records the keys its input holds, a MIDI device's `notes`, on any channel.
    g.graph().variables().grab_midi("pads", "a test port").unwrap();
    let press = |g: &Goofi, key: usize, velocity: f64| {
        let mut keys = vec![0.0; 2048];
        keys[key] = velocity;
        g.graph().variables().drive("pads.notes", goofi_core::Data::numbers(keys));
    };
    g.call("timeline track add", j!({ "kind": "note", "name": "played" }));
    let there = j!({ "at": 0.0, "length": 1.0, "pitch": 50, "velocity": 0.5 });
    g.call("timeline track edit", j!({ "track": "played", "input": "vars.pads.notes", "notes": [there] }));
    // Pitch 80 on channel 2 is down from beat 1 until the clock is paused, and comes up there.
    at(&g, 1.0);
    press(&g, 128 + 80, 0.75);
    record(&g, "played", true);
    let lifted = play(&g);
    press(&g, 0, 0.0);
    record(&g, "played", false);
    let played = track(&g, "played");
    let note = &played["notes"][1];
    assert_eq!((&played["notes"][0], &note["at"], &note["pitch"], &note["velocity"]), (&there, &j!(1.0), &j!(80), &j!(0.75)), "the note is added to those there");
    assert!(near(note["length"].as_f64().unwrap(), lifted - 1.0), "{note} for a key that came up at {lifted}");
}
