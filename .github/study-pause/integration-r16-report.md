# Round 16, integration: goofi's own Rust nodes through the object path

## State

Branch `claude/affectionate-albattani-giwcir`. My commits: 5e913f4 (the object path), 3c99593
(goofi-build: every dependency directory cargo reports), 2bca807 (bridge: runtime library dated
to the build start), 5c7c947 (probe readers follow the SDK at HEAD, coordinator directive), 1747d7f (the runtime library
of a release beside the program, coordinator question), and the probe commits a4de984, a968ba0,
004c556, 43e38b7, 83ca639, 2eca62c, cf0cabb, 687dd8b, 219baad, 9fcdb33, 603f57c.

| task | state | evidence |
|---|---|---|
| 1 design | done | section 1 |
| 2 build in goofi | done | 5e913f4, 3c99593, 2bca807; no node cdylib is made or opened (section 2) |
| 3 every shipped Rust node | done | `nodes::every_shipped_rust_node_...` ok here and in CI (ubuntu head job 151880318805, Windows head job 151880318944: "ok" lines); 85 nodes, 1141 objects, 22 943 712 bytes, TLS arena 0 for all (section 3) |
| 4 gates, Linux | done, one open failure | local: build and clippy `-D warnings` of the workspace, no warnings. CI ubuntu base job 151880318930: 195 passed. CI ubuntu head job 151880318805: 195 passed, 1 failed (`python::inproc::an_object_freed_away_from_its_thread_finalizes_without_stalling_thread_starts`). The same test fails on the base too: repeat base job 151907347015, run 2 "FAILED. 194 passed; 1 failed", the same test; repeat head job 151899081866: 5 x "196 passed; 0 failed". So the failure is on main, not caused by the object path (section 4) |
| 4 gates, browser | done | job 151880317918: success (79 passed, 5 passed) |
| 4 gates, Windows x64 | in work, blocked on main | base job 151880318983 and head job 151880318944 both stop at 600 s on `python::a_python_node_reaches_the_harness_plane_...`; before the stop the same 41 tests are ok in both, and the head's 42nd is my nodes situation (ok) |
| 4 gates, Windows on Arm | not possible | goofi-init of main fails (python-rtmidi), job 151832285085 |
| 4 gates, macOS Arm and Intel | not started by CI | the jobs of run 49353340143 are still queued after hours; macOS Intel goofi-init failed on llvmlite in job 151832284529 |
| 5 speed, this machine | done (dev profile) | section 5 |
| 5 speed, CI | Linux 3 jobs and Windows x64 1 job done; macOS queued, no rows | Linux jobs 151880318755, 151907347888, 151932198980; Windows jobs before 603f57c had no rows (the example found no python314t.dll), fix 603f57c; Windows job 151981299133: rows (section 5) |
| 6 user gains and losses | done | section 6 |
| coordinator: release build at 5e913f4 | answered (4b) | 5e913f4 release: E0463 in 4 of 4 runs that reached the shipped nodes; HEAD 603f57c release: 5 of 5 Finished, 0 E0463; Windows x64 release build of the head in jobs 151949264152, 151981299133 |
| coordinator: runtime library in a release | changed, pushed as 1747d7f (4c) | situation `release`: 5 of 5 pass, both broken variants 5 of 5 fail |
| coordinator: probe readers | done, pushed as 5c7c947; policy run PARITY-END cases=97 five-of-five=97 other=0 build-errors=0 | bench.sh prepare and run on Linux, every row; clippy of the probe crates for both Windows targets, 0 warnings (section 4a) |

## 1. Design (one page)

Today's path (read whole: `backend/goofi-build/src/lib.rs`, `goofi-bridge/build.rs`,
`goofi-bridge/src/lib.rs` `materialise_shipped`, `goofi-runtime/src/{library,library/rust,loaded,hosted}.rs`,
`engines/goofi-audio/src/{loaded,scan}.rs`, the graphics and signal factories): a node file is
wrapped in a generated crate, `cargo build --release` makes a cdylib per node, `libloading` opens
it (never closed), `goofi_version` is compared, `goofi_describe` read, the vtable taken. A signal
or graphics node built after boot runs in `goofi host serve <cdylib>`. The 85 shipped nodes are
built by `goofi-bridge/build.rs` and the cdylibs are embedded in the binary.

The object path, as built in this round:

- **Where the objects are built.** `goofi_build::ensure` makes ONE `rustc` call per node:
  `--crate-type cdylib --emit=obj,dep-info`, today's node profile (`-C opt-level=3
  -C codegen-units=16 -C panic=unwind -C debuginfo=0 -C incremental=<dir>`), `--extern` the
  rlibs of `goofi_sdk`, `goofi_core` and the engine's allowed crates, `-L dependency=` of the
  runtime build's `deps`. The wrapper is today's (`#[forbid(unsafe_code)] #[path] mod node;`),
  with `goofi_sdk::<engine>::entries!` and a `#[used]` reference to the runtime's build tag
  symbol. The dep-info is checked with the study's `buildstep::check` (a node may read its own
  directory, the wrapper and the embedded SDK; no environment variable). The objects and a
  `tag` file are placed whole (temp dir, one rename) at `<build>/out/<key>/<stem>/`. The key
  adds the runtime's tag to today's key. The compiler is the one `rustc` on PATH names as its
  own (`<sysroot>/bin/rustc`), the same program that builds the runtime.
- **Where the runtime library comes from.** `backend/goofi-rt` (new, a workspace member,
  `crate-type = ["dylib"]`): the study's `win/rt` with goofi's SDK only (no probe SDK, no
  `c-glue`, no in-crate tests). Its sources are embedded in the binary with the SDK's
  (`goofi-build/build.rs`), so an installed goofi can build it as it builds nodes today. It is
  built ONCE per process by `cargo build --release -p goofi-rt` in the embedded SDK workspace
  (`<build>/sdk`, target `<build>/target`), with `RUSTC` and `RUSTFLAGS` set by goofi; the JSON
  messages give the library, the rlibs and the tag (`$OUT_DIR/tag`). The library is placed at
  `<build>/rt/<tag>/libgoofi_rt.so|goofi_rt.dll|libgoofi_rt.dylib`. `<build>` is
  `layout::runtime().build()`, so `layout` owns the root of every path as before.
- **One runtime per process.** The boot places the shipped runtime library (embedded) and calls
  `goofi_build::use_runtime(tag)`. A later node build whose runtime build gives another tag
  (another toolchain on PATH) is refused with a text that says so. Every node of a process is
  built for and loaded against that one library; `objload` refuses an object of another tag.
- **Who keeps a build's image.** `goofi_build::load(objects) -> Arc<Opened>`: one image per
  objects directory, linked once per process and kept in a process memo for the life of the
  process, exactly as `goofi_build::library` kept each node library before. Each engine's
  `Loaded` and each instance (`Raw`, the audio `Handle`) holds an `Arc` of it. Not done in this
  cut: the owner of the image as the build's `Ready`, so an edit can unmap the old image. The
  loader can; goofi does not yet drop an image (see 7).
- **How the three engines get a node.** The signal and graphics engines through
  `goofi_runtime::hosted::factory` (unchanged API), the audio engine through its `scan.rs`: each
  takes `goofi_build::load(objects)` and the vtable entry (`goofi_host_node`,
  `goofi_audio_node`). Every call into the image (create, call, process, destroy) first calls
  `Opened::enter()`: the node's own thread-locals made ready on a thread that existed before
  the load (one comparison, and nothing for a node with none).
- **The hosted child for a node built after boot.** Kept: `goofi host serve <objects> <type>`
  now links the objects with the loader in the child. Why: it is the smallest step that keeps
  every situation honest. The situations assert the hosted tier, the child, its exchange and
  its cleanup; the crash isolation of an authored node is an open owner decision
  (`roadmap/distribution.md`, "Crash isolation": the recommended answer keeps the child until a
  first clean run). The audio engine loads in process after boot, as before.
- **The grant.** `Caps::grantable()`: every class but `system` (and the never-granted classes).
  This keeps what a node file could do before (the SDK and the allowed crates; no system crate),
  except the classes no grant holds: a node that sets the panic hook, changes the environment or
  exits the process is now refused. No shipped node does (task 3).
- **What is deleted.** The generated node crate and its `cargo build` per node, the node
  cdylib, `goofi_build::{open, vtable, is_open}`, the `goofi_version` symbol and its check
  (the build tag replaces it: it hashes the compiler, the flags, the version and the SDK
  closure), the SDK macro `cdylib!` (now `entries!`), `libloading` in `goofi-runtime`.
  `goofi_build::library` stays for VST3 plug-ins (a foreign binary, not a node).
- **What the loader lacked** (facts): nothing in its API. `Image` and `Runtime` are already
  `Send + Sync`; `objload::load(objects, rt, grant)` and `Image::symbol`, `enter`, `stats` are
  all goofi needs. Two things are outside the loader: (a) `objload` and `buildstep` each declare
  their own `[workspace]`, so a path dependency inside goofi's tree needs `exclude` in the root
  manifest; (b) the runtime's Windows arena reads the loader's `places.rs` by `#[path]`, so
  goofi embeds that one file of the study tree for the run-time build of the runtime. No patch
  of `.github/sac-probe/objnode` was needed: goofi depends on HEAD of it by path.
- **A defect of the SDK that the shared runtime shows.** `goofi_core::node::abi::describe_once`
  kept the describe text in ONE static of `goofi_core`. With a library per node that static was
  per node; with one runtime library it is one for the process, so the second node describes
  as the first. The cell is now the node's own (a static in `entries!`). See the fixture in 4.

Toolchain: the object path needs from the toolchain on PATH only stable flags (`--emit=obj`,
`-C incremental`, `-C llvm-args=--emit-dwarf-unwind=always` on macOS, `+crt-static` on Windows).
The study's `-Z tls-model=emulated` (the answer to a full arena) and `-Z ehcont-guard` (shadow
stacks) are not used in this cut: no shipped node fills the arena (task 3), and no CI runner
gives a shadow stack. The study pins rustc 1.100.1 for the policy runs; a development checkout
builds with the toolchain on PATH (here rustc 1.97.0, the machine's stable).

Two corrections to the design after the first runs (both are in the code now):

- **The dependency paths of a node compile.** The node compile took `-L dependency=` of
  `<build>/target/release/deps`. Cargo of the CI runners (rustc 1.100.1 here) places each
  crate of a build in a directory of its own (`release/build/<crate>/<hash>/out/`), so rustc
  found the `goofi_sdk` rlib but none of its crates, and reports that as "can't find crate for
  `goofi_sdk`" (E0463). The compile now takes the directory of every artifact the runtime build
  reports. Found in job 151832283484 (browser, run 49339993614); reproduced here with
  `rustc +1.100.1` on `node-bundles/audio/Gain.rs` (E0463 with the one `deps` path, one object
  with every artifact directory). Commit 3c99593.
- **A runtime that cannot be built is the node's failure.** `ensure` returned the runtime's
  error without keeping it for `built`, so a machine with no cargo showed "not built yet" in
  place of "needs `cargo`". Fixture: `--test shipped`
  (`a_shipped_node_runs_with_no_cargo_and_an_authored_one_says_what_it_needs`), 5 of 5 FAILED
  before, 5 of 5 ok after, on this machine. Commit 5e913f4.

- **The bridge stays fresh after its own build.** The bridge build script watches the runtime
  library, and a library it placed was newer than the script's start, so the next build ran
  the script again: the setup step "Still fresh after the boot" failed in run 49346414822 on
  Linux (job 151855368058) and Windows (job 151855369146, 151855368353) after the build and the
  boot had passed. The script now dates a library it placed as this run's product, as it does
  the objects. Fixture: the library removed, then two builds of `goofi-bridge`: the second ran
  the script 5 of 5 times before, 0 of 5 after, on this machine. Commit 2bca807.

## 2. What is built (task 2)

Commits on `claude/affectionate-albattani-giwcir`: 5e913f4 (the object path), 3c99593 (the
dependency paths), 2bca807 (freshness); the probe: a4de984, a968ba0, 004c556, 43e38b7,
83ca639. Base of the A/B: 9ae3adc
(the commit before 5e913f4; `.github/integration-probe/base`).

- New crate `backend/goofi-rt` (the runtime library), a workspace member.
- `backend/goofi-build/src/lib.rs`: the object path (`ensure`, `built`, `runtime`, `load`,
  `Opened`), no node crate, no node cdylib. `goofi-build` depends on
  `.github/sac-probe/objnode/{objload,buildstep}` by path (HEAD of that tree, not edited; no
  `objnode.patch` was needed).
- `goofi-bridge`: the shipped runtime library and the 85 object sets are embedded and placed at
  boot (`<build>/rt/<tag>/`, `<build>/out/<key>/<stem>/`).
- Engines: `goofi-runtime/src/loaded.rs`, `hosted.rs`, `library/rust.rs`;
  `engines/goofi-audio/src/{loaded,scan}.rs`.
- SDK: `entries!` in place of `cdylib!`; no `goofi_version`; a describe cell for each node.
- `goofi-supervisor/src/session.rs`: the sweep does not walk rustc's `incremental` directory.
- `AGENTS.md`: the Rust node rule states the object path.
- No library of a node is made or opened: the situation of task 3 asserts that each object
  directory holds no file with the system's library extension.

## 3. Every shipped Rust node (task 3)

Situation `nodes::every_shipped_rust_node_is_objects_the_loader_links_and_each_describes_itself`
(`backend/goofi-tests/tests/all/nodes.rs`), on this machine (Linux x86_64, rustc 1.97.0):
`test result: ok. 1 passed` (5 of 5 runs). 85 of 85 nodes: objects built, linked by the loader
against the runtime library, describe parsed, engine equal to the SDK, describe text its own.
Totals: 1141 objects, 22 943 712 bytes. Thread-local arena: 0 bytes for every node. Classes:
`none` for 79 nodes; `files` for ArrayPlayback, ColorLut, StringPlayback, TablePlayback; `time`
for Noise; `threads,environment,stdio` for Vectorize. All are in `Caps::grantable()`, so no
node is refused. No failure.

One finding of this situation: with ONE runtime library, `goofi_core::node::abi::describe_once`
kept one describe text for the process. Fixture: this situation with the old static restored in
`goofi_core` (and nothing else changed): 5 of 5 FAILED ("audio/BandFollow.rs describes its own
manifest, not another node's: "Its input split into bands, each one ..."", the text of
BandFilter, the node loaded before it); with the fix 5 of 5 ok.

There is no shipped Rust node of the graphics engine: `node-bundles/graphics/VariableTexture.rs`
spells `goofi_sdk::signal::export!`, so it is a signal node (in the table as
`signal:VariableTexture`). No graphics row is in the speed table.

| node | objects | bytes | classes | tls bytes |
|---|---|---|---|---|
| audio:BandFilter | 9 | 41432 | none | 0 |
| audio:BandFollow | 7 | 44392 | none | 0 |
| audio:Delay | 10 | 53896 | none | 0 |
| audio:Env | 10 | 41920 | none | 0 |
| audio:Feedback | 9 | 26976 | none | 0 |
| audio:Filter | 10 | 36848 | none | 0 |
| audio:FreqShift | 10 | 38832 | none | 0 |
| audio:Gain | 9 | 29872 | none | 0 |
| audio:GraphicsIn | 8 | 34768 | none | 0 |
| audio:Limiter | 9 | 33864 | none | 0 |
| audio:Mixdown | 8 | 28736 | none | 0 |
| audio:Noise | 8 | 35112 | none | 0 |
| audio:Null | 9 | 26800 | none | 0 |
| audio:Osc | 10 | 35352 | none | 0 |
| audio:Quantize | 9 | 42928 | none | 0 |
| audio:Reverb | 11 | 79408 | none | 0 |
| audio:SignalIn | 9 | 38712 | none | 0 |
| audio:Slew | 10 | 35072 | none | 0 |
| audio:Variable | 9 | 28872 | none | 0 |
| audio:BioFilter | 7 | 43632 | none | 0 |
| signal:Specparam | 16 | 510264 | none | 0 |
| signal:VariableTexture | 13 | 51088 | none | 0 |
| signal:Vectorize | 16 | 1096272 | threads,environment,stdio | 0 |
| signal:ArrayPlayback | 10 | 48432 | files | 0 |
| signal:AudioIn | 16 | 144656 | none | 0 |
| signal:Autocorrelation | 16 | 2356216 | none | 0 |
| signal:Buffer | 16 | 155616 | none | 0 |
| signal:Clock | 9 | 45448 | none | 0 |
| signal:ColorLut | 16 | 203464 | files | 0 |
| signal:Constant | 16 | 56408 | none | 0 |
| signal:Cycle | 16 | 148432 | none | 0 |
| signal:Delay | 16 | 148800 | none | 0 |
| signal:Emd | 15 | 106656 | none | 0 |
| signal:Fft | 16 | 2299104 | none | 0 |
| signal:Filter | 16 | 191144 | none | 0 |
| signal:Format | 16 | 98568 | none | 0 |
| signal:FreqShift | 16 | 2335840 | none | 0 |
| signal:FromJson | 16 | 127456 | none | 0 |
| signal:Function | 16 | 123712 | none | 0 |
| signal:GraphicsIn | 16 | 149320 | none | 0 |
| signal:Hilbert | 16 | 2330760 | none | 0 |
| signal:Hold | 16 | 128400 | none | 0 |
| signal:Join | 16 | 92248 | none | 0 |
| signal:LFO | 9 | 53192 | none | 0 |
| signal:Math | 16 | 125080 | none | 0 |
| signal:Meta | 16 | 140456 | none | 0 |
| signal:Morph | 16 | 148480 | none | 0 |
| signal:Noise | 13 | 83264 | time | 0 |
| signal:Normalize | 16 | 176680 | none | 0 |
| signal:Null | 8 | 31064 | none | 0 |
| signal:NullString | 8 | 31280 | none | 0 |
| signal:NullTable | 8 | 31264 | none | 0 |
| signal:Operation | 16 | 225704 | none | 0 |
| signal:Psd | 16 | 2345072 | none | 0 |
| signal:Quantize | 16 | 132960 | none | 0 |
| signal:Reduce | 16 | 162792 | none | 0 |
| signal:Reshape | 16 | 152464 | none | 0 |
| signal:Select | 16 | 138920 | none | 0 |
| signal:Smoothing | 16 | 206576 | none | 0 |
| signal:Splice | 16 | 182904 | none | 0 |
| signal:StringPlayback | 10 | 47456 | files | 0 |
| signal:Switch | 8 | 34416 | none | 0 |
| signal:Table | 16 | 72848 | none | 0 |
| signal:TableNormalize | 16 | 179880 | none | 0 |
| signal:TablePlayback | 10 | 46208 | files | 0 |
| signal:TableSelect | 16 | 61064 | none | 0 |
| signal:Text | 13 | 51616 | none | 0 |
| signal:Threshold | 16 | 129240 | none | 0 |
| signal:ToJson | 16 | 80792 | none | 0 |
| signal:Variable | 13 | 41936 | none | 0 |
| signal:Wavelet | 16 | 2368840 | none | 0 |
| signal:Attractor | 16 | 98352 | none | 0 |
| signal:Boolean | 16 | 99040 | none | 0 |
| signal:Branching | 16 | 148008 | none | 0 |
| signal:Hopfield | 16 | 124336 | none | 0 |
| signal:Kuramoto | 16 | 162696 | none | 0 |
| signal:NeuralMass | 16 | 120656 | none | 0 |
| signal:Oscillator | 16 | 88808 | none | 0 |
| signal:Physarum | 16 | 110400 | none | 0 |
| signal:Population | 16 | 99176 | none | 0 |
| signal:Quantum | 16 | 103304 | none | 0 |
| signal:Readout | 13 | 71552 | none | 0 |
| signal:Reservoir | 16 | 115552 | none | 0 |
| signal:Spiking | 16 | 196600 | none | 0 |
| signal:Swarm | 16 | 197056 | none | 0 |

## 4. Gates (task 4)

Workflow `.github/workflows/integration-probe.yml`; base 9ae3adc (`.github/integration-probe/base`).

- **Linux, this machine (rustc 1.97.0):** `cargo build --workspace --all-targets` finished (one
  warning only, of the GOOFI_HEADLESS environment, not of the code); `cargo clippy --workspace
  --all-targets -- -D warnings` finished with no warning.
- **Linux, CI (rustc 1.100.1), run 49353340143:** situations base job 151880318930 success
  (195 passed); head job 151880318805: 195 passed, 1 failed:
  `python::inproc::an_object_freed_away_from_its_thread_finalizes_without_stalling_thread_starts`
  (a wait for the Joiner ran out). The repeat job runs the situation binary five times:
  head job 151899081866 (run 49358581733): 196 passed, 0 failed in each of 5 runs; base job
  151907347015 (run 49360881607): runs 1, 3, 4, 5 "195 passed; 0 failed", run 2 "194 passed;
  1 failed" with the same test. Both trees fail it 1 time in 6. It is a defect of main
  (python in-process tier), not of the object path; I have no fixture of its cause. The head has
  one test more (196 against 195): my nodes situation.
- **Browser suite:** job 151880317918 success.
- **Windows x64:** base job 151880318983 and head job 151880318944 both stop at the 600 s limit
  of `python::a_python_node_reaches_the_harness_plane_and_the_server_sees_what_it_spawned`.
  Before it, 41 tests ok in the base and the same 41 plus `nodes::every_shipped_rust_node_...`
  ok in the head; so the 85 shipped Rust nodes build and load on Windows x64 through the object
  path. The rest of the Windows situations did not run in either tree.
- **Windows on Arm:** removed from the matrix (004c556): goofi-init of the base fails
  (python-rtmidi, job 151832285085).
- **macOS Arm, macOS Intel:** queued in run 49353340143 for hours, not run. macOS Intel
  goofi-init failed on `llvmlite` in an earlier run (job 151832284529).

Defects that CI found in my change, each with a fixture (five runs each way):

- E0463 "can't find crate for goofi_sdk" on cargo's new build layout (jobs 151832283484,
  151835941995): reproduced here with rustc 1.100.1 (one dependency directory: fails; every
  directory cargo reports: one object). Fix 3c99593.
- "Still fresh after the boot" (jobs 151855368058, 151855369146, 151855368353): the runtime
  library was newer than the build script start, so cargo ran the bridge build again. Fixture
  `fresh.sh`: STALE 5 of 5 before, fresh 5 of 5 after. Fix 2bca807.

### 4a. Probe readers of the old SDK form (coordinator directive), commit 5c7c947

The SDK of 5e913f4 spells the wrapper `entries!(node, engine)`, has no `goofi_version`, and
`describe_c` takes a cell. The probe readers under `.github/sac-probe` still wrote `cdylib!`
and asked for `goofi_version`. 5c7c947 changes them in one commit: sac-fragment.ps1 (5 wrappers
and the variable that holds the bench wrapper), bench.sh (2 wrappers, the comment, the bench W
wrapper), bench/nodes/entry.rs (no `goofi_version`, `describe_c(&cell, "audio", manifest)`),
the host's `main.rs` and `bench.rs`, probe/src/main.rs, sac.ps1, mac.sh. Also
parity-fragment.ps1, ObjParity-Prepare: the proc macros and the rlibs are found by a walk of each
bundle directory (`$objparity\w\<bundle>\pm`, `...\rlibs`), not by a wildcard in the middle of
the path.

Checked here: `bench.sh prepare` and `bench.sh run` on Linux: goofi_rt, 13 libraries and
objects, the bench host, exit 0 for every step; every row prints, replies bit-equal, the
CONTROL row 1.045 (must be 1.04 to 1.06), the BROKEN row 1.401 (log
`r16/I/bench-prepare.log`, `r16/I/bench-run.log`). `cargo clippy --all-targets -- -D warnings`:
objhost for x86_64-pc-windows-msvc, aarch64-pc-windows-msvc and Linux, exit 0; probe for both
Windows targets, exit 0; the bench host (feature bench, with goofi's SDK) for Linux and
x86_64-pc-windows-msvc, exit 0. mac.sh: read only; its wrapper is the same text as bench.sh's
(`goofi_sdk::<engine>::entries!(node, "<engine>")`) built for wasm32-wasip1, and the probe it
runs asks only `goofi_describe`.

Not run here: the PowerShell scripts (no pwsh on this machine), mac.sh (no macOS), the probe
binary on Windows. The policy run of 5c7c947 (SAC probe run started by the push) is the proof of
`PARITY-END cases=97 five-of-five=97 other=0 build-errors=0`; that run (49367816051, head 687dd8b) printed `objparity: the bundles in 17 s: 22 rlibs, proc macros signed: 1` and `PARITY-END cases=97 five-of-five=97 other=0 build-errors=0` in job 151932198776 (windows-2025), and the same counts in job 151932197941 (windows-11-arm, 20 s).

`.github/speed-probe/probe.sh` lines 182 and 200 stay with `cdylib!`: the workflow builds them
from `SPEED_SOURCE: 5e913f4^`, whose SDK has `cdylib!` and not `entries!`. They break if a run
takes the source from HEAD.

### 4b. The release build at 5e913f4 (coordinator question 1)

The E0463 of the release build (`the shipped node .../BandFilter.rs does not build: error[E0463]:
can't find crate for goofi_sdk`) is the defect fixed by 3c99593 (every dependency directory
cargo reports). Shown here by builds, Linux x86_64, rustc 1.100.1, the release probe's command
`cargo rustc --release -p goofi-cli --bin goofi` (headless, no frontend, no Python link flags),
each tree from `git archive` into its own directory with its own CARGO_TARGET_DIR and
GOOFI_RUNTIME:

- 5e913f4: runs 2 to 5 stop in goofi-bridge's build script with "the shipped node
  .../node-bundles/audio/BandFilter.rs does not build: error[E0463]: can't find crate for
  `goofi_sdk`" (exit 101; logs `r16/I/rel-build-5e913f4-b.log`, `rel-old-3.log` to
  `rel-old-5.log`). Run 1 stopped earlier, in the runtime build (see the open defect below).
- HEAD 603f57c (after 3c99593 and 2bca807): 5 of 5 "Finished `release` profile", exit 0, 0 lines
  with E0463, 1157 objects each; before each run I removed the object cache and touched the
  bridge's build script, so each run compiled every shipped node again (`rel-new-1.log` to
  `rel-new-5.log`). The first run is a fresh target; runs 2 to 5 reuse the compiled crates.
- Windows x64: the speed jobs build the head in release (`cargo build --release -p goofi-tests
  --example node_speed --bin vst3scan`), which builds goofi-cli and runs goofi-bridge's build
  script with every shipped node: job 151949264152 line 1182 (head 219baad) and job 151981299133
  (head 603f57c), "Finished `release` profile". Not the release probe's exact command, and not
  Windows on Arm: there goofi-init of main fails (section 7).

**Open defect (seen here, cause not known):** on a fresh runtime the runtime library's build
stopped twice in 4 fresh builds at cargo's first `rustc -` probe with "error: character literal
may only contain one codepoint" on the text "cc: error: unrecognized command-line option '-?'":
the probe's input held the output of a `cc -?`. Seen in the 5e913f4 release build run 1 (rustc
1.100.1, `rel-build-5e913f4.log`) and in a dev build of HEAD with my change (rustc 1.97,
`release-test-build.log`); the next run of each went past it (cargo then has the probe's answer
cached). The HEAD release run 1 on a fresh target did not show it. A closed or empty standard
input of the outer cargo does not cause it (3 runs each of a small crate: no failure). I have no
fixture, so no cause; it can stop a first build on a new machine.

### 4c. Where the runtime library comes from at run time (coordinator question 2)

Before 1747d7f, in a development build and in a release layout alike:

- `goofi_supervisor::layout::runtime()` (layout.rs:118) answers `$GOOFI_RUNTIME`, else the
  platform's data directory + `goofi` (`%LOCALAPPDATA%\goofi`, `~/Library/Application
  Support/goofi`, `~/.local/share/goofi`); `Runtime::build()` (layout.rs:191 now) is
  `<runtime>/<version>/build`.
- At boot `materialise_shipped` (goofi-bridge/src/lib.rs:928) wrote the embedded library
  (`SHIPPED_RUNTIME`, `include_bytes!` of the build's library) to
  `<runtime>/<version>/build/rt/<tag>/goofi_rt.dll` (`goofi_build::place`, lib.rs:939 at 603f57c).
- The first node load opened it with the system loader: `goofi_build::opened_runtime`
  (goofi-build/src/lib.rs:521 at 603f57c) calls `objload::Runtime::open`, which is `LoadLibraryExW`
  on Windows (objload os/windows/mod.rs:178), `dlopen` on Linux (os/linux/mod.rs:53) and macOS.

So a release layout `<root>/versions/<v>/goofi.exe` wrote a DLL under `%LOCALAPPDATA%` at boot and
loaded it: the same class as the DLLs the policy run blocked.

1747d7f (pushed): `layout::beside_program(rel)` (goofi-supervisor/src/layout.rs:128) answers
`<directory of the program>/<rel>` when that file is there. `goofi_build::release_runtime(tag)`
(goofi-build/src/lib.rs:179) asks it for `rt/<tag>/<goofi_rt library>`; the open uses it when
present (lib.rs:184, 539), the boot writes no copy then (goofi-bridge/src/lib.rs:941), and a
runtime build for authoring places no copy either (goofi-build/src/lib.rs:300). The tag in the
path keeps a library of another build out (a development `target/` has no `rt/<tag>/`). Situation
`release` (`cargo test -p goofi-tests --test release`): the library is laid beside the test
program, the shipped LFO (signal) and Osc (audio) run, and no copy is under the runtime. 5 of 5
pass; with the boot write put back 5 of 5 fail ("goofi wrote a runtime library of its own at
..."); with the open from the runtime copy only 5 of 5 fail ("node type `LFO` is unavailable: the
runtime library: ..."). Clippy of the workspace with `-D warnings`: no warning; `--test shipped`
and the nodes situation pass after it.

What the release still needs (not my path, the release form's): copy the build's
`$GOOFI_RUNTIME/<version>/build/rt/<tag>/` (the release build sets `GOOFI_RUNTIME=$work/build-runtime`;
the bridge's build places the library there) to `<root>/versions/<v>/rt/<tag>/` and sign it with
the program. Not verified: a run of a release layout on Windows with the file there.

The node objects: placed as files at boot (`goofi_build::place_dir`, goofi-bridge/src/lib.rs:948,
under `<runtime>/<version>/build/out/<engine>/<node>/`) and read by `objload::archive::read_files`
(goofi-build/src/lib.rs:563) into memory the loader maps itself; the system loader never opens
them.

## Deviations

- **A rename that left readers behind.** 5e913f4 renamed the SDK wrapper (`cdylib!` to
  `entries!`), removed `goofi_version` and changed `describe_c`, and I changed every reader in
  `backend/` but not the probe readers under `.github/sac-probe`. The pre-launch rule says a rename changes in one commit with every
  reader; I searched `backend/` only, so the probe wrappers named a macro and an entry the SDK no
  longer has. Fixed in 5c7c947.
- A stopped background cargo kept running and built the base into the head's target directory;
  the first local A/B round was discarded (section 5).
- The Windows speed jobs printed no rows four times (run 49353340143 and three later runs).
  687dd8b (run through cargo) and 219baad (each difference of the run loop alone) were steps
  that did not name the cause; 9fcdb33 printed it with ldd (`python314t.dll => not found`), and
  603f57c fixed it. Four Windows runner jobs went to a defect of my probe.
- Open points of the runtime build that I found late: the intermittent `rustc -` probe failure
  on a fresh runtime (section 4b), not fixed.

## 5. Speed against the commit before (task 5)

The probe: `backend/goofi-tests/examples/node_speed.rs`, the same file built in both trees.
Rows: the audio engine's own mean time of one node instance for one 64-frame block (`session
status`, 4000 blocks on the external clock); the signal engine's own stamps of each output frame
(`procend - procstart`), median over 20 s, fed by `signal:Noise` in block mode, 32 channels,
500 samples, 20 Hz; the edit rows: a node file written after boot, `library refresh`, the node
added and wired, to its first frame (signal, hosted child) or its first block (audio, in
process). Each edit file is new for each run (a comment with a nonce), so no earlier build
answers it. Control rows: `SpinA`/`SpinB` (signal) and `ToneA`/`ToneB` (audio), nodes of the
private library scanned at boot, the same chain of dependent multiply-adds, B with 5 % more
steps (210 against 200).

### This machine (Linux x86_64, 4 cores shared with other sessions, rustc 1.97.0)

Both trees built in the dev profile of the workspace (the node code is opt-level 3 in both: the
base builds a node cdylib in release, the head compiles objects at opt-level 3). Not the
release profile: two release builds (thin LTO, one codegen unit) did not fit the memory this
machine had free (the kernel killed my builds 6 times at 1.5 to 2 GB free). Five runs of each,
alternated base, head. Medians, then min..max, in microseconds (edit rows in ms).

| row | base median | base min..max | head median | head min..max | head/base |
|---|---|---|---|---|---|
| audio Gain | 0.925 | 0.839..1.059 | 1.034 | 0.792..1.291 | 1.118 |
| audio Reverb | 17.830 | 16.254..19.591 | 21.299 | 15.561..37.259 | 1.195 |
| audio BandFilter | 13.979 | 13.225..15.136 | 8.350 | 7.871..11.591 | 0.597 |
| audio Filter | 2.219 | 2.004..2.737 | 2.813 | 2.021..3.466 | 1.268 |
| audio Delay | 1.963 | 1.817..2.213 | 2.038 | 1.783..3.108 | 1.038 |
| audio Limiter | 2.337 | 2.119..2.585 | 2.624 | 2.403..3.459 | 1.123 |
| audio FreqShift | 1.881 | 1.628..2.160 | 2.056 | 1.778..2.649 | 1.093 |
| audio Osc | 1.805 | 1.778..2.267 | 2.131 | 1.594..2.915 | 1.181 |
| audio ToneA (control) | 16.343 | 16.158..16.392 | 17.976 | 16.268..19.915 | 1.100 |
| audio ToneB (control, +5 %) | 17.328 | 17.312..17.811 | 18.451 | 17.908..19.467 | 1.065 |
| signal Math | 258.121 | 251.607..268.616 | 253.995 | 243.711..256.676 | 0.984 |
| signal Filter | 13772.262 | 11524.263..14536.868 | 11995.435 | 11417.110..12380.643 | 0.871 |
| signal Fft | 534.418 | 517.687..598.263 | 537.483 | 508.973..556.414 | 1.006 |
| signal Psd | 366.376 | 323.297..375.822 | 322.612 | 316.239..349.962 | 0.881 |
| signal SpinA (control) | 4203.445 | 4109.347..4314.409 | 4229.424 | 4111.697..4400.332 | 1.006 |
| signal SpinB (control, +5 %) | 4444.515 | 4372.748..4658.529 | 4529.727 | 4435.839..4691.228 | 1.019 |
| edit signal, ms | 818.9 | 803.5..952.7 | 407.6 | 368.6..451.8 | 0.498 |
| edit audio, ms | 315.7 | 267.3..367.6 | 182.3 | 166.7..236.5 | 0.577 |

The control, B/A for each run: signal base 1.078, 1.064, 1.043, 1.080, 1.058; signal head 1.053,
1.066, 1.084, 1.071, 1.072; audio base 1.059, 1.068, 1.087, 1.071, 1.067; audio head 1.101,
1.047, 0.978, 1.019, 1.026. So on this machine the signal rows resolve about 5 %, and the audio
rows of the head do not (one head run puts the +5 % node below the other).

What this says, and no more:

- The edit of a node file to its first output is about half the time on the head (signal
  819 to 408 ms, audio 316 to 182 ms, medians; the ranges do not overlap). The base runs a
  `cargo build` of a generated crate and links a cdylib; the head runs one `rustc` call and the
  loader. Both have a warm runtime (the base its warm cargo target, the head its runtime build).
- Signal rows: Math, Fft and the control are within the control's spread. Filter (0.871) and Psd
  (0.881) are faster on the head in medians; the ranges of Filter overlap (base min 11524).
- Audio rows: BandFilter is 0.597 in this round and 0.526 in a first round (discarded for the
  rest, see below), with ranges that do not overlap in either. The other audio rows moved by 4 %
  to 27 % in either direction between the two rounds, and the head's control does not resolve
  5 %, so they are not a result. The cause of the BandFilter difference is not known; a
  hypothesis only: the code generation of a node in one rustc call with 16 codegen units and
  an incremental directory, against the base's cargo release profile of the generated crate.
- A first round of five runs each way was discarded: a cargo build of mine that I had stopped
  went on in the background (it did not stop with its shell) and loaded the machine during it.

### CI runners (Windows x64, macOS Arm, macOS Intel, Linux), release profile

Release profile, rustc 1.100.1, both trees built on one runner, 5 runs each way alternated.
Medians, min..max, microseconds (edit rows ms).

**Linux (ubuntu-latest), job 151880318755 (head 83ca639):**

| row | base median | base min..max | head median | head min..max | head/base |
|---|---|---|---|---|---|
| audio Gain | 1.107 | 1.045..1.149 | 1.075 | 0.946..1.152 | 0.971 |
| audio Reverb | 27.686 | 27.619..29.664 | 28.815 | 24.340..29.445 | 1.041 |
| audio BandFilter | 9.297 | 9.252..9.536 | 9.229 | 9.184..9.292 | 0.993 |
| audio Filter | 2.797 | 2.744..2.937 | 2.773 | 2.688..2.784 | 0.991 |
| audio Delay | 2.125 | 2.103..2.192 | 2.014 | 1.960..2.078 | 0.948 |
| audio Limiter | 2.336 | 2.308..2.376 | 2.277 | 2.181..2.296 | 0.975 |
| audio FreqShift | 2.427 | 2.379..2.663 | 2.331 | 2.224..2.362 | 0.960 |
| audio Osc | 1.621 | 1.588..1.765 | 1.642 | 1.606..1.665 | 1.013 |
| signal Math | 233.735 | 225.693..234.317 | 212.344 | 211.212..217.171 | 0.908 |
| signal Filter | 14469.385 | 14305.445..14598.545 | 12970.680 | 11155.236..13096.165 | 0.896 |
| signal Fft | 375.234 | 363.347..406.571 | 367.063 | 348.946..376.005 | 0.978 |
| signal Psd | 266.323 | 255.049..311.360 | 229.509 | 225.750..245.072 | 0.862 |
| edit signal, ms | 479.5 | 475.6..530.6 | 329.3 | 327.3..330.2 | 0.687 |
| edit audio, ms | 214.2 | 206.6..218.1 | 138.0 | 135.2..143.3 | 0.644 |

Control B/A per run: audio base 1.045, 1.044, 1.046, 1.060, 1.050; audio head 1.057, 1.044,
1.048, 1.053, 1.032; signal base 1.050, 1.057, 1.054, 1.053, 1.059; signal head 1.065, 1.059,
1.051, 1.062, 1.068. Here the control resolves 5 % in both planes.

**Linux (ubuntu-latest), job 151907347888 (head cf0cabb), the same probe again:**

| row | base median | base min..max | head median | head min..max | head/base |
|---|---|---|---|---|---|
| audio Gain | 0.909 | 0.893..1.006 | 0.967 | 0.880..1.043 | 1.064 |
| audio Reverb | 25.018 | 24.562..25.662 | 24.798 | 24.276..25.176 | 0.991 |
| audio BandFilter | 8.602 | 8.457..8.671 | 8.620 | 8.364..8.784 | 1.002 |
| audio Filter | 2.688 | 2.623..2.741 | 2.736 | 2.633..2.778 | 1.018 |
| audio Delay | 2.410 | 2.284..2.464 | 2.352 | 2.190..4.066 | 0.976 |
| audio Limiter | 2.203 | 2.140..2.256 | 2.215 | 2.138..2.274 | 1.005 |
| audio FreqShift | 2.041 | 2.013..2.137 | 1.963 | 1.822..2.010 | 0.962 |
| audio Osc | 1.505 | 1.499..1.589 | 1.316 | 1.197..1.459 | 0.874 |
| signal Math | 246.413 | 237.116..263.228 | 221.147 | 218.287..224.717 | 0.897 |
| signal Filter | 12610.321 | 12536.219..12706.175 | 10798.542 | 10088.042..10910.775 | 0.856 |
| signal Fft | 397.587 | 395.095..438.578 | 384.528 | 380.065..403.681 | 0.967 |
| signal Psd | 291.872 | 276.682..301.635 | 259.508 | 253.535..261.756 | 0.889 |
| edit signal, ms | 437.6 | 434.0..485.4 | 286.0 | 283.2..288.4 | 0.654 |
| edit audio, ms | 185.6 | 180.6..187.7 | 119.3 | 119.0..120.8 | 0.643 |

Control B/A per run: audio base 1.026, 1.019, 1.037, 1.015, 1.038; audio head 1.035, 1.007,
1.028, 1.037, 1.042; signal base 1.241, 1.076, 1.199, 1.067, 1.072; signal head 0.963, 1.078,
1.068, 1.167, 1.060. In this job the control does not resolve 5 % (audio about 3 %, signal from
0.96 to 1.24), so its rows are weaker evidence than the first job's.

**Linux (ubuntu-latest), job 151932198980 (head 687dd8b), the same probe a third time:**

| row | base median | base min..max | head median | head min..max | head/base |
|---|---|---|---|---|---|
| audio Gain | 1.181 | 0.984..1.261 | 1.168 | 1.089..1.209 | 0.989 |
| audio Reverb | 29.700 | 27.575..33.182 | 29.279 | 26.124..31.447 | 0.986 |
| audio BandFilter | 10.463 | 9.449..11.044 | 9.983 | 9.268..11.063 | 0.954 |
| audio Filter | 3.173 | 2.873..3.425 | 2.995 | 2.756..3.314 | 0.944 |
| audio Delay | 2.446 | 2.189..2.540 | 2.246 | 2.120..2.423 | 0.918 |
| audio Limiter | 2.618 | 2.328..2.775 | 2.468 | 2.301..2.737 | 0.943 |
| audio FreqShift | 2.730 | 2.458..2.900 | 2.562 | 2.241..2.726 | 0.938 |
| audio Osc | 1.923 | 1.835..2.079 | 1.839 | 1.602..1.958 | 0.956 |
| signal Math | 266.651 | 253.991..272.770 | 247.612 | 244.597..257.397 | 0.929 |
| signal Filter | 14929.275 | 14638.050..15006.336 | 13287.042 | 13093.817..13423.826 | 0.890 |
| signal Fft | 424.638 | 413.191..431.768 | 392.439 | 382.504..401.502 | 0.924 |
| signal Psd | 298.519 | 291.027..322.174 | 267.993 | 252.218..299.750 | 0.898 |
| edit signal, ms | 534.6 | 477.3..631.2 | 379.1 | 328.7..381.6 | 0.709 |
| edit audio, ms | 218.8 | 218.4..240.8 | 154.8 | 139.3..175.9 | 0.707 |

Control B/A per run: audio base 1.067, 1.043, 1.041, 1.044, 0.993; audio head 1.054, 1.045,
1.040, 1.047, 1.051; signal base 1.058, 1.056, 1.050, 1.044, 1.044; signal head 1.057, 1.050,
1.052, 1.057, 1.059. The signal control resolves 5 %; the audio control of the base has one run
at 0.993. The audio controls themselves are 0.95 head/base here (ToneA 0.949, ToneB 0.955), so
in this job the head's audio rows are lower by about the same as a node the change does not
touch: the runner, not the object path.

What the three Linux jobs say together:

- Signal Math, Filter and Psd are faster on the head in all three jobs (0.86 to 0.93); Filter's
  ranges do not overlap in any job, Math's and Psd's overlap in the third only. Fft is 0.978, 0.967 and
  0.924. The signal controls are 0.99 to 1.00 head/base in jobs 1 and 3, so this is not the
  runner. The cause is not known (hypothesis: the code
  generation of one rustc call with 16 codegen units against the base's release profile of a
  generated crate).
- Audio Gain, Reverb, BandFilter and the heaviest audio node (Reverb) are within 7 % in all
  three jobs, in either direction, with ranges that overlap; no audio row is slower in more than
  one job. BandFilter, 0.60 on this machine in the dev profile, is 0.99, 1.00 and 0.95 in
  release. Osc is 1.013, 0.874 and 0.956: not a result.
- Edit to first output: signal 0.687, 0.654, 0.709; audio 0.644, 0.643, 0.707; ranges disjoint
  in each job.

**Windows x64:** job 151981299133 (run 49381560112, head 603f57c), rustc 1.100.1, release:

| row | base median | base min..max | head median | head min..max | head/base |
|---|---|---|---|---|---|
| audio Gain | 1.411 | 1.382..1.419 | 1.429 | 1.386..1.456 | 1.013 |
| audio Reverb | 35.640 | 35.367..37.133 | 36.428 | 36.117..36.958 | 1.022 |
| audio BandFilter | 11.506 | 11.441..11.582 | 11.537 | 11.448..11.732 | 1.003 |
| audio Filter | 3.320 | 3.285..3.345 | 3.348 | 3.300..3.465 | 1.008 |
| audio Delay | 2.316 | 2.286..2.369 | 2.294 | 2.265..2.324 | 0.991 |
| audio Limiter | 3.277 | 3.242..3.301 | 3.260 | 3.234..3.353 | 0.995 |
| audio FreqShift | 2.899 | 2.846..2.990 | 2.883 | 2.829..2.936 | 0.994 |
| audio Osc | 2.286 | 2.253..2.361 | 2.321 | 2.272..2.354 | 1.015 |
| signal Math | 369.200 | 366.700..376.800 | 365.800 | 356.100..373.500 | 0.991 |
| signal Filter | 17516.900 | 17480.200..17542.100 | 17083.000 | 17019.600..17282.600 | 0.975 |
| signal Fft | 1034.800 | 998.300..1059.900 | 1004.500 | 982.700..1034.800 | 0.971 |
| signal Psd | 835.700 | 818.300..858.300 | 832.700 | 781.300..856.200 | 0.996 |
| edit signal, ms | 1175.4 | 1163.1..1227.6 | 755.7 | 731.6..786.2 | 0.643 |
| edit audio, ms | 662.9 | 645.7..684.1 | 361.3 | 347.1..368.7 | 0.545 |

Control B/A per run: audio base 1.036, 1.036, 1.038, 1.041, 1.068; audio head 1.036, 1.042,
1.038, 1.042, 1.038; signal base 1.061, 1.059, 1.058, 1.056, 1.063; signal head 1.055, 1.054,
1.052, 1.050, 1.051. The signal control resolves 5 %; the audio control about 4 %.

On Windows x64 every run row is within 3 % of the base (Reverb 1.022, ranges overlap; signal
Filter 0.975 with disjoint ranges); no row is slower beyond the control. The signal gain seen on
Linux (0.86 to 0.93) is not there on Windows. Edit to first output: signal 0.643, audio 0.545,
ranges disjoint.

Three earlier Windows jobs had no rows (151907348029, 151932198807, 151949264152): the example
did not start, in the base and the head alike. ldd in job 151966577519 named the cause:
`python314t.dll => not found` (goofi-cli stages the interpreter DLL for the debug profile it is
built in, and the release profile directory had none). 603f57c copies the interpreter's DLL
beside each example; job 151981299133 then printed 190 rows. A defect of the probe, not of goofi.

**macOS Arm and macOS Intel:** the speed jobs stayed queued (runs 49353340143, 49360881607); no
rows.

## 6. What a user of today's main loses or gains (task 6)

Measured or read here; each line says which.

- **Edit to first output (gain, measured here):** about half the time for a signal and an
  audio node (table above). The first node build of a process also builds the runtime library
  once with cargo: a no-op when the runtime is built, a full `cargo build --release -p
  goofi-rt` the first time on a machine (that first build was not timed on its own here; it ran
  inside the bridge build).
- **A crate outside the SDK (same, read from code):** as today, a node may name only the SDK
  and its engine's allowed crates (`rustfft`, `realfft`, `libm` for signal, `libm` for audio
  and graphics). Today they are compiled into each node; now they are rlibs of the runtime build
  and the code is in the runtime library or monomorphised in the node. A crate the runtime does
  not hold cannot be added by a node file, as today.
- **Panic (same, measured in part):** a panic in a node unwinds to the SDK's `catch_unwind` as
  before; the situations that panic in a node (`--test audio`, Stillborn and Unready) ran here
  only to the first Python failure, so the panic path of the head is not proven on this machine
  (see "Not verified"). CI rows: on CI Linux the head passed `--test audio` (3 passed), whose nodes Trap, Stillborn and Unready panic (log lines "panicked at .../nodes_audio/Stillborn.rs"), job 151880318805; and the shipped AudioIn situation "without a panic" is ok there. So the panic path of an audio node through the objects is proven on Linux; not on Windows or macOS.
- **Crash (same):** a node built after boot of the signal and graphics engines runs in the hosted
  child as before; a crash there ends the child, not goofi. An audio node and a shipped node run
  in process as before.
- **Reload (same, read from code):** an edit makes a new image under a new key and the new
  instance uses it; the old image stays mapped for the life of the process, as the old cdylib
  stayed loaded. Memory per edit stays, as today.
- **Debugger (loss, read from code):** a node is no longer a library the system loader knows,
  so a debugger and a profiler do not see its symbols or its source lines (the objects are
  built with `-C debuginfo=0` as the cdylib was, so line tables were not there before either; a
  backtrace of a node frame had the library's exported symbols, and now has an address in an
  anonymous mapping). The loader has no debugger interface in this cut.
- **Toolchain (change, read from code):** the runtime library and the nodes must come from the
  same toolchain. A goofi built with one rustc and a PATH rustc of another version refuses to
  build a new node, with a text that says so.
- **Capabilities (change):** the grant keeps today's behaviour for every shipped node (all 85
  load; measured). A node file that installs a panic hook, changes the environment or exits the
  process is refused by the loader, because no grant holds those classes (read from
  `objload::caps`; not tested in goofi here); today it loaded.
- **Disk (gain, measured here):** 85 object sets, 22.9 MB in all, and one runtime library of
  6.1 MB (`libgoofi_rt.so`, `ls -la`); not compared with the base's 85 cdylibs (not measured).

## 7. Open points

- **The image as the build's `Ready`.** goofi keeps every image for the life of the process (as
  it kept every node library). The loader can drop an image; goofi does not yet tie an image to
  the instances of one build, so an edit-heavy session grows by one image per edit, as today.
- **Windows on Arm.** goofi-init of the base fails on `windows-11-arm` (python-rtmidi: the
  linker does not read the Arm `python314t.dll`; job 151832285085, run 49339993614, step
  "./.github/actions/setup"). Neither variant provisions there, so no situation or speed row on
  Windows on Arm. This is a defect of provisioning on main, not of the object path.
- **macOS Intel.** goofi-init fails on `macos-15-intel` while it builds `llvmlite` for `antropy`
  (job 151832284529, step "./.github/actions/setup", head). The situations and speed jobs of macOS Intel stayed queued in the later runs; no result.
- **The setup action's cache key** (`.github/actions/setup`, not my path) hashes
  `backend/**/*-sdk/**` and `backend/goofi-build/**`, not `backend/goofi-rt/**`. A change of the
  runtime crate alone restores an old tree; the content keys inside (the tag) make it a miss, so
  this costs a build, not a wrong answer. The owner of `.github/actions` may add the path.
- **The study tree as a dependency.** `goofi-build` depends on `.github/sac-probe/objnode/objload`
  and `buildstep` by path, and embeds `objload/src/places.rs`. A change in that tree by its
  owner changes goofi. Before the study ends, both crates move into `backend/`.
- **A cargo target shared by two checkouts.** Cargo gives a path crate the same unit hash in two
  checkouts of one workspace, so two goofi trees must not share `CARGO_TARGET_DIR`; one tree's
  build script output then answers the other's (seen here: the base's embedded SDK list in the
  head's build). Not a defect of goofi; a rule for whoever runs an A/B.

## 8. Not verified

- The situations on Windows x64, macOS Arm and macOS Intel, and the browser suite: Windows x64 only to the stuck Python test that stops base and head alike (section 4); macOS Arm and Intel not run (queued); the browser suite ran once (job 151880317918, success).
- Speed on the CI runners: macOS Arm and Intel (queued, no rows); the second Linux job, whose control did not resolve 5 %; Windows on Arm (no provisioning). Windows x64 is one job of 5 runs each way.
- The release profile on this machine (dev profile only, see 5).
- The panic path of a node on the head on this machine: `--test audio` stopped at the first
  Python failure (no numpy here, see below) before its panic steps.
- Python situations on this machine: this checkout is not provisioned with goofi-init (it would
  write `.cargo/config.toml` into the shared checkout and install the bundles' packages). 12 of
  57 situations of `nodes:: plugins:: children:: transport:: session:: running::` failed here,
  each with "no python with goofi + numpy found" or `ModuleNotFoundError: numpy`; 45 passed.
  `--test cli`, `--test agent`, `--test shipped` passed here (after the fix of `ensure`).
- `cargo test --workspace --no-fail-fast` in full on this machine: not run (memory, and the
  Python provisioning above); the CI rows are the evidence.
- The code generation cause of the BandFilter row.
- rustc 1.100.1 for the whole goofi build here: only the runtime build and one node compile ran
  with it (the dependency path defect).

Installed on this machine for this work: `libjack-jackd2-dev` (apt; jack-sys needs `jack.pc`),
and a uv Python 3.14.6 free-threaded interpreter (for `PYO3_PYTHON`). Removed at the end:
`/dev/shm/r16i`.

## 9. Proposed text for `roadmap/distribution.md`

> **Native nodes as objects (round 16, integration).** goofi builds a Rust node with one
> `rustc --emit=obj` call against the SDK rlibs of one runtime library (`goofi-rt`: std, the
> SDK, rustfft, realfft, libm), which cargo builds once per toolchain, and links the objects in
> memory with `objload`. No library of a node is made. All 85 shipped Rust nodes build, link and
> describe themselves (situation `nodes::every_shipped_rust_node_...`); none asks a class
> outside `Caps::grantable()`, and none takes thread-local arena bytes. The edit of a node file
> to its first output is about half today's time on Linux (signal 819 to 408 ms, audio 316 to
> 182 ms, medians of 5). In release on CI Linux (three jobs, 5 runs each way) signal Math, Filter and Psd are 7 to 14 % faster and Fft 2 to 8 % faster; the audio rows (Gain, Reverb, BandFilter and others) are within 7 % in either direction with overlapping ranges; edit to first output is 0.64 to 0.71 of the base. On Windows x64 (one job) every run row is within 3 % of the base and edit to first output is 0.55 to 0.64. In a release layout the runtime library is a file beside the program (`rt/<tag>/`, signed with it); goofi loads it from there and writes none (1747d7f); the release build must still copy it there.
> Decided: one runtime library per process, selected by its build tag; a node built for another
> tag is refused. The describe text has a cell for each node. Remaining: the image as the
> build's `Ready` (drop on edit); `objload` and `buildstep` move into `backend/`; provisioning
> on Windows on Arm and macOS Intel (goofi-init fails there on main); the debugger view of a
> node (no symbols for a debugger today); the release build copies `rt/<tag>/` beside the
> program and signs it; a first runtime build on a fresh machine stopped twice in four at cargo's
> `rustc -` probe (cause not known).
