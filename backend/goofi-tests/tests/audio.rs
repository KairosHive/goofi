//! The audio engine under the external clock: one session, every action through the op
//! vocabulary, every probe the interleaved output a device would receive.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use goofi_tests::{drive, ep, f32s, hex, j, shape, FirstVar, Goofi, Uid};

/// Drive tenths until the output satisfies `want`, and hand that tenth back. Each tenth waits for
/// a control tick first, so a param edit has landed ahead of it.
fn sounds(g: &Goofi, what: &str, want: impl Fn(&[f32]) -> bool) -> Vec<f32> {
    g.until(what, |g| {
        goofi_tests::applied(g);
        let (x, _) = drive(g, TENTH);
        want(&x).then_some(x)
    })
}

/// Drive tenths until CHANNEL 0 of `uid`'s own output satisfies `want`, and hand that back — the
/// node itself rather than the device's sum, for a node no `AudioOut` is behind.
fn heard(g: &Goofi, uid: Uid, what: &str, want: impl Fn(&[f32]) -> bool) -> Vec<f32> {
    let probe = g.probe(uid, "out");
    g.until(what, |g| {
        drive(g, TENTH);
        let d = probe.latest()?;
        let lane = f32s(&d)[..shape(&d)[1]].to_vec();
        want(&lane).then_some(lane)
    })
}

fn peak(v: &[f32]) -> f32 {
    v.iter().fold(0f32, |m, x| m.max(x.abs()))
}

fn mean(v: &[f32]) -> f32 {
    v.iter().sum::<f32>() / v.len() as f32
}

fn crossings(v: &[f32]) -> usize {
    v.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count()
}

/// Crossings scaled to a tenth: a tap's frame holds whatever the last tick drained.
fn per_tenth(v: &[f32]) -> usize {
    crossings(v) * TENTH / v.len().max(1)
}

fn state(g: &Goofi, uid: Uid) -> String {
    g.call("node state", j!({ "node": hex(uid) }))["text"].as_str().unwrap().to_string()
}

/// Ask for a param's list and read it off the `state_update` every client gets — the echo that
/// clears the spinner — rather than through any door of the test's own.
fn refreshed(g: &Goofi, uid: Uid, group: &str, name: &str) -> Vec<String> {
    g.refresh(uid, group, name)["options"][group][name].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect()
}

/// A constant one: an envelope gated open with no attack, which sustains at one for as long as
/// the walk runs. NOT an oscillator held below its first edge — that is a wall-clock budget, and
/// a step that drove a few tenths more read every later sum at minus one.
fn held_one(g: &Goofi) -> Uid {
    let env = g.add("Env");
    g.set_param(env, "env", "attack", 0.0);
    g.set_param(env, "env", "gate", true);
    env
}

/// A tenth of a second at the engine's rate: 44 cycles of 440 Hz, 88 zero crossings.
const TENTH: usize = 4800;

fn near(a: usize, b: usize) -> bool {
    a.abs_diff(b) <= 2
}

#[test]
fn a_patch_sounds_under_the_external_clock() {
    let g = Goofi::new();
    g.graph().set_evaluator(Arc::new(FirstVar::default()));

    // Step: a chain of three sounds at once.
    let osc = g.add("Osc");
    let gain = g.add("Gain");
    let out = g.add("AudioOut");
    g.link(osc, "out", gain, "input");
    g.link(gain, "out", out, "input");
    // A node is made on a thread of its own and lands at a settle: the chain sounds once each
    // reports ready, and never a block before.
    for node in [osc, gain, out] {
        g.ready(node);
    }
    goofi_tests::applied(&g);
    let (a, channels) = drive(&g, TENTH);
    assert_eq!(channels, 1, "a mono chain is heard in mono");
    // Where a signal node says its rate, an audio node says how much of a block's period its
    // `process` takes.
    let mut stats = g.events();
    g.until("the node's share of the block", |g| {
        drive(g, TENTH);
        stats.next("node_stats")["stats"][hex(gain)]["frame_share"].as_f64().filter(|share| *share > 0.0)
    });
    assert!((peak(&a) - 1.0).abs() < 0.01, "a full-scale sine: peak {}", peak(&a));
    assert!(near(crossings(&a), 88), "A4 by default: {} crossings", crossings(&a));

    // Step: a constant param lands within one control hop — the gain, then the pitch, in volts
    // per octave.
    g.set_param(gain, "gain", "gain", 0.5);
    sounds(&g, "half gain", |x| (peak(x) - 0.5).abs() < 0.01);
    g.set_param(osc, "osc", "pitch", 1.75);
    sounds(&g, "an octave up, 880 Hz", |x| near(crossings(x), 176));

    // Step: a bare expression over an audio output is a plan edge at audio rate — the gain reads
    // the oscillator itself, so the output is its square: never negative, full scale.
    let osc_name = g.doc()["nodes"][hex(osc)]["name"].as_str().unwrap().to_string();
    g.bind(gain, "gain", "gain", format!("nd('{osc_name}')"));
    goofi_tests::applied(&g);
    let (d, _) = drive(&g, TENTH);
    assert!(d.iter().all(|x| *x >= -1e-6), "sin² is never negative: min {}", d.iter().cloned().fold(f32::MAX, f32::min));
    assert!((peak(&d) - 1.0).abs() < 0.01, "sin² peaks at one: {}", peak(&d));

    // Step: a multi input sums its wires. A held square is a constant one; with the gain a
    // constant half again, the sum is a half-sine on a half offset.
    let osc2 = held_one(&g);
    g.link(osc2, "out", gain, "input");
    g.call("node param edit", j!({ "node": hex(gain), "param": "gain/gain", "value": 0.5, "mode": "constant" }));
    sounds(&g, "sine plus one, halved, on a half offset", |x| (peak(x) - 1.0).abs() < 0.01 && (mean(x) - 0.5).abs() < 0.02);

    // Step: a loop with no feedback node is excluded and named; what it feeds runs on silence,
    // and breaking the loop clears the fault and the sound comes back.
    let gain2 = g.add("Gain");
    g.link(gain, "out", gain2, "input");
    g.link(gain2, "out", gain, "input");
    for uid in [gain, gain2] {
        g.until("the loop fault to reach the node's state", |g| state(g, uid).contains("loop").then_some(()));
    }
    goofi_tests::applied(&g);
    let (looped, _) = drive(&g, TENTH);
    assert_eq!(peak(&looped), 0.0, "the device hears silence behind the loop");
    g.call("link remove", j!({ "from": ep(hex(gain2), "out"), "to": ep(hex(gain), "input") }));
    g.until("the fault to clear", |g| (!state(g, gain).contains("loop")).then_some(()));
    goofi_tests::applied(&g);
    let (unlooped, _) = drive(&g, TENTH);
    assert!((peak(&unlooped) - 1.0).abs() < 0.01 && (mean(&unlooped) - 0.5).abs() < 0.02, "peak {} mean {}", peak(&unlooped), mean(&unlooped));
    g.call("node remove", j!({ "node": hex(gain2) }));

    // Step: a remove takes its wire out of the sum; a second remove silences the chain; undo
    // brings the oscillator back with its pitch.
    g.call("node remove", j!({ "node": hex(osc2) }));
    goofi_tests::applied(&g);
    let (f, _) = drive(&g, TENTH);
    assert!((peak(&f) - 0.5).abs() < 0.01 && near(crossings(&f), 176), "the sine alone: peak {} crossings {}", peak(&f), crossings(&f));
    g.call("node remove", j!({ "node": hex(osc) }));
    goofi_tests::applied(&g);
    let (silent, _) = drive(&g, TENTH);
    assert_eq!(peak(&silent), 0.0, "nothing feeds the gain");
    assert_eq!(g.call("undo", j!({}))["changed"], true);
    g.ready(osc);
    goofi_tests::applied(&g);
    let (back, _) = drive(&g, TENTH);
    assert!((peak(&back) - 0.5).abs() < 0.01 && near(crossings(&back), 176), "undo restored the 880 Hz oscillator: peak {} crossings {}", peak(&back), crossings(&back));

    // Step: a removed gain hands its oscillator straight to the output, at full scale now.
    g.call("node remove", j!({ "node": hex(gain) }));
    goofi_tests::applied(&g);
    let (through, _) = drive(&g, TENTH);
    assert!((peak(&through) - 1.0).abs() < 0.01 && near(crossings(&through), 176), "the oscillator wired through: peak {} crossings {}", peak(&through), crossings(&through));
    g.call("node remove", j!({ "node": hex(osc) }));

    // Step: every AudioOut naming the device sums into it, each through its own gain; one naming
    // another device is told where the clock is, and leaves the sum until it agrees.
    let out2 = g.add("AudioOut");
    let osc3 = g.add("Osc");
    let gain3 = g.add("Gain");
    g.link(osc3, "out", gain3, "input");
    g.link(gain3, "out", out, "input");
    g.link(gain3, "out", out2, "input");
    for node in [out2, osc3, gain3] {
        g.ready(node);
    }
    goofi_tests::applied(&g);
    let (both, _) = drive(&g, TENTH);
    assert!((peak(&both) - 2.0).abs() < 0.02 && near(crossings(&both), 88), "two outputs sum: peak {} crossings {}", peak(&both), crossings(&both));
    g.set_param(out2, "audio", "gain", 0.5);
    sounds(&g, "the second output's own gain", |x| (peak(x) - 1.5).abs() < 0.02);
    g.set_param(out2, "audio", "device", "elsewhere");
    let why = g.until("the clock's holder to be named", |g| g.error(out2));
    assert!(why.contains("the clock is on `default`"), "{why}");
    sounds(&g, "the disagreeing output to leave the sum", |x| (peak(x) - 1.0).abs() < 0.01);
    g.set_param(out2, "audio", "device", "default");
    g.until("the fault to clear", |g| g.error(out2).is_none().then_some(()));
    sounds(&g, "…and to rejoin", |x| (peak(x) - 1.5).abs() < 0.02);
    g.call("node remove", j!({ "node": hex(out2) }));

    // Step: a channel selection opens the device wide enough to contain the channels named,
    // and puts the signal only on those.
    g.set_param(out, "audio", "channels", "3-4");
    let channels = 4;
    let x = wide(&g, "the sine on channels 3 and 4", channels);
    for c in [0, 1] {
        assert_eq!(peak(&lane(&x, c, channels)), 0.0, "channel {} was not named and is silent", c + 1);
    }
    for c in [2, 3] {
        let l = lane(&x, c, channels);
        assert!((peak(&l) - 1.0).abs() < 0.01, "channel {} carries the sine: peak {}", c + 1, peak(&l));
    }
    g.set_param(out, "audio", "channels", "all");
    wide(&g, "the whole device again", 1);

    // Step: the device list is a refresh answered by the node's own thread and echoed to every
    // client, the host default first; the clock itself reports through `session status`.
    let devices = refreshed(&g, out, "audio", "device");
    assert_eq!(devices[..2], ["default", "browser"], "the two names every machine has stand first");
    let status = g.call("session status", j!({}));
    assert_eq!(status["audio"]["clock"], "external", "{status}");
    assert_eq!(status["audio"]["rate"], 48000.0, "{status}");
    assert!(status["audio"]["device"].is_null(), "no device under the external clock: {status}");
    assert!(status["audio"]["channels"].as_u64().is_some_and(|c| c >= 1), "{status}");
    assert_eq!((status["audio"]["callbacks"].as_u64(), status["audio"]["xruns"].as_u64(), status["audio"]["contended"].as_u64()),
               (Some(0), Some(0), Some(0)), "{status}");

    // Step: a binding the control half evaluates lands at control rate — the gain follows a
    // signal-plane constant through `nd()`, and the value it evaluated to rides the wire.
    let mut events = g.events();
    let source = g.add("_TestConst");
    let source_name = g.doc()["nodes"][hex(source)]["name"].as_str().unwrap().to_string();
    g.set_param(source, "constant", "value", 0.25);
    let bound = g.call(
        "node param edit",
        j!({ "node": hex(gain3), "param": "gain/gain", "expression": format!("nd('{source_name}')"), "mode": "expression" }),
    );
    assert!(bound["error"].is_null(), "{bound}");
    g.until("the constant to modulate the gain", |g| {
        let (x, _) = drive(g, TENTH);
        ((peak(&x) - 0.25).abs() < 0.01).then_some(())
    });
    let reported = loop {
        let ev = events.next("param_values");
        if !ev["nodes"][hex(gain3)]["values"]["gain"].is_null() {
            break ev;
        }
    };
    assert_eq!(reported["nodes"][hex(gain3)]["values"]["gain"]["gain"], 0.25, "{reported}");
    g.set_param(source, "constant", "value", 0.75);
    sounds(&g, "the gain to follow its source", |x| (peak(x) - 0.75).abs() < 0.01);
    g.call("node param edit", j!({ "node": hex(gain3), "param": "gain/gain", "value": 1.0, "mode": "constant" }));
    g.call("node remove", j!({ "node": hex(source) }));

    // Step: the tap — every reader of an audio output subscribes on the derived name: a probe
    // sees whole blocks at the rate, and a signal Buffer fills from them.
    let tapped = g.probe(osc3, "out");
    let block = g.until("the oscillator's tapped blocks", |g| {
        drive(g, TENTH);
        tapped.latest()
    });
    assert_eq!(shape(&block)[0], 1, "{:?}", shape(&block));
    assert!(shape(&block)[1] >= 64 && shape(&block)[1].is_multiple_of(64), "whole blocks: {:?}", shape(&block));
    assert_eq!(block.meta().sfreq(), Some(48_000.0));
    assert!(crossings(&f32s(&block)) > 0 && peak(&f32s(&block)) <= 1.0, "the sine, as it sounds");
    // A signal Buffer fills from the tap through `signal:AudioIn`; the bare cable across the
    // plane is refused, since a crossing is a node that declares the foreign kind, never a wire.
    let buffer = g.add("Buffer");
    let bare = g.try_call("link add", j!({ "from": ep(hex(osc3), "out"), "to": ep(hex(buffer), "input") }));
    assert!(bare.as_ref().is_err_and(|e| e.contains("different data types")), "{bare:?}");
    let framed = g.add("signal:AudioIn");
    g.link(osc3, "out", framed, "input");
    g.link(framed, "out", buffer, "input");
    let buffered = g.probe(buffer, "out");
    let filled = g.until("the buffer to fill from the tap", |g| {
        drive(g, TENTH);
        buffered.latest()
    });
    assert!(shape(&filled)[0] == 1 && crossings(&f32s(&filled)) > 0, "the buffer holds the sine: {:?}", shape(&filled));
    for uid in [framed, buffer] {
        g.call("node remove", j!({ "node": hex(uid) }));
    }

    // Step: a loop closed by `Feedback` runs with no fault: a held one through half gain and
    // back converges on one.
    let held = held_one(&g);
    g.call("link remove", j!({ "from": ep(hex(osc3), "out"), "to": ep(hex(gain3), "input") }));
    g.link(held, "out", gain3, "input");
    g.set_param(gain3, "gain", "gain", 0.5);
    let fb = g.add("audio:Feedback");
    g.link(gain3, "out", fb, "input");
    g.link(fb, "out", gain3, "input");
    g.until("the loop to converge", |g| {
        let (x, _) = drive(g, TENTH);
        let tail = &x[x.len() - 480..];
        ((mean(tail) - 1.0).abs() < 0.01 && peak(&x) <= 1.001).then_some(())
    });
    g.call("node remove", j!({ "node": hex(fb) }));

    // Step: an authored audio node builds, loads behind the boundary and sounds beside the chain.
    let dir = g.state.mount().join("nodes_audio");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("Trap.rs"),
        "use goofi_sdk::audio::goofi_core::SlotType;\n\
         use goofi_sdk::audio::{AudioNode, Block, Manifest, OutputDecl, ParamDecl, ParamSpec};\n\
         goofi_sdk::audio::params! {\n    \
         ARM = ParamDecl { group: \"trap\", name: \"arm\", spec: ParamSpec::Bool { default: false }, expression: None, doc: None, section: 0, show: &[], role: None },\n    \
         }\n\
         static OUTS: &[OutputDecl] = &[OutputDecl { name: \"out\", kind: SlotType::Audio }];\n\
         static MANIFEST: Manifest = Manifest { tags: &[], doc: \"a quarter or a panic\", inputs: &[], outputs: OUTS, params: PARAMS };\n\
         #[derive(Default)]\nstruct Trap;\n\
         impl AudioNode for Trap {\n    \
         fn prepare(&mut self, _rate: f64) {}\n    \
         fn process(&mut self, b: &mut Block<'_>) {\n        \
         if b.params[P::ARM].chan(0)[0] > 0.5 { panic!(\"armed\"); }\n        \
         b.outs[0].chan_mut(0).fill(0.25);\n    \
         }\n}\n\
         goofi_sdk::audio::export!(Trap, MANIFEST);\n",
    )
    .unwrap();
    assert_eq!(g.call("library refresh", j!({}))["added"], j!(["audio:Trap"]));
    let trap = g.add("Trap");
    g.link(trap, "out", out, "input");
    let level = |x: &[f32]| mean(&x[x.len() - 480..]);
    sounds(&g, "the quarter to join the half", |x| (level(x) - 0.75).abs() < 0.01);

    // Step: a panic in `process` is caught at the boundary, never the process's end: the node
    // faults with its own words, leaves the plan so the chain reads silence where it was, and a
    // restart brings it back.
    g.set_param(trap, "trap", "arm", true);
    g.until("the panic to be named", |g| {
        drive(g, TENTH);
        state(g, trap).contains("panic: armed").then_some(())
    });
    sounds(&g, "the quarter to leave the sum", |x| (level(x) - 0.5).abs() < 0.01);
    g.set_param(trap, "trap", "arm", false);
    g.call("node restart", j!({ "node": hex(trap) }));
    g.until("the restarted node to be clean", |g| (!state(g, trap).contains("panic")).then_some(()));
    sounds(&g, "the quarter to rejoin", |x| (level(x) - 0.75).abs() < 0.01);

    // Step: what a node keeps beyond its params rides its blob in the workspace — past a
    // restart, into an archive and back over the live patch, and through a delete and its undo.
    // Exact, not near: the node puts out the count it was born with.
    std::fs::write(
        dir.join("Ticks.rs"),
        "use goofi_sdk::audio::goofi_core::SlotType;\n\
         use goofi_sdk::audio::{AudioNode, Block, Manifest, OutputDecl};\n\
         static OUTS: &[OutputDecl] = &[OutputDecl { name: \"out\", kind: SlotType::Audio }];\n\
         static MANIFEST: Manifest = Manifest { tags: &[], doc: \"counts its blocks, and says the count it was born with\", inputs: &[], outputs: OUTS, params: &[] };\n\
         #[derive(Default)]\nstruct Ticks { born: u32, count: u32 }\n\
         impl AudioNode for Ticks {\n    \
         fn prepare(&mut self, _rate: f64) {}\n    \
         fn process(&mut self, b: &mut Block<'_>) {\n        \
         b.outs[0].chan_mut(0).fill(self.born as f32);\n        \
         self.count += 1;\n    \
         }\n    \
         fn save(&self) -> Vec<u8> { self.count.to_le_bytes().to_vec() }\n    \
         fn load(&mut self, bytes: &[u8]) {\n        \
         if let Ok(b) = bytes.try_into() { self.count = u32::from_le_bytes(b); self.born = self.count; }\n    \
         }\n}\n\
         goofi_sdk::audio::export!(Ticks, MANIFEST);\n",
    )
    .unwrap();
    assert_eq!(g.call("library refresh", j!({}))["added"], j!(["audio:Ticks"]));
    let ticks = g.add_ready("Ticks");
    // Any frame after a tenth says it. NOT the first sample of a running count: a control tick
    // landing mid-drive splits the tenth into two frames, and the one-deep probe keeps the LAST.
    // Driven once the node is on the audio thread again: a restart or a load births it anew.
    let born_at = |g: &Goofi, uid: Uid, what: &str| -> f32 {
        g.ready(uid);
        let probe = g.probe(uid, "out");
        drive(g, TENTH);
        g.until(what, |_| probe.latest().and_then(|d| f32s(&d).first().copied()))
    };
    let blocks = (TENTH / goofi_sdk::audio::BLOCK) as f32;
    drive(&g, 2 * TENTH);
    g.call("node restart", j!({ "node": hex(ticks) }));
    assert_eq!(born_at(&g, ticks, "the count after a restart"), 2.0 * blocks);

    // Saved at three tenths, driven on to five, then loaded OVER itself: the outgoing node's
    // count must retire into the mount being replaced, not over the archive's.
    let keep = tempfile::tempdir().unwrap();
    let target = keep.path().join("state.gfi");
    g.call("session save", j!({ "path": target.to_string_lossy() }));
    drive(&g, 2 * TENTH);
    g.call("session load", j!({ "path": target.to_string_lossy() }));
    assert_eq!(born_at(&g, ticks, "the count after a load"), 3.0 * blocks);

    g.call("node remove", j!({ "node": hex(ticks) }));
    g.call("undo", j!({}));
    assert_eq!(born_at(&g, ticks, "the count after an undo"), 4.0 * blocks);

    // The browser's download packs what a save packs: the live count at five tenths.
    let web = tokio::runtime::Runtime::new().unwrap();
    let addr = goofi_tests::host(&web.block_on(g.serve())).to_string();
    let (status, _, packed) = web.block_on(goofi_tests::http(&addr, "GET", "/patch.gfi", "", b""));
    assert_eq!(status, 200);
    std::fs::write(&target, packed).unwrap();
    g.call("session load", j!({ "path": target.to_string_lossy() }));
    assert_eq!(born_at(&g, ticks, "the count after a downloaded patch is loaded"), 5.0 * blocks);

    // Step: a `.vst3` bundle in the workspace is a node, scanned in a child process: its buses
    // are ports, its parameters and its event input are params, and it sounds.
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join("vst3");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    // A target of its own, kept between runs: not the one the suite was built into.
    let nested = goofi_tests::scratch("vst3").with_file_name("cargo-target");
    let built = |features: &str| -> PathBuf {
        let mut cmd = std::process::Command::new(&cargo);
        cmd.arg("build").arg("--manifest-path").arg(fixture.join("Cargo.toml")).env("CARGO_TARGET_DIR", &nested);
        if !features.is_empty() {
            cmd.arg("--features").arg(features);
        }
        let out = cmd.output().expect("cargo runs");
        assert!(out.status.success(), "the fixture plugin builds: {}", String::from_utf8_lossy(&out.stderr));
        let (prefix, suffix) = (std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
        nested.join("debug").join(format!("{prefix}goofi_vst3_fixture{suffix}"))
    };
    // The load above swapped the mount, so the live workspace is asked for again.
    let dir = g.state.mount().join("nodes_audio");
    let bundled = |name: &str, artifact: PathBuf| {
        let arch = std::env::consts::ARCH;
        let (folder, file) = if cfg!(target_os = "macos") {
            ("MacOS".to_string(), name.to_string())
        } else if cfg!(windows) {
            (format!("{arch}-win"), format!("{name}.vst3"))
        } else {
            (format!("{arch}-linux"), format!("{name}.so"))
        };
        let into = dir.join(format!("{name}.vst3")).join("Contents").join(folder);
        std::fs::create_dir_all(&into).unwrap();
        let binary = into.join(file);
        std::fs::copy(&artifact, &binary).unwrap();
        binary
    };
    bundled("GoofiFixture", built(""));
    // Two audio classes in the one bundle: an effect, and a synth whose subcategories say so.
    assert_eq!(g.call("library refresh", j!({}))["added"], j!(["audio:GoofiFixture", "audio:GoofiSynth"]));
    let plug = g.add("GoofiFixture");
    let params = g.doc()["nodes"][hex(plug)]["params"].clone();
    for (group, name) in [("voice", "gate"), ("voice", "pitch"), ("voice", "velocity"), ("plugin", "gain")] {
        assert!(!params[group][name].is_null(), "the derived manifest carries {group}/{name}: {params}");
    }
    let src = g.add("Osc");
    g.link(src, "out", plug, "input");
    heard(&g, plug, "the oscillator through the plugin at unit gain", |x| (peak(x) - 1.0).abs() < 0.02 && near(per_tenth(x), 88));
}

/// A param that moves is heard as a glide across the block, never as a step at its edge: the
/// edge is a click. A level through `SignalIn` under a gain shows the move whole.
#[test]
fn a_moving_param_glides_across_the_block() {
    let g = Goofi::new();
    g.graph().set_evaluator(Arc::new(FirstVar::default()));
    let level = g.add("_TestConst");
    g.set_param(level, "constant", "value", 1.0);
    let dc = g.add("audio:SignalIn");
    let fader = g.add("Gain");
    let out = g.add("AudioOut");
    g.link(level, "out", dc, "input");
    g.link(dc, "out", fader, "input");
    g.link(fader, "out", out, "input");
    g.until("the level to enter", |g| {
        let (x, _) = drive(g, TENTH);
        x.iter().all(|v| (v - 1.0).abs() < 1e-3).then_some(())
    });
    // The steepest slope a glide of three quarters allows: the whole move across one block. Read
    // across the tenths' seams too, where a step that landed on a drive's first block would hide.
    let slope = 0.75 / goofi_sdk::audio::BLOCK as f32 + 1e-4;
    let mut tail = 1.0f32;
    let mut steepest = |x: &[f32]| {
        let s = std::iter::once(tail).chain(x.iter().copied()).collect::<Vec<f32>>();
        tail = x[x.len() - 1];
        s.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0f32, f32::max)
    };

    // Step: a constant edit.
    for (what, target) in [("a quarter", 0.25f32), ("and back", 1.0)] {
        g.set_param(fader, "gain", "gain", target as f64);
        goofi_tests::applied(&g);
        let (x, _) = drive(&g, TENTH);
        assert!((x[x.len() - 1] - target).abs() < 1e-3, "{what}: the move lands within the tenth: {}", x[x.len() - 1]);
        let jump = steepest(&x);
        assert!(jump <= slope, "{what}: no sample jumps: {jump} per sample");
    }

    // Step: a computed value takes the same glide.
    let knob = g.add("_TestConst");
    let knob_name = g.doc()["nodes"][hex(knob)]["name"].as_str().unwrap().to_string();
    g.set_param(knob, "constant", "value", 1.0);
    g.call("node param edit", j!({ "node": hex(fader), "param": "gain/gain", "expression": format!("nd('{knob_name}')") }));
    goofi_tests::applied(&g);
    assert_eq!(g.error(fader), None, "the knob binds");
    g.set_param(knob, "constant", "value", 0.25);
    let mut jump = 0f32;
    g.until("the computed move to be heard", |g| {
        goofi_tests::applied(g);
        let (x, _) = drive(g, TENTH);
        jump = jump.max(steepest(&x));
        ((x[x.len() - 1] - 0.25).abs() < 1e-3).then_some(())
    });
    assert!(jump <= slope, "a computed value: no sample jumps: {jump} per sample");
}

/// One channel of the interleaved device buffer `drive` hands back.
fn lane(x: &[f32], c: usize, channels: u16) -> Vec<f32> {
    x.iter().skip(c).step_by(channels as usize).copied().collect()
}

/// Drive tenths until the device buffer is `channels` wide, and hand that tenth back. The WIDTH is
/// what a channel selection moves, so it is what says the param has landed — peak alone would hand
/// back the tenth before it, which still sounds exactly as it did.
fn wide(g: &Goofi, what: &str, channels: u16) -> Vec<f32> {
    g.until(what, |g| {
        let (x, c) = drive(g, TENTH);
        (c == channels).then_some(x)
    })
}

/// Values outrun a clock that renders no block, and the last is a variable's: nothing sends it
/// again. It is what plays once a block is rendered.
#[test]
fn the_newest_value_outlives_a_clock_that_stood() {
    let g = Goofi::new();
    g.call("variable entry add", j!({ "name": "desk.level", "value": 0.0 }));
    let level = g.add("audio:Variable");
    g.set_param(level, "variable", "group", "desk");
    g.set_param(level, "variable", "element", "level");
    let settled = |g: &Goofi, want: f32| heard(g, level, "the variable's value", |x| (x[x.len() - 1] - want).abs() < 1e-3);
    settled(&g, 0.0);
    for i in 1..=100 {
        g.call("variable entry edit", j!({ "name": "desk.level", "value": f64::from(i) / 200.0 }));
        goofi_tests::applied(&g);
    }
    settled(&g, 0.5);

    // What waits goes with its producer: a source wired after it, which has sent nothing yet, is
    // silent when the clock runs again.
    let (loud, quiet, play) = (g.add_ready("_TestConst"), g.add_ready("signal:NullArray"), g.add("audio:SignalIn"));
    g.set_param(loud, "constant", "value", 1.0);
    g.link(loud, "out", play, "input");
    heard(&g, play, "the first producer", |x| peak(x) > 0.0);
    for i in 1..=100 {
        g.set_param(loud, "constant", "value", 1.0 + f64::from(i));
        goofi_tests::applied(&g);
    }
    g.call("link remove", j!({ "from": ep(hex(loud), "out"), "to": ep(hex(play), "input") }));
    heard(&g, play, "silence with no producer", |x| peak(x) == 0.0);
    g.link(quiet, "out", play, "input");
    let probe = g.probe(play, "out");
    g.until("a block of the silent producer", |g| {
        drive(g, TENTH);
        probe.latest()
    });
    assert_eq!(peak(&f32s(&probe.latest().expect("a block"))), 0.0, "nothing of the first producer is left");
}

/// A texture is samples in scan order: each colour a channel, a texel a sample, the padding of a
/// row none of it.
#[test]
fn a_picture_plays_texel_by_texel() {
    let g = Goofi::new();
    goofi_tests::install_all(&g, "signal", &[("TextureHost.rs", include_str!("fixtures/texture_host.rs"))]);
    let (picture, played) = (g.add_ready("signal:TextureHost"), g.add("audio:GraphicsIn"));
    g.set_param(played, "graphics", "channels", "all");
    g.set_param(played, "graphics", "mode", "direct");
    g.link(picture, "out", played, "input");
    let probe = g.probe(played, "out");
    // Red, green, blue and white, which loop.
    let lanes = [[1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]];
    g.until("the picture's texels", |g| {
        drive(g, TENTH);
        let d = probe.latest().filter(|d| shape(d)[0] == 3)?;
        let (x, n) = (f32s(&d), shape(&d)[1]);
        (0..4).any(|at| (0..3).all(|c| (0..n).all(|i| (x[c * n + i] - lanes[c][(i + at) % 4]).abs() < 1e-3))).then_some(())
    });
}
