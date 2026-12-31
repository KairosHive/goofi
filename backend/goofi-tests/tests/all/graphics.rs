//! The graphics engine under the external clock: one session, every action through the op
//! vocabulary, every probe a subscriber on the derived name of a texture slot — the door `/data`
//! opens — and every frame a readback the GPU actually made.

use std::sync::Arc;

use goofi_tests::{ep, hex, install, install_all, j, render, shape, Goofi, Uid, Viewer};

const NO_GPU: &str = "no graphics engine here. The suite needs a GPU adapter: install a Vulkan \
                      driver, or Mesa's lavapipe (`mesa-vulkan-drivers`)";

/// Tick once a look until `f` answers, and hand back what it answered.
fn ticked<T>(g: &Goofi, what: &str, mut f: impl FnMut(&Goofi) -> Option<T>) -> T {
    g.until(what, |g| {
        render(g, 1);
        f(g)
    })
}

/// Tick until the probe on `uid`'s output holds a frame `want` accepts, and hand it back.
fn drawn(g: &Goofi, uid: Uid, what: &str, want: impl Fn(&goofi_core::Data) -> bool) -> goofi_core::Data {
    let probe = g.probe(uid, "out");
    ticked(g, what, |_| probe.latest().filter(&want))
}

/// Set a graphics node's picture size.
fn size(g: &Goofi, node: Uid, width: u32, height: u32) {
    g.set_param(node, "common", "width", width);
    g.set_param(node, "common", "height", height);
}

/// The texel at `(row, col)`: four floats, row 0 the top, read in place (a 1024² frame is 16 MB).
fn px(d: &goofi_core::Data, row: usize, col: usize) -> [f32; 4] {
    let s = shape(d);
    let goofi_core::Value::Array(a) = d.value() else { panic!("not an array: {d:?}") };
    let at = (row * s[1] + col) * 16;
    let bytes = &a.as_bytes()[at..at + 16];
    std::array::from_fn(|i| f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().expect("four bytes")))
}

fn close(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3)
}

const BROKEN: &str = "/* goofi\n{ \"doc\": \"does not compile\" }\n*/\nfn shade(uv: vec2f) -> vec4f { return nothing(uv); }\n";

const COUNT: &str = "/* goofi\n{ \"doc\": \"counts a tenth a tick in a buffer of its own\", \"state\": [\"acc\"] }\n*/\nfn at(uv: vec2f) -> vec2i { return vec2i(floor(uv * resolution)); }\nfn next_acc(uv: vec2f) -> vec4f {\n    if frame == 0u { return vec4f(0.1, 0.75, 0.0, 1.0); }\n    let held = textureLoad(acc, at(uv), 0);\n    return vec4f(held.r + 0.1, held.g, 0.0, 1.0);\n}\nfn shade(uv: vec2f) -> vec4f { return vec4f(textureLoad(acc, at(uv), 0).rgb, 1.0); }\n";

/// How far apart two pictures are in red, beside the red of each.
const APART: &str = "/* goofi\n{ \"doc\": \"two pictures side by side\", \"inputs\": [{\"name\": \"a\", \"kind\": \"TEXTURE\"}, {\"name\": \"b\", \"kind\": \"TEXTURE\"}] }\n*/\nfn shade(uv: vec2f) -> vec4f { let x = textureSample(a, samp, uv); let y = textureSample(b, samp, uv); return vec4f(abs(x.r - y.r), x.r, y.r, 1.0); }\n";

/// A picture, beside an array it does not read.
const TORN: &str = "/* goofi\n{ \"doc\": \"a picture beside an array\", \"inputs\": [{\"name\": \"a\", \"kind\": \"TEXTURE\"}, {\"name\": \"b\", \"kind\": \"ARRAY\"}] }\n*/\nfn shade(uv: vec2f) -> vec4f { return textureSample(a, samp, uv); }\n";

const HALF: &str = "/* goofi\n{ \"doc\": \"half of the input\", \"inputs\": [{\"name\": \"input\", \"kind\": \"TEXTURE\"}] }\n*/\nfn shade(uv: vec2f) -> vec4f { let c = textureSample(input, samp, uv); return vec4f(c.rgb * 0.5, c.a); }\n";

const QUARTER: &str = "/* goofi\n{ \"doc\": \"a quarter of the input\", \"inputs\": [{\"name\": \"input\", \"kind\": \"TEXTURE\"}] }\n*/\nfn shade(uv: vec2f) -> vec4f { let c = textureSample(input, samp, uv); return vec4f(c.rgb * 0.25, c.a); }\n";

#[test]
fn shaders_render_on_the_gpu() {
    let g = Goofi::new();

    // Step: the engine registered, and its library is in the ONE palette beside the others.
    let types = g.call("library list", j!({ "full": true }));
    let names: Vec<&str> = types["types"].as_array().unwrap().iter().filter_map(|r| r["type"].as_str()).collect();
    assert!(names.contains(&"graphics:Constant"), "{NO_GPU}\n{names:?}");
    let row = types["types"].as_array().unwrap().iter().find(|r| r["type"] == "graphics:Constant").unwrap();
    assert_eq!(row["output_slots"]["out"], "TEXTURE", "{row}");
    let got = g.call("library get", j!({ "type": "graphics:Constant" }));
    assert_eq!((&got["tier"], &got["language"]), (&j!("shader"), &j!("wgsl")), "{got}");
    let status = g.call("session status", j!({}))["graphics"].clone();
    assert_eq!(status["clock"], "external", "{status}");
    assert!(status["adapter"].as_str().is_some_and(|a| !a.is_empty()), "{status}");

    // Step: a Constant reads back the colour it was given, at the generator's own size.
    let c = g.add_ready("graphics:Constant");
    g.set_param(c, "constant", "colour", j!([0.25, 0.5, 1.0, 1.0]));
    let frame = drawn(&g, c, "the constant's colour", |d| close(px(d, 0, 0), [0.25, 0.5, 1.0, 1.0]));
    assert_eq!(shape(&frame), vec![1024, 1024, 4], "a node with nothing behind it is 1024 square");
    assert!(close(px(&frame, 511, 511), [0.25, 0.5, 1.0, 1.0]), "the same colour to the far corner");

    // Step: the universal `common` group resizes it, and what is wired behind FOLLOWS the size.
    size(&g, c, 64, 32);
    let frame = drawn(&g, c, "the resized frame", |d| shape(d) == vec![32, 64, 4]);
    assert!(close(px(&frame, 31, 63), [0.25, 0.5, 1.0, 1.0]));

    let level = g.add_ready("graphics:Level");
    g.link(c, "out", level, "input");
    let frame = drawn(&g, level, "the level follows its input's size", |d| shape(d) == vec![32, 64, 4]);
    assert!(close(px(&frame, 0, 0), [0.25, 0.5, 1.0, 1.0]), "gain 1 is a copy");

    // Step: a chain — the format is HDR, so doubling a value past 1 keeps what it made.
    g.set_param(level, "level", "gain", 2.0);
    drawn(&g, level, "the doubled frame", |d| close(px(d, 5, 5), [0.5, 1.0, 2.0, 1.0]));
    g.set_param(level, "level", "gain", 1.0);

    // Step: an unwired texture input is transparent black — present, never an error.
    g.call("link remove", j!({ "from": ep(hex(c), "out"), "to": ep(hex(level), "input") }));
    let frame = drawn(&g, level, "the unwired level", |d| close(px(d, 0, 0), [0.0, 0.0, 0.0, 0.0]));
    assert_eq!(shape(&frame), vec![1024, 1024, 4], "with nothing to follow, it is a generator's size");
    assert!(g.error(level).is_none(), "an unwired input is not a fault");
    // …and wired straight back: unwired it is a 1024-square generator, which every later step
    // would then redraw and read back on every poll of its own.
    g.link(c, "out", level, "input");

    // Step: a signal frame uploads — the fixture's gradient, sampled back texel for texel and the
    // right way up. The one place the two row orders could disagree.
    let img = g.add_ready("_TestImage");
    let up = g.add_ready("graphics:SignalIn");
    // Its size is the patch's default, seeded below once an evaluator is present; here, by hand.
    size(&g, up, 4, 4);
    g.link(img, "out", up, "input");
    // Waited to the upload itself: the resize can draw before the signal frame lands, and that
    // frame is the right size and empty.
    let frame = drawn(&g, up, "the uploaded image", |d| shape(d) == vec![4, 4, 4] && px(d, 0, 0) != [0.0; 4]);
    assert!(close(px(&frame, 0, 0), [0.0, 1.0, 0.5, 1.0]), "row 0 is the top: {:?}", px(&frame, 0, 0));
    assert!(close(px(&frame, 3, 3), [1.0, 0.0, 0.5, 1.0]), "and row 3 the bottom: {:?}", px(&frame, 3, 3));

    // Step: a frame that is no picture is the node's fault, until its wire goes or one crosses again.
    let deep = g.add_ready("signal:Constant");
    g.set_param(deep, "constant", "shape", "2,2,2,2");
    g.link(deep, "out", up, "input");
    let why = g.until("the frame that is no picture to be named", |g| g.error(up));
    assert!(why.contains("[2, 2, 2, 2]"), "the fault names the shape: {why}");
    g.call("link remove", j!({ "from": ep(hex(deep), "out"), "to": ep(hex(up), "input") }));
    g.until("the fault to end with its wire", |g| g.error(up).is_none().then_some(()));
    g.link(deep, "out", up, "input");
    g.until("the frame that is no picture to be named again", |g| g.error(up));
    let mute = g.add("_TestRequired");
    g.link(mute, "out", up, "input");
    g.until("the fault to end with a wire that moved to no frame", |g| g.error(up).is_none().then_some(()));
    g.link(deep, "out", up, "input");
    g.until("the frame that is no picture to be named a third time", |g| g.error(up));
    g.link(img, "out", up, "input");
    g.until("the fault to end at a frame that crosses", |g| g.error(up).is_none().then_some(()));

    // Step: a bare read moves a param at control rate, the one door every modulation uses.
    let knob = g.add_ready("_TestScalar");
    g.set_param(knob, "control", "value", 0.5);
    let knob_name = g.name(&hex(knob));
    g.call("node param edit", j!({ "node": hex(level), "param": "level/gain",
                                  "expression": format!("nd('{knob_name}')") }));
    drawn(&g, level, "half gain by reference", |d| close(px(d, 0, 0), [0.125, 0.25, 0.5, 1.0]));
    g.set_param(knob, "control", "value", 2.0);
    drawn(&g, level, "double gain by reference", |d| close(px(d, 0, 0), [0.5, 1.0, 2.0, 1.0]));
    g.call("node param edit", j!({ "node": hex(level), "param": "level/gain", "mode": "constant" }));

    // Step: a loop closes through Feedback and accumulates a tenth a tick; one without it faults.
    let fb = g.add_ready("graphics:Feedback");
    // Sized down: what a loop does is the same at any size, and the default is read back whole on
    // every poll of it.
    size(&g, fb, 64, 64);
    let acc = g.add_ready("graphics:Level");
    g.set_param(acc, "level", "offset", 0.1);
    g.link(fb, "out", acc, "input");
    g.link(acc, "out", fb, "input");
    let first = drawn(&g, acc, "the first tick", |d| px(d, 0, 0)[0] > 0.05);
    let after = drawn(&g, acc, "five ticks on", |d| px(d, 0, 0)[0] > px(&first, 0, 0)[0] + 0.4);
    assert!(px(&after, 0, 0)[0] < 10.0, "a tenth a tick, not a runaway: {:?}", px(&after, 0, 0));
    assert!(g.error(fb).is_none() && g.error(acc).is_none(), "a loop through Feedback is not a fault");
    // A loop with no feedback node in it faults and does not render; the rest of the patch does.
    let (one, two) = (g.add_ready("graphics:Level"), g.add_ready("graphics:Level"));
    g.link(one, "out", two, "input");
    g.link(two, "out", one, "input");
    ticked(&g, "a loop with no feedback node faults", |g| g.error(one).filter(|e| e.contains("feedback")));
    g.call("node remove", j!({ "node": hex(one) }));
    g.call("node remove", j!({ "node": hex(two) }));

    // Step: a `.wgsl` that does not compile is a greyed type carrying naga's own line number.
    let dir = g.state.mount().join("nodes_graphics");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Broken.wgsl"), BROKEN).unwrap();
    g.call("library refresh", j!({}));
    let greyed = g.row("graphics:Broken");
    assert_eq!(greyed["available"], false, "{greyed}");
    let why = greyed["doc"].as_str().unwrap_or_default();
    assert!(why.contains(":4:"), "the file's OWN line 4, not the prelude's: {why}");
    assert!(g.refuse("node add", j!({ "type": "graphics:Broken" })).contains("unavailable"));

    // Step: a workspace node is authored, loaded, and reloaded through the one refresh door.
    std::fs::write(dir.join("Half.wgsl"), HALF).unwrap();
    assert_eq!(g.call("library refresh", j!({}))["added"], j!(["graphics:Half"]));
    let half = g.add_ready("graphics:Half");
    g.link(c, "out", half, "input");
    drawn(&g, half, "half of the constant", |d| close(px(d, 0, 0), [0.125, 0.25, 0.5, 1.0]));
    std::fs::write(dir.join("Half.wgsl"), QUARTER).unwrap();
    assert_eq!(g.call("library refresh", j!({}))["changed"], j!(["graphics:Half"]));
    drawn(&g, half, "a quarter, after the reload", |d| close(px(d, 0, 0), [0.0625, 0.125, 0.25, 1.0]));

    // Step: the file breaks UNDER a running node. The type greys and a restart is refused, but the
    // instance keeps the pipeline it was born with and draws on.
    std::fs::write(dir.join("Half.wgsl"), BROKEN).unwrap();
    g.call("library refresh", j!({}));
    assert!(g.refuse("node restart", j!({ "node": hex(half) })).contains("unavailable"));
    drawn(&g, half, "the last good file runs on", |d| close(px(d, 0, 0), [0.0625, 0.125, 0.25, 1.0]));
    std::fs::write(dir.join("Half.wgsl"), QUARTER).unwrap();
    g.call("library refresh", j!({}));

    // Step: a node wears one fault. The engine's stands over the one its own thread found, and
    // that one shows again when the engine's ends: neither clears the other.
    std::fs::write(dir.join("Torn.wgsl"), TORN).unwrap();
    g.call("library refresh", j!({}));
    let torn = g.add_ready("graphics:Torn");
    g.link(c, "out", torn, "a");
    g.link(deep, "out", torn, "b");
    g.until("the array that is no picture to be named", |g| g.error(torn).filter(|why| why.contains("[2, 2, 2, 2]")));
    g.link(torn, "out", torn, "a");
    g.until("the node wired to itself to say so", |g| g.error(torn).filter(|why| why.contains("its own output")));
    g.link(c, "out", torn, "a");
    let left = g.until("the loop's fault to end", |g| Some(g.error(torn)).filter(|why| !why.as_deref().is_some_and(|why| why.contains("its own output"))));
    assert!(left.as_deref().is_some_and(|why| why.contains("[2, 2, 2, 2]")), "the frame that is no picture is the fault still: {left:?}");
    // The engine's fault keeps its age while the fault under it ends, and that end is kept too.
    g.link(torn, "out", torn, "a");
    g.until("the node wired to itself to say so again", |g| g.error(torn).filter(|why| why.contains("its own output")));
    let named = std::time::Instant::now();
    g.link(img, "out", torn, "b");
    let stands = |g: &Goofi| {
        let since = named.elapsed();
        g.graph().error_age(torn).is_some_and(|age| age >= since)
    };
    assert!(g.stays(stands), "a fault that ends under the engine's does not start its age again");
    g.link(c, "out", torn, "a");
    g.until("the node with no fault left", |g| g.error(torn).is_none().then_some(()));

    // Step: a node nobody reads renders nothing, which is what makes an idle patch free.
    let stages = |g: &Goofi| g.call("session status", j!({}))["graphics"]["stages"].as_u64().unwrap();
    // Polled: a probe that a step above dropped lets its demand go a moment later.
    let quiet = |g: &Goofi, what: &str| {
        g.until(what, |g| {
            render(g, 30);
            let a = stages(g);
            render(g, 5);
            (stages(g) == a).then_some(())
        })
    };
    let lonely = g.add_ready("graphics:Constant");
    quiet(&g, "a patch nobody reads to render nothing");
    let probe = g.probe(lonely, "out");
    ticked(&g, "a reader wakes it", |_| probe.latest());

    // Step: the demand stops when the LAST reader goes. A reducer that keeps its subscription
    // alive is a reader as far as the engine can tell, and this node would render for ever.
    drop(probe);
    quiet(&g, "the watched node to go quiet again");

    // Step: a restart is a rebirth through the same trait doors — new generation, new services.
    let generation = g.graph().node_generation(c);
    g.call("node restart", j!({ "node": hex(c) }));
    g.ready(c);
    assert_eq!(g.graph().node_generation(c), generation + 1);
    drawn(&g, c, "the reborn constant", |d| close(px(d, 0, 0), [0.25, 0.5, 1.0, 1.0]));

    // Step: a remove through the one op surface tears the node down and the rest stand.
    g.call("node remove", j!({ "node": hex(lonely) }));
    assert!(!g.nodes().contains(&hex(lonely)));
    drawn(&g, c, "the constant still renders", |d| close(px(d, 0, 0), [0.25, 0.5, 1.0, 1.0]));

    // Step: a node that makes its own frames carries the patch's default size as a live
    // expression, so ONE variable re-sizes every producer at once. The seeding wants an evaluator
    // present; reading a bare variable does not, which is why this one needs no interpreter.
    g.graph().set_evaluator(Arc::new(goofi_tests::FirstVar::default()));
    let gen = g.add_ready("graphics:Noise");
    let bound = g.doc()["nodes"][hex(gen)]["params"]["common"]["width"].clone();
    assert_eq!((&bound["expression"], &bound["mode"]), (&j!("vars.graphics.default_width"), &j!("expression")),
               "the declared binding was seeded live, not flattened to a literal: {bound}");
    drawn(&g, gen, "the patch's default size", |d| shape(d) == vec![1024, 1024, 4]);
    g.call("variable entry edit", j!({ "name": "graphics.default_width", "value": 96 }));
    g.call("variable entry edit", j!({ "name": "graphics.default_height", "value": 48 }));
    drawn(&g, gen, "every producer follows the variable", |d| shape(d) == vec![48, 96, 4]);
}

/// The clock the binary actually runs on: nobody calls `render()`, and the engine draws anyway.
#[test]
fn the_engine_draws_on_its_own_clock() {
    let g = Goofi::timed();
    let mut ev = g.events();
    let c = g.add("graphics:Constant");
    g.ready(c);
    g.set_param(c, "constant", "colour", j!([0.75, 1.0, 1.0, 1.0]));

    // Step: with no reader nothing is drawn and the clock parks at its door: it does not turn.
    let idle = |g: &Goofi| g.call("session status", j!({}))["graphics"].clone();
    g.until("the clock parks", |g| (idle(g)["parked"] == j!(true)).then_some(()));
    let start = idle(&g)["frames"].as_u64().expect("the tick count");
    assert_eq!(idle(&g)["clock"], "internal");
    assert_eq!(idle(&g)["stages"], j!(0), "no reader, no stage");
    // Where a signal node says its rate, this one says how much of the frame period its pass
    // takes. An adapter that keeps no timestamps times nothing, and the node says nothing.
    let timed = idle(&g)["timed"] == j!(true);
    let mut share = |what: &str, want: &dyn Fn(f64) -> bool| {
        if timed {
            g.until(what, |_| ev.next("node_stats")["stats"][hex(c)]["frame_share"].as_f64().filter(|s| want(*s)));
        }
    };
    share("a node that is not drawn takes none of the frame", &|s| s == 0.0);

    // Step: a viewer arrives and the frames it gets were drawn by nobody's hand.
    let probe = g.probe(c, "out");
    let frame = g.until("a frame off the timer", |_| probe.latest());
    assert!(close(px(&frame, 0, 0), [0.75, 1.0, 1.0, 1.0]), "{:?}", px(&frame, 0, 0));
    let ran = idle(&g);
    assert!(ran["frames"].as_u64().is_some_and(|f| f > start), "{ran}");
    assert!(ran["stages"].as_u64().is_some_and(|s| s > 0), "{ran}");
    share("a drawn node's pass takes some of the frame", &|s| s > 0.0);
    assert_eq!(ran["parked"], j!(false), "a clock with a reader turns");
    drop(probe);
    share("and none again once the viewer left", &|s| s == 0.0);
    g.until("and the clock parks again", |g| (idle(g)["parked"] == j!(true)).then_some(()));
}

/// A viewer asks for the box it can draw, and the ENGINE renders that: a 4K frame is never read
/// off the GPU only to be averaged down on a CPU. The oracle is a probe on the node's OWN service.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_viewer_sizes_the_readback_and_the_full_frame_is_still_reachable() {
    let g = Goofi::timed();
    let base = g.serve().await;
    let big = g.add_ready("graphics:Gradient");
    size(&g, big, 1024, 512);

    // Upstream of the reducer: what the ENGINE published, before anything on a CPU shrank it.
    let engine = g.probe(big, "out");
    let made = |want: Vec<usize>| {
        g.until(&format!("the engine to publish {want:?}"), |_| engine.latest().filter(|d| shape(d) == want))
    };
    made(vec![512, 1024, 4]);

    // Step: a viewer declares the box it can draw, and the ENGINE starts rendering that — with the
    // aspect kept, so 1024x512 into 128x128 is 128x64 rather than a squashed square.
    let mut viewer = Viewer::open(&base, &hex(big), "out").await;
    viewer
        .view(j!([{ "dtype": "array", "ndim": [["ge", 2], ["le", 3]],
                    "reduce": [{ "dim": 0, "max": 128 }, { "dim": 1, "max": 128 }], "aspect": true }]))
        .await;
    let small = made(vec![64, 128, 4]);
    let reduced = small.meta().reduced().cloned().expect("a frame shrunk on the way out says so");
    assert!(format!("{reduced:?}").contains("1024"), "it names the width it came from: {reduced:?}");
    let drawn = viewer.until(|d| shape(d) == vec![64, 128, 4]).await;
    assert_eq!(shape(&drawn), vec![64, 128, 4], "and that is what the viewer draws");
}

/// The same file against `goofi_sdk::graphics` is a graphics node: the tick calls it at its place,
/// as it calls a Python one, and a shader reads its picture as a stage of the plan.
#[test]
fn a_rust_node_runs_on_the_graphics_tick() {
    let g = Goofi::new();
    install_all(&g, "graphics", &[("TextureHost.rs", &include_str!("../fixtures/texture_host.rs").replace("goofi_sdk::signal", "goofi_sdk::graphics"))]);
    let r = g.call("library get", j!({ "type": "graphics:TextureHost" }));
    assert_eq!((&r["provenance"], &r["language"], &r["tier"]), (&j!("patch"), &j!("rust"), &j!("hosted")), "{r}");
    let (node, math) = (g.add_ready("graphics:TextureHost"), g.add_ready("graphics:Math"));
    g.link(node, "out", math, "input");
    drawn(&g, math, "the node's picture through a shader", |d| shape(d) == vec![2, 2, 4] && close(px(d, 0, 0), [1.0, 0.0, 0.0, 1.0]));
}

/// A Python node that derives `goofi.GraphicsNode` is a stage of the plan. The tick calls it at its
/// place and waits, so the picture it makes is of the same tick as the stages around it.
#[test]
fn a_python_node_runs_on_the_graphics_tick() {
    let _python = goofi_tests::require_python();
    let g = Goofi::new();
    install_all(&g, "graphics", &[("texture_tick.py", include_str!("../fixtures/texture_tick.py")), ("Count.wgsl", COUNT), ("Apart.wgsl", APART)]);
    install(&g, "texture_python.py", include_str!("../fixtures/texture_python.py"));
    let row = g.call("library get", j!({"type": "graphics:TextureTick"}));
    assert_eq!(row["tier"], "subprocess", "{row}");
    assert!(row["params"].get("common").is_none(), "its picture is the size the node makes it: {row}");
    let (count, node, apart) = (g.add_ready("graphics:Count"), g.add_ready("graphics:TextureTick"), g.add_ready("graphics:Apart"));
    size(&g, count, 8, 4);
    g.link(count, "out", node, "image");
    g.link(count, "out", apart, "a");
    g.link(node, "out", apart, "b");

    // Step: the count moves at every tick, and the node's picture of it is never a tick behind:
    // a frame of `Apart` holds the count as drawn and as the node passed it on, and they agree.
    let mut last = 0.0;
    for _ in 0..3 {
        let frame = drawn(&g, apart, "a later tick through the node", |d| shape(d) == vec![4, 8, 4] && px(d, 0, 0)[2] > last);
        let [gap, direct, through, _] = px(&frame, 0, 0);
        assert_eq!((gap, through), (0.0, direct), "the node's picture is of the tick that drew its input");
        last = through;
    }

    // Step: a param reaches the node, and its picture is the output a shader reads.
    g.set_param(node, "look", "gain", 0.5);
    drawn(&g, apart, "the gain", |d| {
        let [_, direct, through, _] = px(d, 0, 0);
        (through - direct * 0.5).abs() < 1e-3
    });

    // Step: a picture a signal node made reaches the node as the frame that node sent.
    let (source, fed) = (g.add_ready("signal:TexturePython"), g.add_ready("graphics:TextureTick"));
    g.link(source, "out", fed, "image");
    drawn(&g, fed, "a signal node's picture through the tick node", |d| shape(d) == vec![2, 3, 4] && close(px(d, 0, 0), [0.25, 0.5, 0.75, 0.5]));

    // Step: a node that fails tick after tick is limited, and the tick calls it once a hold. Its
    // error names when each run began; two runs with one between are a hold apart on any machine.
    let _read = g.probe(fed, "out");
    g.set_param(fed, "look", "fail", true);
    ticked(&g, "the failing tick node to be limited", |g| g.limited(fed).then_some(()));
    let mut runs: Vec<u64> = Vec::new();
    ticked(&g, "three more runs of it", |g| {
        let why = g.error(fed)?;
        let at = why.split("fail at ").nth(1)?.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
        runs.extend((runs.last() != Some(&at)).then_some(at));
        (runs.len() > 3).then_some(())
    });
    for run in runs.windows(3) {
        let apart = std::time::Duration::from_nanos(run[2] - run[0]);
        assert!(apart >= goofi_core::node::HOLD, "the tick ran a limited node again after {apart:?}");
    }
    // The first run that succeeds ends the limit and the error together.
    g.set_param(fed, "look", "fail", false);
    ticked(&g, "a run that succeeds to lift the limit", |g| (!g.limited(fed) && g.error(fed).is_none()).then_some(()));

    // Step: a setup that failed and then ran is gone from a node that the engine faults: what the
    // node says is the engine's fault, not the error that ended.
    let born = g.call("node add", j!({ "type": "graphics:TextureTick", "param": [{ "name": "look/unready", "value": true }] }));
    let late = Uid::from_hex(born["uid"].as_str().unwrap()).unwrap();
    ticked(&g, "the setup that failed", |g| g.error(late).filter(|why| why.contains("not ready")));
    g.link(late, "out", late, "image");
    g.set_param(late, "look", "unready", false);
    ticked(&g, "the loop to be what the node says", |g| g.error(late).filter(|why| why.contains("its own output")));
}
