//! The patch clock: its position pauses, jumps and restarts at a length, an expression's `t` and
//! the machines stand with it, and the run time that stamps a frame never stops.

use std::sync::Arc;

use goofi_runtime::python::inproc::PyExprEvaluator;
use goofi_tests::{f32s, hex, j, number, Goofi, Viewer};

fn time(g: &Goofi) -> f64 {
    number(g, "clock.time")
}

#[test]
fn the_position_pauses_jumps_and_restarts_and_the_run_time_goes_on() {
    let g = Goofi::new();
    g.graph().set_evaluator(Arc::new(PyExprEvaluator::new().unwrap()));
    // The position plays from the load, and `t` is the position.
    let began = time(&g);
    g.until("the position to play", |g| (time(g) > began).then_some(()));
    assert_eq!(number(&g, "clock.playing"), 1.0);
    let reader = g.add("_TestScalar");
    g.call("node param edit", j!({ "node": hex(reader), "param": "control/value", "expression": "t" }));
    let probe = g.probe(reader, "out");
    let read = |_: &Goofi| probe.latest().map(|d| (f64::from(f32s(&d)[0]), d.meta().procstart().unwrap_or(f64::NAN)));
    g.until("the node to read the position", |g| read(g).filter(|(t, _)| *t > 0.0));

    // A pause holds the position, and with it `t`; the node runs on, and its stamps go on.
    assert_eq!(g.call("clock set", j!({ "playing": false }))["playing"], j!(false));
    let held = time(&g);
    assert_eq!(number(&g, "clock.playing"), 0.0);
    let (_, stamped) = g.until("the node to read the held position", |g| read(g).filter(|(t, _)| (*t - held).abs() < 1e-3));
    g.until("a later stamp on the held position", |g| read(g).filter(|(t, at)| (*t - held).abs() < 1e-3 && *at > stamped));

    // A jump puts it anywhere, paused or not; a resume plays from there; a stop is both at once.
    g.call("clock set", j!({ "time": 100.0 }));
    assert_eq!(time(&g), 100.0);
    g.call("clock set", j!({ "playing": true }));
    g.until("the position to play from the jump", |g| (time(g) > 100.0).then_some(()));
    assert_eq!(g.call("clock set", j!({ "playing": false, "time": 0.0 })), j!({ "playing": false, "time": 0.0, "section": null }));
    assert!(g.refuse("clock set", j!({ "time": -1.0 })).contains("at least 0"));

    // With a length, in beats, the position restarts from 0 when it reaches it. At the tempo of
    // 120 a beat is half a second.
    g.call("variable entry edit", j!({ "name": "clock.length", "value": 0.4 }));
    g.call("clock set", j!({ "playing": true }));
    let mut last = time(&g);
    g.until("the position to restart at the length", |g| {
        let now = time(g);
        (now < std::mem::replace(&mut last, now)).then_some(())
    });
    // Endless again.
    g.call("variable entry edit", j!({ "name": "clock.length", "value": 0.0 }));

    // A machine steps by the position.
    for (op, payload) in [
        ("machine add", j!({ "name": "pulse" })),
        ("machine state add", j!({ "machine": "pulse", "name": "a" })),
        ("machine state add", j!({ "machine": "pulse", "name": "b" })),
        ("machine transition add", j!({ "machine": "pulse", "from": "a", "to": "b" })),
        ("machine transition add", j!({ "machine": "pulse", "from": "b", "to": "a" })),
        ("machine state edit", j!({ "machine": "pulse", "name": "a", "mode": "sequence", "interval": 0.1 })),
        ("machine state edit", j!({ "machine": "pulse", "name": "b", "mode": "sequence", "interval": 0.1 })),
        ("machine playhead add", j!({ "machine": "pulse", "name": "p", "start": "a" })),
    ] {
        g.call(op, payload);
    }
    let state = |g: &Goofi| g.variable("pulse.p_state").as_str().unwrap_or_default().to_string();
    g.until("the playhead to move", |g| (state(g) == "b").then_some(()));
    // Paused, no beat comes due: the playhead rests where it is for longer than its interval.
    g.call("clock set", j!({ "playing": false }));
    let rests = state(&g);
    assert!(g.stays(|g| state(g) == rests), "a paused clock holds the machine");
    // Played again, the beat comes due.
    g.call("clock set", j!({ "playing": true }));
    g.until("the playhead to move on", |g| (state(g) != rests).then_some(()));

    // A paused clock plays again from zero on a load: the clock is the patch's.
    g.call("variable entry edit", j!({ "name": "clock.bpm", "value": 90.0 }));
    g.call("clock set", j!({ "playing": false, "time": 50.0, "section": [40.0, 60.0] }));
    assert_eq!((number(&g, "clock.from"), number(&g, "clock.to")), (40.0, 60.0), "the variables say the section");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clock.gfi");
    g.call("session save", j!({ "path": path.to_string_lossy() }));
    g.call("session load", j!({ "path": path.to_string_lossy() }));
    assert_eq!((number(&g, "clock.playing"), number(&g, "clock.bpm")), (1.0, 90.0), "the clock plays, and its tempo rode the file");
    assert!(time(&g) < 50.0, "the position began again");
    assert!(g.call("clock set", j!({}))["section"].is_null(), "a section is of the patch that was");
    assert_eq!((number(&g, "clock.from"), number(&g, "clock.to")), (0.0, 0.0), "and the variables with it");
}

/// The position is a functional: a viewer of `clock.time` is served its value at each tick, which
/// the reducer works out with the patch's evaluator. A snapshot reads the same slot under the
/// graph. Neither waits on the other, so every read answers while the viewer watches.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_snapshot_of_the_position_answers_while_a_viewer_watches_it() {
    let g = Goofi::new();
    g.graph().set_evaluator(Arc::new(PyExprEvaluator::new().unwrap()));
    let base = g.serve().await;
    let mut viewer = Viewer::open(&base, "variables", "clock.time").await;
    viewer.decoded().await;
    let done = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|s| {
        for _ in 0..2 {
            s.spawn(|| {
                while !done.load(std::sync::atomic::Ordering::Acquire) {
                    let got = g.call("node snapshot", j!({ "output": "variables/clock.time" }));
                    assert!(got.is_object(), "{got}");
                }
            });
        }
        tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(async {
                for _ in 0..200 {
                    viewer.frame().await;
                }
            })
        });
        done.store(true, std::sync::atomic::Ordering::Release);
    });
}
