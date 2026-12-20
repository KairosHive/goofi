//! Node speed probe (not a test): what shipped Rust nodes cost in the real engines, for an A/B
//! of two builds of goofi on one machine. Each row is one node type:
//! - audio: the audio engine's own time of one instance for one 64-frame block (`session status`,
//!   the mean over the blocks rendered on the external clock);
//! - signal: the signal engine's own stamps of each output frame (`procend - procstart`), the
//!   median over the frames seen.
//!
//! The control rows are nodes of the private library, scanned at boot, so they run in this
//! process as the shipped ones do: `SpinA` and `SpinB` (and `ToneA`, `ToneB` for audio) do the
//! same chain of work, the B node 5 % more of it, so their ratio shows what the probe resolves.
//! The last rows: the time from a node file written to its first output, for a signal node (built,
//! then run in its hosted child) and an audio node (built, then placed in this process).
//!   GOOFI_HOME=<empty dir> cargo run -p goofi-tests --example node_speed --release
use std::time::{Duration, Instant};

use goofi_tests::{drive, hex, j, percentile, Goofi};

const BLOCK: usize = 64;

/// A signal node that runs a chain of `steps` dependent multiply-adds on each value of its input.
fn spin_signal(name: &str, steps: u32) -> String {
    format!(
        "use goofi_core::{{Data, SlotType}};\n\
         use goofi_sdk::signal::{{Inputs, Manifest, Node, NodeCtx, NodeResult, OutputDecl, Outputs, Params, SlotDecl}};\n\
         #[derive(Default)]\nstruct {name};\n\
         impl Node for {name} {{\n    \
         fn process(&mut self, i: &Inputs<'_>, o: &mut Outputs<'_>, _c: &mut NodeCtx, _p: &Params<'_>) -> NodeResult {{\n        \
         let d = i.get(\"input\").ok_or(\"`input` is required\")?;\n        \
         let a = d.as_array()?;\n        \
         let mut buf = Vec::with_capacity(a.as_bytes().len());\n        \
         for v in a.values() {{ let mut y = v; for _ in 0..{steps} {{ y = y * 0.999_9 + 0.000_1; }} buf.extend_from_slice(&y.to_le_bytes()); }}\n        \
         o.set(\"out\", Data::array_f32(a.shape().to_vec(), buf, d.meta().clone())?);\n        \
         Ok(())\n    }}\n}}\n\
         static INPUTS: &[SlotDecl] = &[SlotDecl {{ name: \"input\", kind: SlotType::Array, trigger_process: true, multi: false, required: true }}];\n\
         static OUTPUTS: &[OutputDecl] = &[OutputDecl {{ name: \"out\", kind: SlotType::Array }}];\n\
         static MANIFEST: Manifest = Manifest {{ tags: &[], doc: \"runs {steps} steps on each value\", inputs: INPUTS, outputs: OUTPUTS, params: &[], producer: false }};\n\
         goofi_sdk::signal::export!({name}, MANIFEST);\n"
    )
}

/// An audio node that runs the same chain on each sample of its input.
fn spin_audio(name: &str, steps: u32) -> String {
    format!(
        "use goofi_sdk::audio::goofi_core::SlotType;\n\
         use goofi_sdk::audio::{{AudioNode, Block, Manifest, OutputDecl, SlotDecl, BLOCK}};\n\
         #[derive(Default)]\nstruct {name};\n\
         impl AudioNode for {name} {{\n    \
         fn process(&mut self, b: &mut Block<'_>) {{\n        \
         let mut x = [0.0f32; BLOCK];\n        \
         x.copy_from_slice(&b.ins[0].chan(0)[..BLOCK]);\n        \
         let out = b.outs[0].chan_mut(0);\n        \
         for i in 0..BLOCK {{ let mut y = x[i]; for _ in 0..{steps} {{ y = y * 0.999_9 + 0.000_1; }} out[i] = y; }}\n    \
         }}\n}}\n\
         static INS: &[SlotDecl] = &[SlotDecl {{ name: \"input\", kind: SlotType::Audio, trigger_process: false, multi: true, required: false }}];\n\
         static OUTS: &[OutputDecl] = &[OutputDecl {{ name: \"out\", kind: SlotType::Audio }}];\n\
         static MANIFEST: Manifest = Manifest {{ tags: &[], doc: \"runs {steps} steps on each sample\", inputs: INS, outputs: OUTS, params: &[] }};\n\
         goofi_sdk::audio::export!({name}, MANIFEST);\n"
    )
}

/// Whether the audio node `uid` has run a block, by the engine's own count.
fn ran(g: &Goofi, uid: goofi_tests::Uid) -> bool {
    let status = g.call("session status", j!({}));
    let nodes = status["audio"]["nodes"].as_array().cloned().unwrap_or_default();
    nodes.iter().any(|n| n["uid"] == hex(uid) && n["blocks"].as_u64().is_some_and(|b| b > 0))
}

fn main() {
    assert!(std::env::var_os("GOOFI_HOME").is_some(), "GOOFI_HOME names an empty directory for this run");
    let custom = goofi_supervisor::layout::custom_nodes();
    std::fs::create_dir_all(&custom).unwrap();
    std::fs::write(custom.join("SpinA.rs"), spin_signal("SpinA", 200)).unwrap();
    std::fs::write(custom.join("SpinB.rs"), spin_signal("SpinB", 210)).unwrap();
    std::fs::write(custom.join("ToneA.rs"), spin_audio("ToneA", 200)).unwrap();
    std::fs::write(custom.join("ToneB.rs"), spin_audio("ToneB", 210)).unwrap();
    let g = Goofi::new();

    // Audio: each node type on its own wire from one oscillator into one output.
    let out = g.add("AudioOut");
    let osc = g.add("Osc");
    for ty in ["audio:Gain", "audio:Reverb", "audio:BandFilter", "audio:Filter", "audio:Delay", "audio:Limiter", "audio:FreqShift", "audio:ToneA", "audio:ToneB"] {
        let n = g.add(ty);
        g.link(osc, "out", n, "input");
        g.link(n, "out", out, "input");
    }
    drive(&g, BLOCK * 200);
    for _ in 0..4000 {
        drive(&g, BLOCK);
    }
    let status = g.call("session status", j!({}));
    for node in status["audio"]["nodes"].as_array().into_iter().flatten() {
        println!("[speed] audio {} mean_us {:.3} blocks {}", node["type_name"].as_str().unwrap_or("?"), node["mean_us"].as_f64().unwrap_or(0.0), node["blocks"]);
    }

    // Signal: one noise source of 32 channels in blocks, each node type fed by it.
    let noise = g.add("signal:Noise");
    g.set_param(noise, "output", "mode", "block");
    g.set_param(noise, "output", "sfreq", 10000.0);
    g.set_param(noise, "output", "channels", 32.0);
    g.set_param(noise, "common", "max_frequency", 20.0);
    let mut probes = Vec::new();
    for ty in ["signal:Math", "signal:Filter", "signal:Fft", "signal:Psd", "signal:SpinA", "signal:SpinB"] {
        let n = g.add(ty);
        g.link(noise, "out", n, "input");
        probes.push((ty, g.probe(n, "out"), Vec::<f64>::new(), None::<f64>));
    }
    let until = Instant::now() + Duration::from_secs(20);
    while Instant::now() < until {
        for (_, probe, took, last) in probes.iter_mut() {
            let Some(d) = probe.latest() else { continue };
            let (Some(start), Some(end)) = (d.meta().procstart(), d.meta().procend()) else { continue };
            if *last != Some(start) {
                *last = Some(start);
                took.push((end - start) * 1e6);
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    for (ty, _, took, _) in &probes {
        let median = if took.is_empty() { f64::NAN } else { percentile(took, 0.5) };
        println!("[speed] signal {ty} median_us {median:.3} frames {}", took.len());
    }

    // An edit to the first output: a signal node and an audio node written after boot. Each file
    // ends with a line new for this run, so no earlier run's build answers it.
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let mount = g.state.mount();
    std::fs::create_dir_all(mount.join("nodes_signal")).unwrap();
    std::fs::create_dir_all(mount.join("nodes_audio")).unwrap();
    let t = Instant::now();
    std::fs::write(mount.join("nodes_signal").join("Fresh.rs"), format!("{}// run {nonce}\n", spin_signal("Fresh", 7))).unwrap();
    g.call("library refresh", j!({}));
    let fresh = g.add("signal:Fresh");
    g.link(noise, "out", fresh, "input");
    let probe = g.probe(fresh, "out");
    g.until("the fresh signal node to emit", |_| probe.latest());
    println!("[speed] edit signal first_frame_ms {:.1}", t.elapsed().as_secs_f64() * 1e3);
    let t = Instant::now();
    std::fs::write(mount.join("nodes_audio").join("Loud.rs"), format!("{}// run {nonce}\n", spin_audio("Loud", 7))).unwrap();
    g.call("library refresh", j!({}));
    let loud = g.add("audio:Loud");
    g.link(osc, "out", loud, "input");
    g.link(loud, "out", out, "input");
    g.until("the fresh audio node to run a block", |g| {
        drive(g, BLOCK);
        ran(g, loud).then_some(())
    });
    println!("[speed] edit audio first_block_ms {:.1}", t.elapsed().as_secs_f64() * 1e3);
}
