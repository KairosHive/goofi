# goofi

goofi is a real-time node-based platform for biosignals, audio, and graphics. Users build
patches in a browser. The backend is Rust; the frontend is SvelteKit.

Use ASD-STE100 Simplified Technical English. Read the code for implementation details.

If a message gives you explicit directions, there are only three allowed actions:
1. Explain why the directions are incorrect or cannot be followed.
2. Request clarification if the directions are ambiguous.
3. Execute the directions.

Do not build a different design that you prefer. If you think the request is wrong, say so first.
Scope is exact: "push" is not "force-push", "remove these two" is two, and a fix for one symptom
does not authorize a change to a shared rule.

## Principles

1. **One capability interface.** UI, CLI, MCP, scripts, and tests use the same op vocabulary.
   Device and client differences belong in presentation, not separate behavior paths.
2. **One state owner.** Derive values from their source or project them one way. No mirrored
   state, duplicate counters, or caches that must be kept in sync manually.
3. **Decide from settled state.** Apply a batch before scheduling work, broadcasting changes,
   or changing resource ownership. Intermediate mutations must not cause independent decisions.
4. **Smallest coherent design.** Delete obsolete paths and share rules that must agree. Prefer
   clear code to explanation; comments explain exceptions, and docstrings state purpose.
5. **Fix the cause.** Trace callers and boundaries before changing a subsystem. Use types and
   shared schemas to prevent invalid states; report real boundary failures without panics.
   A structural refactor is appropriate when it removes a class of errors.

## Pre-launch policy

goofi has no production users or data. Revisit this policy before the first production release.

- Remove obsolete code, schemas, APIs, configuration, and aliases directly. Add no compatibility
  shims, dual-read or dual-write paths, or backfills unless the user asks for them.
- Internal interfaces are not contracts. A rename, schema field, wire format or shared rule
  changes in one commit with every reader: callers, tests, e2e helpers, generated frontend files,
  README, skills and roadmap. Search for the old form before you commit.
- Development and test data are disposable.

## How we work

- State a number or a result only from tool output you read in this session. A measurement that
  returns zero or nothing has failed. Label an estimate as an estimate. Say what you did not
  verify: a subagent report, a CI run you did not watch, a platform you could not run.
- A cause is a hypothesis until a fixture fails on the broken variant and passes on the fix.
  One probe run is not evidence; run five each way.
- A test failure is a defect. Do not call it a flake, load noise or pre-existing without that proof.
- When a test or guard fails, fix the code or the fixture. Never widen the assertion to pass.
- Run the relevant checks before you commit. Builds and clippy must be warning-free; fix warnings
  rather than suppress them. Report failures and skipped checks.
- Verify audit findings against real callers and upstream guards. Review again after fixes;
  stop when no substantive findings remain.
- Commit at tested checkpoints with a `Co-Authored-By:` trailer naming the model used. Match local
  style; do not reformat unrelated code. Rust uses four spaces; frontend code uses tabs and single
  quotes. Do not run Prettier.
- `roadmap/` holds one file per open feature: decisions and remaining work only. Remove shipped
  parts when they land.

## Shared checkout

Several sessions work in one checkout of `main`. A change you did not make is someone's work.

- Create branches or worktrees only when asked. Never force-push.
- Stage by path. Never use `commit -a`, `stash`, `checkout --`, `restore` or `reset` on tracked
  files. Read a diff before you discard it.
- Stop only processes you started, by pid. Never `pkill` by name or by `-f` pattern.
- When the harness or a reviewer denies a command, do not reach the same effect by another route.
  Report the denial and wait.

## Architecture

- One binary serves the app and acts as its CLI (`goofi help`). It prints the URL without opening
  a browser; `--headless` serves only the API; `--mcp` mounts `/mcp`, off by default. A checkout
  builds with `cargo`, `npm` and `uv` from PATH. A distribution is one
  directory (`layout::Dist`): the program, `rustc` with `rust-lld` and the standard library, the
  SDK crates, `uv`, the goofi wheel, and the node bundles with the runtime library
  and the libraries of their Rust nodes. It needs and runs no cargo, rustc, uv,
  Python, node, npm or git of the machine. It holds only what goofi cannot make or fetch again,
  and no start writes into it: what goofi makes (the Python installs and environments, bytecode,
  every cache) is in the home's runtime, made at a start and never at an install, and made again
  when it is gone. Its `uv` fetches the two Pythons at the first start in a home and numpy at the
  first start of a version: that start needs the network, and a start after it needs none.
  Windows runs under Smart App Control only code with a signature that it trusts. So there the
  Pythons are the Python Software Foundation's own builds (`goofi_build::python::foundation`),
  numpy is a wheel of the distribution, and a release that signs does so for every file of the
  distribution that Windows loads. Another Python package is its maker's: Windows runs it or
  blocks it, and goofi signs none.
  It is a build target, not a command: `goofi-dist <dir> [<sign>...]`, a second program of the
  same cargo build, writes the release files, which are the distribution as one archive and
  `version`, and signs the code in it with the command `<sign>`.
  `install.sh` installs, updates and removes, the same on the three systems. It takes no
  option: it shows one screen, whose rows a person chooses at a terminal. With no terminal it
  prints the same rows and ends, and the same command runs an action that
  `GOOFI_INSTALLER_MODE` names, with one variable for each setting. It unpacks the archive,
  puts its directory on the PATH of new
  terminals, and writes the home of this goofi beside the program. It starts
  nothing of goofi. The release workflow publishes those files for a tag on main. Its gates are
  `tests/dist.sh` and, on Windows, `tests/sac.ps1`: goofi under an enforced policy of Smart App
  Control.
- The manager owns the graph and document. Browser documents are read-only replicas, updated with
  versioned path operations (`put`, `del`). The patch is a value: a write copies the one record it
  touches, a settle reads what a batch changed off the two snapshots, and the document is patched
  per changed record. One history of snapshots serves every client: a write pushes the snapshot
  from before it, undo and redo swap one in, a preview publishes without pushing.
- Signal nodes schedule themselves; audio and graphics have their own clocks. Node processing
  does not run under the graph lock. Cross-engine transport is latest-wins shared memory.
- The audio engine's clock is one output device: a sound card, or `browser`, a paced clock with no
  card whose mix `/audio` sends to every browser as Opus or PCM.
- Params have one active source: constant or expression. Values use `/params/<node>`; errors use
  `/control`. Viewer demand must not change engine scheduling.
- The state machines and the timeline are one snapshot root, stepped by one thread
  (`goofi-machines`) on the clock's position. A record there (a machine, a state, an attribute,
  a playhead, a track) is keyed by a minted id and its name is an attribute: an op takes either,
  and a rename moves the name and nothing of the run. A machine and a track each own a group of
  variables; a machine's holds `<playhead>_<element>` for each of its playheads, so a playhead's
  name is its machine's alone. A track's times are beats. A curve track is one functional of `t`,
  `vars.<track>.value`; a note track holds
  the velocities at the position, and is a MIDI port of the audio `MidiIn`
  (`goofi_audio::TrackPorts`). A recording into a track is taken on that thread from the
  track's `input`, a device's group or an expression, and written by one op when it ends.
- Every frame carries engine stamps: the run's `procstart` and `procend`, the node's `index` and
  `ufreq`, the `node` and `slot` it left by, and its `source`: per input slot, the frame held
  there, named by those same five. The immediate inputs only, never the history behind them.
  Stamps are never inherited. Each frame counts in full, including a Buffer window; never infer
  sample overlap.
  Input clearing takes effect after a successful process call and before the next input drain.
- Pitch is Hz on the signal plane and volts per octave on the audio plane (0 V is C4). Scales
  come from `goofi_core::scale`.
- Rust nodes are `.rs` files built against `goofi_sdk`, which has one module for each engine.
  `goofi_build` compiles a node with one `rustc` call against the SDK rlibs, and the toolchain's
  `rust-lld` links it into one library against one runtime library (`goofi_rt`: std, the SDK and
  the crates a node may use), which a checkout's cargo builds from its sources under the profile
  `rt`; a distribution holds the SDK rlibs and runs no cargo. A node's library stays open for the
  life of the process. Linux and macOS open it; on Windows goofi puts it in memory itself
  (`goofi_build::link::mapped`), because Smart App Control lets Windows open no library that was
  made on the machine. A node has no `thread_local!` of its own there. A signal node built after the boot scan runs hosted in `goofi host`, over
  the exchange a Python node's child uses; audio opens its library in-process. The
  graphics engine runs `.wgsl` shaders, and Python or Rust nodes: the render thread calls such
  a node at its place in the tick and waits.
- goofi owns two Python environments (`layout::PythonEnv`). `expressions` holds numpy alone: the
  embedded free-threaded interpreter evaluates param expressions in it and runs no node.
  `nodes` holds the goofi wheel and every package a node names, each bundle in its one
  `requirements.txt`: every Python node runs there, in a child of its own. `goofi_build::python`
  is the one code that makes, fills, lists and wipes an environment, through `uv`; a build, a
  start and the `env` ops call it, and an `env` op runs with no goofi running. An environment
  is where its variable says (`GOOFI_ENV_EXPRESSIONS`, `GOOFI_ENV_NODES`), else in the runtime,
  and a launch writes each place into its variable for every child.
- A node declares its engine in its own language: a Python class by its base (`goofi.SignalNode`,
  `goofi.GraphicsNode`), a Rust file by the `goofi_sdk` module whose `export!` it spells, and a
  `.wgsl` file is a graphics node. `goofi_runtime::Library` is the one reader of node files: it
  answers each file's declaration in one schema, and an engine registers from that through
  `Engine::register`.
- A node's engine is its clock, not its kinds. A `TEXTURE` slot carries a texture frame on every
  wire, and a node of any engine makes or reads one; between two shaders it is a GPU texture the
  plan carries, and a Python node the tick calls maps it with CUDA where the device shares
  memory. `AUDIO` is the audio engine's alone.
- A `.gfi` patch is an archive of its document and workspace. Recordings are native data files
  with metadata sidecars.
- `goofi_supervisor::layout` owns every path and tool: the home (`~/.goofi`, or the directory
  that `GOOFI_HOME` names, which the program of a distribution sets at its start from what
  the installer wrote beside it; what the user keeps),
  the runtime (what goofi makes at a start: one version's Python environments, bytecode and
  build caches, and for every version the Pythons it fetched and uv's cache of packages;
  `~/.goofi/runtime` for a distribution, `target/goofi-runtime`
  for a checkout), the session, and each
  tool: the distribution's own where the program runs from one (`layout::dist`), else PATH's.
  The shipped node bundles are files (`layout::bundles`), the checkout's or the distribution's:
  the program holds none.
  goofi keeps files in two places, the home and the distribution or checkout, and the patch
  workspace and the session in the temporary directory.
  Nothing else reads a path or tool from the process environment. A checkout's cargo build provisions
  the runtime (`goofi_build::provision`, the build script of `goofi-pymod`): pyo3 compiles from the
  committed `.cargo/pyo3.cfg`, so no step comes before `cargo run`. A start of the program is the one sweep (`session::sweep_runtime`), before
  it reads a cache: every cache of the runtime is `<kind>/<entry>` and its reader dates the entry
  it reads. A distribution keeps what its last run used and no more; a checkout keeps a cache
  entry, cargo's artifacts and the test scratch for thirty days. The Pythons and uv's cache are not swept.
- A session (`goofi_supervisor::session`) owns every ephemeral resource; its lock is the one
  aliveness answer. Children, long-lived threads, scratch paths and devices are minted through
  `goofi_supervisor::{child, worker, scope}`, and listed by `session status`. A child's output
  goes to the process log unless its owner wires a pipe or a file. `AppState::shutdown` is the one
  release order.
- `goofi_agent` is the harness plane, the session's rather than one process's: an instance's
  record lives in the session directory and its views are connections to a loopback socket on the
  process that owns its PTY, so any goofi process — the server for its panel and ops, a Python
  node through `goofi.agent` — spawns, lists, attaches to, types into and stops the
  same instances through one path. Launch options are the config entry's flag templates.
- `goofi_transport` is the data layer: a `Hub` per session hands every end its slot, door or
  queue by a name derived from the graph. Between nodes a slot is one latest-wins cell of `Arc`
  payloads, never a buffer; a queue is bounded, drops its oldest, never blocks its sender, and
  only the recorder reads one. A door is a `goofi_supervisor::timing::Event`. A child (a hosted
  Rust node, a Python subprocess) is called over an exchange: shared-memory mailboxes and a
  loopback doorbell. The bytes of an array or a texture are one `goofi_core::Store`, which crosses
  through a `goofi_core::Carrier`, and `Pool::place` is the one decision of how: a short one in
  the message, a long one as its place in a segment of the sender's `Pool`. A process reuses a segment nobody holds and lets an idle one go. Every process
  reads a frame where it lies; the session's process holds what it reads, and what a child reads
  for as long as the child keeps it. A frame's bytes are read-only: a node copies an input to
  write it. A frame crosses into another engine in one copy at most, made on the node's thread and
  never on an engine's clock: to the GPU as the bytes it is, which a pass there turns into the
  engine's texels; from the GPU as the buffer the device wrote; to the audio thread as the
  resampled frame it plays, handed over whole and handed back. The audio thread writes the blocks
  that others read into a ring, and the node's thread gathers them into one frame. To a Rust node of the same process the carrier is `Local`: a frame of any kind
  crosses as itself.
- `goofi_supervisor::timing` is the one time module: the patch clock (`Time`), and every way
  anything waits, paces or measures (`Event`, `Deadline`, `Pace`, `Grid`, `RateMeter`,
  `sleep_until`, `wait_readable`). Nothing else sleeps in a loop, sets a socket timeout, rounds a
  deadline to a tick or keeps a clock of its own. `Time` has two readings. The run time counts from
  the load and never stops: every stamp, recording and tie reads it, and it is a node's `now`. The
  position plays from the load and can pause, jump, restart at a length (the `clock` variables) and
  loop in a section (`clock set`): an expression's `t`, a functional, the machines and the timeline
  read it. A pause stops the position alone; the engines run on.
- `goofi_supervisor::ready` is how a component is built: compilation and configuration (a node's
  instantiation and `prepare`, a shader's pipeline, a device's open) run through `ready::prepare`
  on a thread of their own, the system keeps running on what it has, and the owner takes the
  `Ready` at its next settle or tick and swaps it in whole. A tick never waits on a build and never
  sees a half-built component; a build that fails or panics is a refusal the owner reports.
- `goofi_record` is the one recorder. An engine publishes an armed output's frames (`Out::Record`,
  a `Data` or a texture's texels) and never touches a file; the manager tells the recorder the
  settled armed set after every settle; a worker per armed stream takes frames off its queue and
  writes the file its kind takes (`.npy`, `.csv`, `.txt`, `.wav`, video) with one sidecar and one
  manifest for all. A take's boundary is an instant for a measured timeline and the audio
  clock's block for the derived one.
- `plugins/` holds plugins as source, loaded from `~/.goofi/plugins/<id>`; `sdk/README.md` is the
  plugin interface. `skills/` holds agent guides, embedded at build, seeded into a patch's
  workspace when it has none, and served with the orientation by the `guide` ops.
- The app targets one user on localhost or a trusted LAN. WebSockets have no auth; keep the
  `origin` guard (Sec-Fetch allowlist and Host check). `/dev/*` requires debug mode.
- Support touch, tablet and desktop in both orientations. Navigation must not dirty the patch.
  Keep workspace layout and cable-drag behavior unless a redesign is requested. `panelty` owns
  panel mechanics; change it upstream. UI tokens live in `:root`; panels size by container
  queries; UI primitives do not import stores.
- A cargo build after a Python API change builds and installs the wheel. Do not canonicalize
  venv interpreter paths.

## Node authoring

- Write a node in Rust against `goofi_sdk`. Use Python only when the algorithm is too complex
  to port and an efficient Python package already implements it.
- The main param group holds every primary configuration option of the node; auxiliary params go
  in other groups. Part a group into sections by meaning (the Python list-of-dicts form, the Rust
  `section` index), so every primary param fits in the main group.
- Give every param the range its values can take, and a short, clear doc.
- Set `show` so a param appears only when the configuration makes it relevant: a mode's own
  params show under that mode and nowhere else.

## Tests

- Test observable behavior through the public interface. All Rust tests live in `goofi-tests` as
  named situations; extend the situation that owns a surface, with a fixture that reproduces the
  failure. Use Playwright for socket integration, layout and gestures, and typecheck for Svelte.
- A test asserts the state reached, never how fast: no rate floors, latency ceilings or sleeps.
  Poll against the harness `WAIT`. No test simulates load, opens audio hardware or native windows.
- CI is a quick validation, not a second development loop: one job per gate on a runner of its
  own (the situations, the browser suite, each platform that can answer differently), one cargo
  build per job under one target selection, and every job under ten minutes. A test that only
  fails beside another suite's load, or that proves a node or a library detail, is cut.

```sh
cargo run                        # the one command: the build provisions, then goofi starts
cargo build --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --no-fail-fast
npm --prefix frontend run check
npm --prefix frontend run test
cd tests/e2e && npm install && npx playwright install chromium && npm run e2e
target/debug/goofi-dist <dir> && tests/dist.sh <dir>   # the release files and their gate
```

Situations share the binary `tests/all` (`cargo test -p goofi-tests <situation>::`). Situations that
set process-wide environment have their own (`--test <situation>`).
