//! Parameter modulation through the public expression interface.

use goofi_core::{control, Param};
use goofi_core::node::{EvalCtx, ExprEvaluator};
use goofi_runtime::python::inproc::PyExprEvaluator;

/// What `source` evaluates to once, at `t` on a target of `range`.
fn once(evaluator: &PyExprEvaluator, source: &str, t: f64, range: (f64, f64)) -> Result<goofi_core::Data, goofi_core::node::ExprError> {
    let code = evaluator.compile(source).unwrap();
    let result = evaluator.eval(code.id, &EvalCtx { locals: &[], t, range, state: None });
    evaluator.release(code.id);
    result
}

#[test]
fn modulation_uses_the_current_target_range_and_coordinate() {
    let evaluator = PyExprEvaluator::new().unwrap();
    let evaluate = |source: &str, t: f64, lo: f64, hi: f64| once(&evaluator, source, t, (lo, hi)).map(|d| control::number_of(&d));
    for (t, expected) in [(0.0, 4.0), (0.25, 6.0), (0.75, 2.0)] {
        assert!((evaluate("lfo()", t, 2.0, 6.0).unwrap() - expected).abs() < 1e-10);
    }
    assert_eq!(evaluate("lfo(src=0.25, vmin=-3, vmax=9)", 0.75, 2.0, 6.0).unwrap(), 9.0);
    assert_eq!(evaluate("lfo(src=0.25)", 0.0, -10.0, 10.0).unwrap(), 10.0);
    for t in [-2.3, 0.0, 0.25, 1.0, 100.5] {
        let value = evaluate("nse()", t, 2.0, 6.0).unwrap();
        assert!((2.0..=6.0).contains(&value));
        assert_eq!(value, evaluate(&format!("nse(src={t})"), 999.0, 2.0, 6.0).unwrap());
        let unit = evaluate("nse(vmin=0, vmax=1)", t, 2.0, 6.0).unwrap();
        // The result crosses the f32 carrier, so the two readings agree to f32 precision.
        assert!((value - (2.0 + 4.0 * unit)).abs() < 1e-5);
    }
    assert_ne!(evaluate("nse()", 0.0, 0.0, 1.0).unwrap(), evaluate("nse()", 1.0, 0.0, 1.0).unwrap());
    let left = evaluate("nse()", 1.0 - 1e-6, 0.0, 1.0).unwrap();
    let right = evaluate("nse()", 1.0 + 1e-6, 0.0, 1.0).unwrap();
    assert!((left - right).abs() < 1e-9);
    for kind in ["lfo", "nse"] {
        for freq in [0.0, 0.05, 0.5, 2.0] {
            let actual = evaluate(&format!("{kind}(freq={freq})"), 0.37, 2.0, 6.0).unwrap();
            let expected = evaluate(&format!("{kind}()"), 0.37 * freq, 2.0, 6.0).unwrap();
            assert!((actual - expected).abs() < 1e-10);
            let explicit = evaluate(&format!("{kind}(freq={freq}, src=0.37)"), 999.0, 2.0, 6.0).unwrap();
            assert_eq!(actual, explicit);
        }
    }
    // The result is a frame; the reader reads it into its param, an int rounded.
    let code = evaluator.compile("lfo()").unwrap();
    for (lo, hi) in [(2, 6), (-10, 20)] {
        let target = Param::int(0, lo, hi);
        let result = evaluator.eval(code.id, &EvalCtx { locals: &[], t: 0.25, range: (lo as f64, hi as f64), state: None }).unwrap();
        let read = control::read(&result, &target);
        assert!(matches!(&read, Param::Num { value, int: true, .. } if value[0] == hi as f64), "{read:?}");
    }
    evaluator.release(code.id);
    for source in ["lfo(1)", "nse(1)", "lfo(rate=1)", "nse(rate=1)"] {
        assert!(evaluate(source, 0.0, 0.0, 1.0).is_err(), "{source}");
    }

    // A FUNCTIONAL is a compiled expression's code as a frame: it crosses the wire as bytes, equal
    // by those bytes, and whoever reads it runs it at their own time; a clamp is the code's own.
    let compiled = evaluator.compile("min(2 + 3 * t, 5)").unwrap();
    let frame = goofi_core::Data::functional(compiled.code.clone(), goofi_core::Meta::default());
    evaluator.release(compiled.id);
    let crossed = goofi_codec::decode(&goofi_codec::encode(&frame).unwrap()).unwrap();
    assert_eq!(crossed, frame);
    assert_eq!(crossed.as_functional(), frame.as_functional());
    for (t, want) in [(0.0, 2.0), (0.5, 3.5), (1.0, 5.0), (7.0, 5.0)] {
        let value = goofi_core::node::at(&evaluator, &crossed, t, (0.0, 1.0)).unwrap();
        assert_eq!(control::number_of(&value), want, "at t={t}");
    }
    let plain = goofi_core::Data::number(4.0);
    assert_eq!(goofi_core::node::at(&evaluator, &plain, 9.0, (0.0, 1.0)).unwrap(), plain, "a plain frame is itself");
    assert!(goofi_codec::decode(&goofi_codec::encode(&goofi_core::Data::functional(b"junk".to_vec(), goofi_core::Meta::default())).unwrap()).is_ok());
    assert!(goofi_core::node::at(&evaluator, &goofi_core::Data::functional(b"junk".to_vec(), goofi_core::Meta::default()), 0.0, (0.0, 1.0)).is_err(), "code that is not code is a run error, not a panic");
}

/// Compiling an expression runs none of it: a source that closes the lambda's parenthesis to sit
/// code beside it is refused at compile, and nothing it named has happened.
#[test]
fn compiling_an_expression_runs_nothing_of_it() {
    let evaluator = PyExprEvaluator::new().unwrap();
    let dir = std::env::temp_dir().join(format!("goofi-breakout-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mark = dir.to_string_lossy().replace('\\', "/");
    for source in [
        format!("0), __import__('os').makedirs('{mark}'), (0"),
        format!("0)\n,__import__('os').makedirs('{mark}'),(0"),
        format!("0) for _ in [__import__('os').makedirs('{mark}')]) or (0"),
    ] {
        let compiled = evaluator.compile(&source);
        assert!(compiled.is_err() || !dir.exists(), "{source} built and ran");
        if let Ok(c) = compiled {
            evaluator.release(c.id);
        }
        assert!(!dir.exists(), "compiling {source:?} ran it");
    }
    // A source that only reads oddly is still one expression, and compiles.
    for source in ["t # trailing", "(t +\n 1)", "[1,\n 2][0]", "0) or (1"] {
        let c = evaluator.compile(source).unwrap_or_else(|e| panic!("{source:?}: {e:?}"));
        evaluator.release(c.id);
    }
}

/// The harness's functions as the editor documents them: `goofi_core::node::expr::BUILTINS` is what the
/// completion offers, and the Python in `goofi_runtime::python::inproc::expr` is what runs, so the two are
/// held together here — names, keyword-only arguments, every option, and the math names.
#[test]
fn the_documented_builtins_are_the_harness_and_its_waveforms_scales_and_modes_run() {
    let evaluator = PyExprEvaluator::new().unwrap();
    let evaluate = |source: &str| once(&evaluator, source, 0.0, (0.0, 1.0));
    let number = |source: &str| evaluate(source).map(|d| control::number_of(&d));
    let text = |source: &str| evaluate(source).map(|d| control::text(&d));

    for b in goofi_core::node::expr::BUILTINS.iter().filter(|b| b.kind == "function" && b.pick.is_none()) {
        let signature = text(&format!("str(__import__('inspect').signature({}))", b.name)).unwrap();
        let documented: Vec<&str> = b.args.iter().map(|a| a.name).collect();
        let python: Vec<&str> = signature.trim_matches(|c| c == '(' || c == ')').split(", ").filter(|p| *p != "*").map(|p| p.split('=').next().unwrap()).collect();
        assert_eq!(documented, python, "{}'s arguments as documented and as defined", b.name);
        for a in b.args {
            let keyword_only = signature.find("*, ").is_some_and(|star| signature[star..].contains(&format!(" {}=", a.name)) || signature[star..].starts_with(&format!("*, {}=", a.name)));
            assert_eq!(a.keyword, keyword_only, "{}'s `{}` keyword-only as documented", b.name, a.name);
            for option in a.options {
                let call = format!("{}({}{}='{option}')", b.name, if b.name == "qtz" { "0.5, " } else { "" }, a.name);
                assert!(evaluate(&call).is_ok(), "{call} is an option the harness takes");
            }
            if !a.options.is_empty() {
                let call = format!("{}({}{}='nope')", b.name, if b.name == "qtz" { "0.5, " } else { "" }, a.name);
                let why = evaluate(&call).unwrap_err().0;
                assert!(why.contains(a.options[0]), "{call} is refused naming the options: {why}");
            }
        }
    }
    let names = goofi_core::node::expr::MATH.iter().chain(goofi_core::node::expr::MATH_CONSTANTS).copied().collect::<Vec<_>>().join(", ");
    assert_eq!(number(&format!("len([{names}])")).unwrap() as usize, goofi_core::node::expr::MATH.len() + goofi_core::node::expr::MATH_CONSTANTS.len());
    assert!(evaluate("time()").is_err(), "the wall clock is not in scope; `t` is the patch's");

    // Every waveform spans the range over one cycle of `freq * src`.
    let wave = |fn_: &str, src: f64| number(&format!("lfo(fn='{fn_}', src={src}, vmin=0, vmax=1)")).unwrap();
    for (fn_, src, expected) in [
        ("sin", 0.0, 0.5), ("sin", 0.25, 1.0), ("cos", 0.0, 1.0), ("cos", 0.5, 0.0),
        ("tri", 0.0, 0.0), ("tri", 0.25, 0.5), ("tri", 0.5, 1.0), ("tri", 1.75, 0.5),
        ("sqr", 0.25, 1.0), ("sqr", 0.75, 0.0), ("saw", 0.25, 0.25), ("saw", 1.75, 0.75),
    ] {
        assert!((wave(fn_, src) - expected).abs() < 1e-6, "lfo(fn='{fn_}') at {src}: {} != {expected}", wave(fn_, src));
    }
    assert_eq!(number("lfo(src=0.25, vmin=0, vmax=1)").unwrap(), number("lfo(fn='sin', src=0.25, vmin=0, vmax=1)").unwrap());

    // `qtz` snaps in the unit it is given: volts per octave with C4 at 0 V, or hertz.
    assert!((number("qtz(0.6)").unwrap() - 7.0 / 12.0).abs() < 1e-6, "7.2 semitones up snaps to G, the fifth");
    assert!((number("qtz(440, mode='hz')").unwrap() - 440.0).abs() < 1e-3, "A4 is in C major");
    assert!((number("qtz(450, mode='hz')").unwrap() - 440.0).abs() < 1e-3, "450 Hz snaps down to A4");
    assert!((number("qtz(261.6255653, mode='hz')").unwrap() - 261.6255653).abs() < 1e-3, "C4 is 0 V");
    let frames = evaluate("qtz(np.array([440.0, 450.0]), mode='hz')").unwrap();
    let got: Vec<f64> = control::numbers(&frames).collect();
    assert!(got.iter().all(|v| (v - 440.0).abs() < 1e-2), "{got:?}");
    // C major by default; a scale by name and a root by note: D major pentatonic is D E F# A B.
    let semis = |source: &str| number(source).unwrap() * 12.0;
    assert!((semis("qtz(1.4 / 12)") - 2.0).abs() < 1e-4, "a pitch goes to its nearest degree");
    assert!((semis("qtz(5.4 / 12, 'pentatonic_major', 'D')") - 6.0).abs() < 1e-4, "a named scale and root");
    // A scale that is none is the expression's error, naming what there is.
    let why = format!("{:?}", evaluate("qtz(0, 'nope')").unwrap_err());
    assert!(why.contains("major") && why.contains("dorian"), "{why}");
}

/// A param that leaves a computed expression for a constant keeps its binding, and the expression
/// comes back to that binding: by a mode given alone, and by an undo of the constant. Each return
/// compiles the retained text again, or it reaches the node with no handle and reads as a bare target.
#[test]
fn a_computed_expression_a_mode_or_an_undo_brings_back_runs_again() {
    use goofi_tests::{f32s, hex, j, Goofi};
    let g = Goofi::new();
    g.graph().set_evaluator(std::sync::Arc::new(PyExprEvaluator::new().unwrap()));
    let n = g.add("_TestScalar");
    g.set_param(n, "common", "max_frequency", 50.0);
    g.ready(n);
    let probe = g.probe(n, "out");
    let level = |want: f32| probe.latest().map(|d| f32s(&d)[0]).filter(|v| *v == want).map(|_| ());
    let edit = |change: serde_json::Value| {
        let mut payload = j!({ "node": hex(n), "param": "control/value" });
        payload.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
        let answer = g.call("node param edit", payload);
        assert!(answer["error"].is_null(), "{answer}");
    };

    edit(j!({ "expression": "3 + 4" }));
    g.until("the expression's value", |_| level(7.0));
    edit(j!({ "value": 1 }));
    g.until("the constant", |_| level(1.0));
    edit(j!({ "mode": "expression" }));
    g.until("the retained expression, back by its mode, runs", |_| level(7.0));

    edit(j!({ "value": 1 }));
    g.until("the constant again", |_| level(1.0));
    assert_eq!(g.call("undo", j!({}))["changed"], j!(true));
    g.until("the expression an undo brought back runs", |_| level(7.0));

    // A variable computed by a stateful function keeps its state between evaluations: an edge
    // opens the gate.
    g.call("variable entry add", j!({ "name": "desk.gate", "value": 0.0 }));
    g.call("variable entry edit", j!({ "name": "desk.gate", "expression": "gte(t % 1 - 0.5, decay=1000)" }));
    g.until("the gate to open on an edge", |g| g.variable("desk.gate").as_f64().filter(|v| *v == 1.0));
}
