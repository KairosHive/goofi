//! Recording: every engine's frames, on one timeline.

/// A machine with no video encoder, which is what a machine without ffmpeg is. The recorder holds
/// its encoders behind one trait, so this needs no `PATH` and no second door through the product.
struct NoEncoder;

impl NoEncoder {
    const WHY: &'static str = "install the `ffmpeg` package";
}

impl goofi_record::video::Encoders for NoEncoder {
    fn probe(&self) -> Result<(), String> {
        Err(NoEncoder::WHY.into())
    }
    fn extension(&self) -> &'static str {
        "mkv"
    }
    fn open(
        &self,
        _file: &std::path::Path,
        _size: (u32, u32),
        _fps: f64,
        _quality: goofi_core::record::VideoQuality,
    ) -> Result<Box<dyn goofi_record::video::Encoder>, String> {
        Err(NoEncoder::WHY.into())
    }
}

use goofi_tests::j;

/// The manifest of the take in `folder`.
fn manifest_at(folder: impl AsRef<std::path::Path>) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(folder.as_ref().join("manifest.json")).expect("a manifest")).expect("json")
}

/// The sidecar beside `file`: a JSON value a frame.
fn sidecar(file: &std::path::Path) -> Vec<serde_json::Value> {
    let text = std::fs::read_to_string(file.with_extension("jsonl")).expect("the sidecar");
    text.lines().map(|line| serde_json::from_str(line).expect("a json line")).collect()
}

/// Start a take, as `payload` asks, and answer its folder.
fn start(g: &goofi_tests::Goofi, payload: serde_json::Value) -> String {
    g.call("record start", payload)["folder"].as_str().expect("a folder").to_string()
}

/// The sum of `key` over the streams `record status` lists, of the node `uid` alone where one is named.
fn streams_sum(g: &goofi_tests::Goofi, uid: Option<&str>, key: &str) -> u64 {
    let status = g.call("record status", j!({}));
    status["streams"].as_array().into_iter().flatten().filter(|e| uid.is_none_or(|u| e["uid"] == u)).filter_map(|e| e[key].as_u64()).sum()
}

#[test]
fn arming_survives_a_rewire_and_rides_the_document() {
    let g = goofi_tests::Goofi::new();
    let src_uid = g.add("_TestConst");
    // Paced: an uncapped source outruns the recorder's queue.
    g.set_param(src_uid, "common", "max_frequency", 100.0);
    let src = goofi_tests::hex(src_uid);
    let dst = goofi_tests::hex(g.add("_TestSink"));

    g.call("record arm", j!({ "output": goofi_tests::ep(&src, "out") }));
    assert_eq!(g.doc()["nodes"][&src]["record"], j!([{ "slot": "out", "quality": "high" }]), "arming is the node's own record");

    let status = g.call("record status", j!({}));
    assert_eq!(status["running"], j!(false), "arming a slot does not begin a recording");

    g.call("link add", j!({ "from": goofi_tests::ep(&src, "out"), "to": goofi_tests::ep(&dst, "input") }));
    assert_eq!(g.doc()["nodes"][&src]["record"], j!([{ "slot": "out", "quality": "high" }]), "a re-wire cannot disarm a recording");

    g.call("undo", j!({}));
    g.call("undo", j!({}));
    assert!(g.doc()["nodes"][&src]["record"].as_array().is_none_or(|r| r.is_empty()), "arming has an exact inverse");

    g.call("redo", j!({}));
    assert_eq!(g.doc()["nodes"][&src]["record"], j!([{ "slot": "out", "quality": "high" }]), "and the arm comes back");

    let root = tempfile::tempdir().expect("a temp root");
    let folder = start(&g, j!({ "name": "walk", "root": root.path() }));
    let status = g.call("record status", j!({}));
    assert_eq!(status["running"], j!(true));
    assert_eq!(status["folder"], j!(folder));
    assert_eq!(g.refuse("record start", j!({ "root": root.path() })), "record start: a recording already runs");

    // The drain is what makes an armed slot reach the disk: nothing here writes a frame by hand.
    let frames = |g: &goofi_tests::Goofi, uid: &str| streams_sum(g, Some(uid), "frames");
    let src_name = g.name(&src);
    g.until("the armed slot to reach the disk", |g| (frames(g, &src) > 0).then_some(()));

    // Step: a slot armed while the recording ALREADY runs opens a file of its own.
    let late = g.add("_TestConst");
    let late_hex = goofi_tests::hex(late);
    g.ready(late);
    g.call("record arm", j!({ "output": goofi_tests::ep(&late_hex, "out") }));
    g.until("the late arm to reach the disk", |g| (frames(g, &late_hex) > 0).then_some(()));

    // Step: a rebirth is a real discontinuity, so it is a NEW file and the manifest says why.
    let mine = |folder: &str, node: &str| -> Vec<serde_json::Value> {
        manifest_at(folder)["streams"]
            .as_array()
            .expect("streams")
            .iter()
            .filter(|e| e["node"] == j!(node))
            .cloned()
            .collect()
    };
    g.call("node restart", j!({ "node": &src }));
    g.ready(src_uid);
    // The file before the rebirth is written out and closed on its own thread; the manifest
    // lists it open until then.
    g.until("the reborn slot to write a second file", |g| {
        let held = mine(&folder, &src_name);
        (held.len() >= 2 && held[0]["closed_because"].is_string() && frames(g, &src) > 0).then_some(())
    });
    let held = mine(&folder, &src_name);
    assert_eq!(held[0]["closed_because"], j!("reborn"), "the manifest names why the second file began");
    assert_ne!(held[0]["file"], held[1]["file"], "a rebirth never appends to the file before it");
    assert!(held[0]["frames"].as_u64().unwrap_or(0) > 0, "the file before the rebirth holds its frames");

    // Step: a graphics slot records VIDEO. Arming is what puts the stage in demand, and every
    // encoded frame's instant goes in a sidecar, which a dropped frame makes the only timing.
    let shader = g.add("graphics:Constant");
    let shader_hex = goofi_tests::hex(shader);
    g.ready(shader);
    g.set_param(shader, "common", "width", 32);
    g.set_param(shader, "common", "height", 16);
    g.set_param(shader, "constant", "colour", j!([0.5, 1.0, 1.0, 1.0]));
    let shader_name = g.name(&shader_hex);
    let stages = |g: &goofi_tests::Goofi| {
        g.call("session status", j!({}))["graphics"]["stages"].as_u64().expect("a stage count")
    };
    let idle = stages(&g);
    g.call("record arm", j!({ "output": goofi_tests::ep(&shader_hex, "out") }));
    g.until("the armed shader to reach the encoder", |g| {
        goofi_tests::render(g, 1);
        (frames(g, &shader_hex) >= 4).then_some(())
    });
    assert!(stages(&g) > idle, "arming is what puts the stage in demand");

    g.call("record disarm", j!({ "output": goofi_tests::ep(&shader_hex, "out") }));
    // The ENGINE closes what a disarm departed, so the re-arm below is a new file rather than a
    // pair that cancels inside one tick and leaves the old encoder open.
    g.until("the disarmed video to be closed", |g| {
        goofi_tests::render(g, 1);
        mine(&folder, &shader_name).iter().any(|e| e["closed_because"] == j!("disarmed")).then_some(())
    });

    // Step: a machine that cannot encode costs the GRAPHICS stream and nothing else. The stream
    // carries the error in the recording's own status, and the recording carries on.
    g.state.recorder.set_encoders(std::sync::Arc::new(NoEncoder));
    let before = frames(&g, &src);
    g.call("record arm", j!({ "output": goofi_tests::ep(&shader_hex, "out") }));
    let stream_error = |g: &goofi_tests::Goofi, uid: &str| -> Option<String> {
        g.call("record status", j!({}))["streams"].as_array()?.iter().find(|e| e["uid"] == j!(uid))?["error"].as_str().map(str::to_string)
    };
    let said = g.until("the stream to say what it could not record", |g| {
        goofi_tests::render(g, 1);
        stream_error(g, &shader_hex)
    });
    assert!(said.contains(NoEncoder::WHY), "the error names the package to install: {said}");
    assert_eq!(g.call("record status", j!({}))["running"], j!(true), "one stream's failure ends nothing");
    g.until("the signal streams to keep recording through it", |g| (frames(g, &src) > before).then_some(()));
    g.call("record disarm", j!({ "output": goofi_tests::ep(&shader_hex, "out") }));
    g.until("the error to go with the arming that caused it", |g| {
        goofi_tests::render(g, 1);
        stream_error(g, &shader_hex).is_none().then_some(())
    });

    g.state.recorder.set_encoders(std::sync::Arc::new(goofi_record::video::FfmpegEncoders));
    g.call("record stop", j!({}));

    // …and the video the graphics slot left is a file, an instant per encoded frame beside it,
    // and a manifest that says IN WORDS what the encoding cost. Never a bare "lossless".
    let videos = mine(&folder, &shader_name);
    let video = videos.first().expect("the graphics stream is in the one manifest");
    assert_eq!(video["engine"], j!("graphics"), "{video}");
    assert_eq!(video["size"], j!([32, 16]), "{video}");
    let says = video["encoding"].as_str().expect("what the encoding cost, in words");
    assert!(!says.contains("lossless") && says.contains("clipped"), "a video never claims it: {says}");
    let file = std::path::Path::new(&folder).join(video["file"].as_str().expect("a name"));
    assert_eq!(file.extension().and_then(|e| e.to_str()), Some("mkv"), "{file:?}");
    let written = std::fs::read(&file).expect("the video");
    assert_eq!(&written[..4], &[0x1a, 0x45, 0xdf, 0xa3], "a Matroska file, and the encoder finished it");
    assert!(written.len() > 512, "the encoder wrote frames, not a header: {} bytes", written.len());
    // The sidecar is the ONE shape every stream's is, video included: a line per frame.
    let counted = video["frames"].as_u64().expect("a count");
    assert!(counted >= 4, "every armed tick reached the encoder: {counted}");
    let instants: Vec<f64> = sidecar(&file).iter().map(|line| line["t"].as_f64().expect("an instant")).collect();
    // A line per picture, and each says how many of the file's frames it added: a hole in the
    // hand-ticked clock holds the picture before it, and a tick ahead of the rate adds none.
    assert_eq!(sidecar(&file).iter().map(|line| line["n"].as_u64().expect("a count")).sum::<u64>(), counted, "the lines add up to the file's frames");
    for pair in instants.windows(2) {
        assert!(pair[1] > pair[0], "the instants are the patch's own seconds, in order: {instants:?}");
    }

    // Step: a video's quality is the armed output's own, and the edit has its inverse.
    let shader_out = goofi_tests::ep(&shader_hex, "out");
    g.call("record arm", j!({ "output": shader_out }));
    let quality = || g.doc()["nodes"][&shader_hex]["record"][0]["quality"].clone();
    assert_eq!(quality(), "high");
    g.call("record quality", j!({ "output": shader_out, "quality": "small" }));
    assert_eq!(quality(), "small");
    g.call("undo", j!({}));
    assert_eq!(quality(), "high");
    g.call("redo", j!({}));
    assert_eq!(quality(), "small");

    // A new patch: what follows arms and records on its own.
    g.call("session new", j!({}));

    // Step: held for fewer frames than its queue holds, the recorder loses no tick, where a
    // latest-wins wire keeps the newest alone. Contiguity of `index` on the disk is the oracle.
    let fast = g.add("_TestConst");
    let fast_hex = goofi_tests::hex(fast);
    g.set_param(fast, "constant", "length", 1);
    // Slow enough that the 64 frames the queue holds outlast a stall of half a minute.
    g.set_param(fast, "common", "max_frequency", 2.0);
    g.ready(fast);
    let probe = g.probe(fast, "out");
    let index = || probe.latest().and_then(|d| d.meta().index());
    g.call("record arm", j!({ "output": goofi_tests::ep(&fast_hex, "out") }));
    let kept = start(&g, j!({ "root": root.path() }));
    let fast_name = g.name(&fast_hex);
    g.until("the armed slot to reach the disk", |g| (frames(g, &fast_hex) > 0).then_some(()));
    let (from, to) = {
        g.state.recorder.hold(true);
        let from = g.until("a frame under the hold", |_| index());
        (from, g.until("two more frames under the hold", |_| index().filter(|&i| i >= from + 2)))
    };
    g.state.recorder.hold(false);
    g.call("record stop", j!({}));
    let file = std::path::Path::new(&kept).join(mine(&kept, &fast_name).pop().expect("one stream")["file"].as_str().expect("a name"));
    let seen: Vec<u64> = sidecar(&file).iter().map(|line| line["meta"]["index"].as_u64().expect("the engine stamps every frame")).collect();
    assert!((from..=to).all(|i| seen.contains(&i)), "the recording queue loses no tick: {from}..={to} in {seen:?}");

    // Step: the queue overflows its OLDEST frame, which nothing on the publishing side can see.
    // Every lost frame is still counted, from the indices themselves.
    g.set_param(fast, "common", "max_frequency", 100.0);
    let third = start(&g, j!({ "root": root.path() }));
    g.until("the third recording to be writing", |g| (frames(g, &fast_hex) > 0).then_some(()));
    // The recorder HELD parks every worker, so the producer publishes far past the 64 the queue
    // holds while nothing reads it.
    let reached = {
        g.state.recorder.hold(true);
        let from = g.until("a frame under the hold", |_| index());
        let reached = g.until("the producer to outrun the queue", |_| index().filter(|&i| i >= from + 2 * 64));
        // Step: what the queue already DELIVERED is transported data. The disarm lands with the
        // queue full, so a departure that let the receiver go unread would lose all of it.
        g.call("record disarm", j!({ "output": goofi_tests::ep(&fast_hex, "out") }));
        g.state.recorder.hold(false);
        reached
    };
    g.until("the departing feed to be drained and closed", |g| (frames(g, &fast_hex) == 0).then_some(()));
    g.call("record stop", j!({}));

    let entry = mine(&third, &fast_name).pop().expect("one stream");
    // The samples are a bare stack of numbers, so what witnesses a LOSS is the sidecar: the
    // frames' own indices, whose gaps are the frames that never reached the file.
    let file = std::path::Path::new(&third).join(entry["file"].as_str().expect("a name"));
    let indices: Vec<u64> = sidecar(&file).iter().map(|v| v["meta"]["index"].as_u64().expect("a frame index")).collect();
    let gaps: u64 = indices.windows(2).map(|p| p[1] - p[0] - 1).sum();
    assert!(gaps > 0, "the file itself is missing frames: {} written", indices.len());
    assert_eq!(entry["dropped"], j!(gaps), "every frame the subscriber overflowed is counted, and never silently");
    let last = *indices.last().expect("frames");
    assert!(last >= reached, "the frames in flight at the disarm reached the file: {reached} published, {last} last written");

    // Step: the audio engine records through the same recorder, one block a frame, on a timeline
    // the SAMPLE COUNT makes — so two frames are a block apart whatever the drain's scheduling did.
    let osc = g.add("Osc");
    let osc_hex = goofi_tests::hex(osc);
    g.ready(osc);
    g.call("record arm", j!({ "output": goofi_tests::ep(&osc_hex, "out") }));
    let fifth = start(&g, j!({ "root": root.path() }));
    let osc_name = g.name(&osc_hex);
    // ONE drive, then a wait: a poll that drives again outruns the drain by fifty to one.
    goofi_tests::drive(&g, 4_800);
    g.until("the audio engine's blocks to reach the disk", |g| (frames(g, &osc_hex) >= 4_800).then_some(()));
    // A wav counts SAMPLES, which is what a wav holds — 480 blocks of the engine's 64. Waited for
    // rather than slept on: the drain is a thread, and a busy machine parks it past any sleep.
    goofi_tests::drive(&g, 64 * 480);
    g.until("every block to reach the disk", |g| {
        (frames(g, &osc_hex) >= 4_800 + 480 * 64).then_some(())
    });
    g.call("record stop", j!({}));

    // Every block one entry's file holds, read the way an analyst does: the WAV is one run of
    // samples and the SIDECAR is the index into it — each line's `n` is the block's own length,
    // which is the only thing that can say where one block ends and the next begins.
    let blocks_of = |folder: &str, entry: &serde_json::Value| -> Vec<(u64, f64, Vec<usize>, Vec<f32>)> {
        let path = std::path::Path::new(folder).join(entry["file"].as_str().expect("a name"));
        let bytes = std::fs::read(&path).expect("the audio stream");
        assert_eq!(&bytes[..4], b"RIFF", "an audio stream is a wav");
        assert_eq!(&bytes[8..12], b"WAVE", "…and it says so in its own header");
        assert_eq!(u16::from_le_bytes([bytes[20], bytes[21]]), 3, "IEEE float, which is what a sample is");
        let samples: Vec<f32> = bytes[44..]
            .as_chunks::<4>().0.iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        let mut held = Vec::new();
        let mut at = 0usize;
        for v in sidecar(&path) {
            let n = v["n"].as_u64().expect("the block's own length") as usize;
            held.push((
                v["meta"]["index"].as_u64().expect("every block is numbered"),
                v["t"].as_f64().expect("every block is dated"),
                vec![1, n],
                samples[at..at + n].to_vec(),
            ));
            at += n;
        }
        assert_eq!(at, samples.len(), "the sidecar accounts for every sample in the file");
        held
    };

    let entry = mine(&fifth, &osc_name).pop().expect("the audio stream's entry");
    assert_eq!(entry["timeline"], j!("derived"), "the sample count is the clock: {entry}");
    assert_eq!(entry["sfreq"], j!(48_000.0), "the device rate rides the frames: {entry}");
    // A clean drive loses NOTHING, counted against what was DRIVEN rather than the file's own
    // numbering — which a mis-framed reader would keep self-consistent while it halved.
    assert_eq!(entry["frames"], j!(4_800 + 480 * 64), "every block the clock rendered, and not one more: {entry}");
    let held = blocks_of(&fifth, &entry);
    assert_eq!(held.len(), 75 + 480, "the whole drive is on disk, a block a line");
    assert_eq!(held[0].2, vec![1, 64], "one block of a mono output, as the engine renders it");
}

/// What a recorded stream holds once the recorder's own bookkeeping is set aside: the values or
/// lines, and per frame its shape, extent and the meta it carried bar the engine's stamps.
fn taken(file: &std::path::Path) -> (Vec<String>, Vec<String>) {
    let body: Vec<String> = match file.extension().and_then(|e| e.to_str()) {
        Some("npy") => {
            let (_, samples) = goofi_core::replay::read_npy(&std::fs::read(file).expect("the npy")).expect("an npy");
            samples.as_chunks::<4>().0.iter().map(|v| f32::from_le_bytes(*v).to_bits().to_string()).collect()
        }
        // A row's first cell is its instant, which a replay keeps only to the run it lands on.
        Some("csv") => std::fs::read_to_string(file).expect("the csv").lines().map(|l| l.split_once(',').map_or("", |(_, r)| r).to_string()).collect(),
        _ => std::fs::read_to_string(file).expect("the file").lines().map(str::to_string).collect(),
    };
    let Ok(beside) = std::fs::read_to_string(file.with_extension("jsonl")) else { return (body, Vec::new()) };
    let (mut shape, mut meta) = (serde_json::Value::Null, serde_json::Map::new());
    let frames = beside
        .lines()
        .map(|line| {
            let line: serde_json::Value = serde_json::from_str(line).expect("a json line");
            if !line["shape"].is_null() {
                shape = line["shape"].clone();
            }
            for (k, v) in line["meta"].as_object().into_iter().flatten() {
                match v {
                    serde_json::Value::Null => meta.remove(k),
                    v => meta.insert(k.clone(), v.clone()),
                };
            }
            meta.retain(|k, _| !["index", "procend", "node", "slot", "source", "ufreq", "drift"].contains(&k.as_str()));
            format!("{shape} {} {}", line["n"], serde_json::Value::Object(meta.clone()))
        })
        .collect();
    (body, frames)
}

/// Record the `(node, slot)` outputs, `start` once the recording runs, until each holds at least
/// seven frames, or, given `exact`, exactly that many.
fn record_streams(g: &goofi_tests::Goofi, outputs: &[(goofi_tests::Uid, &str)], start: impl FnOnce(), exact: Option<&[u64]>) -> std::path::PathBuf {
    let eps: Vec<String> = outputs.iter().map(|(uid, slot)| goofi_tests::ep(goofi_tests::hex(*uid), slot)).collect();
    for output in &eps {
        g.call("record arm", j!({ "output": output }));
    }
    let root = tempfile::tempdir().expect("a temp root").keep();
    let folder = g.call("record start", j!({ "root": root }))["folder"].as_str().expect("a folder").to_string();
    start();
    let frames = |g: &goofi_tests::Goofi| -> Vec<u64> {
        let status = g.call("record status", j!({}));
        outputs
            .iter()
            .map(|(uid, slot)| {
                status["streams"].as_array().into_iter().flatten().filter(|s| s["uid"] == goofi_tests::hex(*uid) && s["slot"] == *slot).filter_map(|s| s["frames"].as_u64()).sum()
            })
            .collect()
    };
    let full = |f: &[u64]| exact.map_or(f.iter().all(|&n| n >= 7), |want| f == want);
    g.until("every stream to take its frames", |g| full(&frames(g)).then_some(()));
    g.call("record stop", j!({}));
    for output in &eps {
        g.call("record disarm", j!({ "output": output }));
    }
    std::path::PathBuf::from(folder)
}

/// The file the manifest in `folder` names for `node`'s `slot`.
fn stream_file(g: &goofi_tests::Goofi, folder: &std::path::Path, node: goofi_tests::Uid, slot: &str) -> std::path::PathBuf {
    let manifest = manifest_at(folder);
    let name = g.name(&goofi_tests::hex(node));
    let entry = manifest["streams"].as_array().unwrap().iter().find(|s| s["node"] == name.as_str() && s["slot"] == slot);
    folder.join(entry.unwrap_or_else(|| panic!("no `{name}.{slot}` stream: {manifest}"))["file"].as_str().unwrap())
}

#[test]
fn a_recording_played_back_and_recorded_again_holds_the_same_data() {
    // The oracle is the recorder itself: what it wrote of a source, played back and recorded
    // again, is the same values, lines, cells, shapes and meta, frame for frame.
    let g = goofi_tests::Goofi::new();
    let take = g.add("_TestTake");
    g.set_param(take, "common", "max_frequency", 20.0);
    g.ready(take);
    let kinds = [("ArrayPlayback", "array"), ("StringPlayback", "text"), ("TablePlayback", "table")];
    let first = record_streams(&g, &kinds.map(|(_, slot)| (take, slot)), || {}, None);
    let files: Vec<std::path::PathBuf> = kinds.iter().map(|(_, slot)| stream_file(&g, &first, take, slot)).collect();
    let players: Vec<goofi_tests::Uid> = kinds.iter().map(|(kind, _)| g.add(kind)).collect();
    // Looping is the default; a replay that holds exactly the frames it was given does not loop.
    for uid in &players {
        g.set_param(*uid, "playback", "loop", false);
        g.ready(*uid);
    }
    let counts: Vec<u64> = files.iter().map(|f| taken(f).1.len() as u64).collect();
    let outputs: Vec<(goofi_tests::Uid, &str)> = players.iter().map(|uid| (*uid, "out")).collect();
    let second = record_streams(&g, &outputs, || {
        for (uid, file) in players.iter().zip(&files) {
            g.set_param(*uid, "playback", "file", file.to_string_lossy().to_string());
        }
    }, Some(&counts));
    for ((uid, file), (kind, _)) in players.iter().zip(&files).zip(kinds) {
        assert_eq!(taken(&stream_file(&g, &second, *uid, "out")), taken(file), "{kind}: the stream played back and recorded again is the stream recorded");
    }
}

/// A stop ends the take whatever an engine answers: the files close, the manifest is final, every
/// client hears why, and the recorder is free for the next take.
#[test]
fn a_stop_that_an_engine_refuses_still_ends_the_take() {
    struct Refusing;
    impl goofi_record::Engines for Refusing {
        fn flush(&self) -> Result<(), String> {
            Err("an engine is away".into())
        }
        fn audio_blocks(&self) -> Option<u64> {
            None
        }
    }
    let g = goofi_tests::Goofi::new();
    g.state.recorder.set_engines(std::sync::Arc::new(Refusing));
    let src = g.add("_TestConst");
    g.set_param(src, "common", "max_frequency", 100.0);
    g.call("record arm", j!({ "output": goofi_tests::ep(goofi_tests::hex(src), "out") }));
    let root = tempfile::tempdir().unwrap();
    let folder = start(&g, j!({ "root": root.path() }));
    let mut events = g.events();
    assert!(g.refuse("record stop", j!({})).contains("an engine is away"));
    assert_eq!(g.call("record status", j!({}))["running"], j!(false), "the take ended");
    // A running take says its progress on the same event, and one of those may be on its way.
    let said = g.until("the end to be said", |_| Some(events.next("record_changed")).filter(|said| said["running"] == j!(false)));
    assert!(said["error"].as_str().is_some_and(|e| e.contains("an engine is away")), "and its error is said: {said}");
    assert!(manifest_at(&folder)["stopped_utc"].is_string(), "the manifest is final");
    start(&g, j!({ "root": root.path() }));
}
