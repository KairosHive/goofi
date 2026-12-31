# Audit of goofi, 2026-12-31

This directory holds the result of one audit of the whole repository at commit `9022b0e`: the
backend crates, the frontend, the node bundles, the tests, the docs and the shipped plugins.
It lists defects, duplication, missing or needless abstraction, dead code, inconsistent patterns,
UX misalignment, and drift in tests and docs. It does not repeat `roadmap/audit.md` or
`roadmap/ui-patterns.md`: an item that those files list is left out.

Nothing in the code was changed. Each finding is a lead for a decision, not a decision.

## Method

- The code was cut into 38 units, so that each tracked source file belongs to one unit. One
  auditor read each unit completely. The graph manager had two auditors, one for defects and one
  for design. Three units had a design auditor and a defect auditor for a reason of schedule.
- 14 more auditors each searched the whole repository one way: Rust duplication across crates,
  the Architecture rules of `AGENTS.md`, dead Rust code, failure reporting, locks and threads, the
  trust boundary, the three engines side by side, the wire contract, the frontend rules, frontend
  duplication, the user flows, the two state principles, shared node code, and the op vocabulary.
- A second agent then tried to refute each finding against the code: the callers, the upstream
  guards, the tests, and `roadmap/`. For a defect it had to write the trigger step by step. Its
  verdict is confirmed, corrected (the statement in the entry is then the verifier's), refuted, or
  tracked.
- Two findings for one site from two auditors are merged into one entry with both ids.

## What the verification is, and what it is not

- A finding is verified by reading. No finding has a fixture that fails on the broken variant.
  By the rule of `AGENTS.md`, each cause is a hypothesis until it has one.
- The verifiers refuted or found tracked about 6% of the findings. That rate is low. Read a
  medium or low entry as a lead that one reader checked, not as a proven fact.
- The auditors and the verifiers ran on a smaller model than the session model. The first run on the session model stopped
  at an account usage limit after 3 of 69 auditors, and the plan was cut: one auditor for a unit
  where two were planned, no sweep for touch and accessibility, no completeness critic, no gap
  probes, no second pass.
- The session model checked ten findings against the code by hand, six of them high: the reducer
  lock order (`reducer.rs:529`), the origin guard (`origin.rs:41`), the vector element sources
  (`goofi-graph/src/lib.rs:3792`), `Threshold` hysteresis, the slot-click add on a multi input
  (`NodeEditorPanel.svelte:1099`), the non-default filter (`paramFilters.ts:40`), the CI warning
  gate (`setup/action.yml:121`), the machine seed (`machine.rs:1275`), the text recording escape
  (`stream.rs:262`), and `help <group>`, which was also run. All ten hold as the entries state them.
- A second, independent check on the session model tried to refute the 38 other findings that
  the first verifier rated high: 27 by reading, 11 with a standalone calculation also. All 38
  hold, some with a correction that the entry states. It rates 5 of them high, 31 medium and 2 low, so
  the first verifiers rated severity too high. This report uses the second severity where one
  exists. Expect the same inflation in the medium entries, which had no second check.
- The line estimates are estimates. No fix was written.
- Not examined: behaviour on Windows and macOS, real audio devices, a hardware GPU, and the
  Python packages behind the nodes.

## Baseline of the gates

Measured in this session on a 4-core Linux container, from the logs of each command.

| Gate | Result |
|---|---|
| `cargo run -p goofi-init` | passed, 123 s |
| `cargo build --workspace` with the CI target selection | passed, no warning line |
| `cargo clippy --workspace --all-targets -- -D warnings` | passed |
| `GOOFI_BOOT_ONLY=1 target/debug/goofi --headless` | passed |
| `cargo test` with the six CI test binaries, 4 threads | 93 passed, 0 failed |
| `npm --prefix frontend run test` | 35 files, 262 tests passed |
| `npm --prefix frontend run check` | 0 errors, 148 warnings in 43 files |

Not run: the Playwright suite, and the Windows and macOS jobs.

One finding comes from the baseline itself. No lockfile ships, so a fresh `npm install` resolved
`svelte` 5.64.0, and `svelte-check` reports 148 deprecation warnings: 70 for `class:` directives,
54 for `{@const}` in runes mode, 24 for `use:` actions. The command exits 0, so the CI step
`npm run check` does not fail on them. `AGENTS.md` asks for warning-free builds.

## Totals

The auditors reported 1563 findings. The verifiers confirmed 1199, corrected 269, refuted 75 and found 20 already in `roadmap/`. Refuted and tracked findings are not in this report. 142 findings were a second report of the same site and are merged. 1326 findings remain: 8 high, 486 medium, 832 low.

The estimated net size change of all fixes is -6578 lines: -11042 removed and +4464 added. Each number is an estimate by a verifier, not a measurement. A few node-bundle and test items make most of the removal.

| Area | File | Findings | Defects | Structure | Consistency and UX | Tests and docs | High | Est. lines |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| Graph, document, machines and timeline | [graph.md](graph.md) | 107 | 51 | 39 | 13 | 4 | 2 | -106 |
| Bridge: server, ops and surfaces | [bridge.md](bridge.md) | 113 | 53 | 29 | 23 | 8 | 1 | +152 |
| Core data model, SDK, codec, transport, runtime and Python module | [core.md](core.md) | 82 | 39 | 27 | 11 | 5 | 0 | -158 |
| Supervisor, agent harness, init, CLI and window | [platform.md](platform.md) | 55 | 31 | 14 | 8 | 2 | 0 | +57 |
| Audio engine | [audio.md](audio.md) | 65 | 41 | 17 | 5 | 2 | 0 | +110 |
| Graphics engine and recorder | [graphics-record.md](graphics-record.md) | 41 | 19 | 16 | 6 | 0 | 0 | +68 |
| Frontend: node editor and inspector | [fe-editor.md](fe-editor.md) | 81 | 30 | 27 | 22 | 2 | 1 | -62 |
| Frontend: panels, machine and timeline | [fe-panels.md](fe-panels.md) | 122 | 55 | 27 | 38 | 2 | 0 | +76 |
| Frontend: stores, replica, API and viewers | [fe-state.md](fe-state.md) | 75 | 33 | 18 | 21 | 3 | 0 | -60 |
| Frontend: UI primitives, shell and styles | [fe-ui.md](fe-ui.md) | 47 | 19 | 6 | 20 | 2 | 0 | +10 |
| Node bundles | [nodes.md](nodes.md) | 290 | 126 | 68 | 69 | 27 | 2 | -4315 |
| Rust situations and browser suite | [tests.md](tests.md) | 74 | 15 | 32 | 2 | 25 | 0 | -1281 |
| Docs, plugins, SDK and CI | [docs.md](docs.md) | 30 | 9 | 5 | 3 | 13 | 0 | -10 |
| Cross-cutting: more than one area | [cross.md](cross.md) | 144 | 29 | 54 | 57 | 4 | 2 | -1059 |

Structure is duplication, abstraction, dead code and simplification. A finding from a cross-cutting sweep is in the file of its area when all its sites are in one area, and in `cross.md` when they are not.

## High-severity findings

These are the findings that are high after the second check. A second, independent agent on the
session model tried to refute each finding that the first verifier rated high, and gave its own
severity. The session model read six of them by hand and rated them itself.

- **bug** — `admit` drops every vector element's expression on load and on paste. `backend/goofi-graph/src/lib.rs:3792` — `graph-core-S1` ([graph.md](graph.md))
- **bug** — Grouping a node whose multi input has several outside cables keeps only the last. `backend/goofi-graph/src/lib.rs:2438` — `graph-core-D2` ([graph.md](graph.md))
- **race** — `node snapshot` of a functional slot can deadlock the manager against its reducer. `backend/goofi-bridge/src/reducer.rs:529` — `bridge-server-F1` ([bridge.md](bridge.md))
- **bug** — Flow's click-connect is on: two slot clicks at different times make an unwanted cable. `frontend/src/lib/editor/FlowCanvas.svelte:139` — `fe-node-editor-D1` ([fe-editor.md](fe-editor.md))
- **bug** — `SpeechToText` loses the audio that arrives while a transcription request runs. `node-bundles/ai/speech_to_text.py:64` — `nodes-eeg-ml-ai-N1` ([nodes.md](nodes.md))
- **bug** — `Tuning` `diss_curve` weights the curve with raw dB amplitudes. `node-bundles/biotuner/tuning.py:103` — `nodes-biotuner-N1` ([nodes.md](nodes.md))
- **bug** — Adding a node from a multi input deletes every cable on that input. `frontend/src/lib/panels/NodeEditorPanel.svelte:1099` — `x-principles-X1` ([cross.md](cross.md))
- **ux** — Loading a patch discards unsaved work with no question. `frontend/src/lib/fs/FsBrowser.svelte:155` — `x-ux-flows-X2` ([cross.md](cross.md)), est. +25 lines

### Rated high by the first verifier, lower by the second check

Each of these holds. The second check judged the effect smaller, or the path less common. The reason is in the entry.

- medium · bug — Undo drops a MIDI group opened after the snapshot; the device stays dead. `backend/goofi-core/src/variables.rs:559` — `graph-doc-F1` ([graph.md](graph.md))
- medium · race — A save that waits behind a load writes the new patch into the old file. `backend/goofi-bridge/src/ops/session.rs:99` — `graph-doc-F3` ([graph.md](graph.md))
- medium · bug — A computed or timed source on `common.trigger` never fires an idle signal node. `backend/goofi-runtime/src/lib.rs:962` — `runtime-F1` ([core.md](core.md))
- medium · race — Runtime holds the engine-wide evaluator lock across every expression evaluation. `backend/goofi-runtime/src/lib.rs:1078` — `x-concurrency-X1` ([core.md](core.md))
- medium · bug — `AudioOut` with `channels: 1` plays on every device channel, not on channel 1. `backend/engines/goofi-audio/src/runtime.rs:977` — `audio-engine-F1` ([audio.md](audio.md))
- medium · bug — A `Feedback` node is always one channel wide, so a stereo loop loses its right channel. `backend/engines/goofi-audio/src/plan.rs:200` — `audio-engine-F2` ([audio.md](audio.md))
- medium · bug — A refused device name makes the clock close and reopen the working device for ever. `backend/engines/goofi-audio/src/lib.rs:949` — `audio-engine-F3` ([audio.md](audio.md))
- medium · bug — A plain node click keeps the selected cables, so Delete removes unrelated cables. `frontend/src/lib/stores/selection.svelte.ts:108` — `fe-node-editor-D3` ([fe-editor.md](fe-editor.md))
- medium · bug — Every vector, colour and envelope param always reads as non-default. `frontend/src/lib/inspector/paramFilters.ts:40` — `fe-inspector-F2` ([fe-editor.md](fe-editor.md))
- medium · bug — A press on a completion inside a popover closes the popover. `frontend/src/lib/ui/Popover.svelte:82` — `fe-inspector-F3` ([fe-editor.md](fe-editor.md))
- medium · bug — A ruler press past the loop puts the clock at the folded place. `frontend/src/lib/panels/TimelinePanel.svelte:117` — `fe-timeline-F1` ([fe-panels.md](fe-panels.md))
- medium · bug — Hover under Log X names the next bin: the coordinate is read off by one. `frontend/src/lib/viewers/hover.ts:105` — `fe-viewers-F1` ([fe-state.md](fe-state.md))
- medium · bug — A cancelled touch on `Slider` commits the browser-snapped value, so a scroll edits the param. `frontend/src/lib/ui/Slider.svelte:65` — `fe-ui-F1` ([fe-ui.md](fe-ui.md))
- medium · bug — `FreqShift` jumps in phase at every change of `frequency`. `node-bundles/signal/FreqShift.rs:47` — `nodes-signal-a-N2` ([nodes.md](nodes.md))
- medium · bug — `FreqShift` takes its Hilbert window from the chunk length, so small chunks leak. `node-bundles/signal/FreqShift.rs:38` — `nodes-signal-a-N3` ([nodes.md](nodes.md))
- medium · bug — `FromJson` hand-writes a JSON parser that hangs, overflows and rejects valid text. `node-bundles/signal/FromJson.rs:11` — `nodes-signal-a-N8` ([nodes.md](nodes.md))
- medium · bug — `Spiking` in `value` mode reports only the last of about 67 steps, so most spikes are lost. `node-bundles/simulation/Spiking.rs:210` — `nodes-audio-sim-N2` ([nodes.md](nodes.md))
- medium · bug — `Oscillator` runs 2.5 times faster than its `frequency` says at the defaults. `node-bundles/simulation/Oscillator.rs:85` — `nodes-audio-sim-N3` ([nodes.md](nodes.md))
- medium · bug — `Threshold` inverts its hysteresis in `below` mode, so a value at the level flips every run. `node-bundles/signal/Threshold.rs:47` — `nodes-signal-b-N1` ([nodes.md](nodes.md))
- medium · bug — One OSC message with a mixed payload, or the address `/`, stops `OscIn` until `clear`. `node-bundles/signal/osc_in.py:69` — `nodes-signal-b-N4` ([nodes.md](nodes.md))
- medium · bug — `Onnx` collapses every free dimension to 1 when a model has two or more. `node-bundles/ml/onnx.py:154` — `nodes-eeg-ml-ai-N3` ([nodes.md](nodes.md))
- medium · bug — `GraphMetrics` reads strong edges as long distances for betweenness. `node-bundles/eeg/graph_metrics.py:79` — `nodes-eeg-ml-ai-N7` ([nodes.md](nodes.md))
- medium · bug — An empty landmark frame leaves the last figure on screen in Skeleton. `node-bundles/computer-vision/pose_estimation.py:166` — `nodes-shaders-N3` ([nodes.md](nodes.md))
- medium · error-handling — A failed run clears its own error on the next tick and is never tried again. `node-bundles/texture/texture_transfer.py:285` — `nodes-texture-N2` ([nodes.md](nodes.md))
- medium · bug — `TuningReduction` `denom` keeps the most complex degrees. `node-bundles/biotuner/tuning_reduction.py:20` — `nodes-biotuner-N2` ([nodes.md](nodes.md))
- medium · security — `Host` is never checked when `Origin` is absent, so DNS rebinding reads GET routes. `backend/goofi-bridge/src/origin.rs:41` — `x-security-X1` ([cross.md](cross.md))
- medium · bug — Simulation nodes emit zero activity in value mode when no step is due. `node-bundles/simulation/Boolean.rs:57` — `x-node-shared-X1` ([cross.md](cross.md))
- medium · bug — Graphics universal size params vanish when a live type's file breaks. `backend/engines/goofi-graphics/src/lib.rs:449` — `x-engine-symmetry-X1` ([cross.md](cross.md))
- low · abstraction — Node declarations repeat slot, axis and planner literals that SDK constructors could hold. `backend/goofi-core/src/node.rs:462` — `nodes-signal-a-N24` ([nodes.md](nodes.md)), est. -230 lines
- medium · simplification — RibbonSpace carries a private LFO per param: 60 params that expressions already give. `node-bundles/inception/RibbonSpace.wgsl:245` — `nodes-shaders-N1` ([nodes.md](nodes.md)), est. -540 lines
- medium · principle — AdaptiveMask runs its own prompt worker process, and that worker cannot start inside goofi. `node-bundles/texture/adaptive_mask.py:261` — `nodes-texture-N1` ([nodes.md](nodes.md)), est. -400 lines
- medium · ux — A default MaterialSpace fetches from private repositories and asks again every tick. `node-bundles/texture/material_space.py:80` — `nodes-texture-N3` ([nodes.md](nodes.md)), est. -60 lines
- medium · perf — `Harmonicity` tension cost grows as `n_harm` to the power of the peak count. `node-bundles/biotuner/harmonicity.py:95` — `nodes-biotuner-N4` ([nodes.md](nodes.md)), est. +5 lines
- medium · dead-code — The VST3 fixture plugin keeps an editor, presets, MIDI and three variants no situation uses. `backend/goofi-tests/fixtures/vst3/src/lib.rs:1` — `tests-harness-T2` ([tests.md](tests.md)), est. -400 lines
- medium · duplication — A hand-written 300-line skeleton engine retests what the real audio engine situation proves. `backend/goofi-tests/tests/all/engines.rs:20` — `tests-harness-T1` ([tests.md](tests.md)), est. -330 lines
- low · duplication — Nine simulation nodes repeat one block/value shell; three more share only the clock, seed and reset. `backend/goofi-sdk/src/node/sim.rs:46` — `x-node-shared-X2` ([cross.md](cross.md)), est. -180 lines

## Themes

Each theme groups findings that have one cause or one fix. The ids point to the full entries.

- **Gestures of several writes are not atomic, and some capabilities exist only in the browser.** The browser composes an edit from several ops with no `compound`, so a refusal leaves half an edit, and a CLI or MCP user cannot do the same edit (Principles 1 and 3). `x-principles-X5` ([cross.md](cross.md)), `x-principles-X4` ([cross.md](cross.md)), `x-principles-X6` ([cross.md](cross.md)), `fe-stores-F5` ([fe-state.md](fe-state.md)), `fe-machine-F9` ([fe-panels.md](fe-panels.md)).
- **A source on one element of a vector param is not a full citizen.** Load, paste, the filters, the reset, a slot move and the vector face each read or write `name[i]` in a different way, and several drop it. `graph-core-S1` ([graph.md](graph.md)), `fe-inspector-F4` ([fe-editor.md](fe-editor.md)), `x-principles-X3` ([fe-state.md](fe-state.md)), `fe-inspector-F5` ([fe-editor.md](fe-editor.md)), `fe-inspector-F2` ([fe-editor.md](fe-editor.md)).
- **Multi inputs lose cables at sub-patch borders and in the editor.** Group, ungroup, slot-click add and a cable move each treat a multi input as a single input. `graph-core-D2` ([graph.md](graph.md)), `x-principles-X1` ([cross.md](cross.md)), `graph-core-D8` ([graph.md](graph.md)), `graph-core-D9` ([graph.md](graph.md)), `fe-node-editor-D13` ([fe-editor.md](fe-editor.md)), `nodes-signal-b-N8` ([nodes.md](nodes.md)).
- **History records steps that are not edits, and misses state that is.** A write that changes nothing and a tab choice make undo steps; a MIDI group, a node class and a plugin knob do not follow undo correctly. `graph-doc-F13` ([graph.md](graph.md)), `machines-S3` ([graph.md](graph.md)), `x-fe-rules-X1` ([cross.md](cross.md)), `bridge-server-F7` ([bridge.md](bridge.md)), `graph-doc-F1` ([graph.md](graph.md)), `graph-core-D5` ([graph.md](graph.md)).
- **Locks are held across work that can block.** One confirmed lock-order inversion, and several places that open a device, wait for a thread or evaluate an expression under the graph lock or an engine-wide lock. `bridge-server-F1` ([bridge.md](bridge.md)), `x-concurrency-X1` ([core.md](core.md)), `x-concurrency-X7` ([bridge.md](bridge.md)), `x-concurrency-X9` ([bridge.md](bridge.md)), `x-concurrency-X8` ([cross.md](cross.md)), `x-concurrency-X4` ([graphics-record.md](graphics-record.md)).
- **A failure reaches the log, or no one.** Principle 5 asks that a boundary failure is reported. These failures do not reach `/control` or the user. `x-errors-X6` ([bridge.md](bridge.md)), `bridge-server-F6` ([bridge.md](bridge.md)), `x-errors-X10` ([cross.md](cross.md)), `x-errors-X2` ([cross.md](cross.md)), `x-fe-dup-dead-X6` ([cross.md](cross.md)), `graphics-engine-F10` ([graphics-record.md](graphics-record.md)), `fe-panels-S4` ([fe-panels.md](fe-panels.md)).
- **Save, load and recover can lose work.** Load asks no question, and three orderings write the wrong content or delete the only copy. `x-ux-flows-X2` ([cross.md](cross.md)), `graph-doc-F3` ([graph.md](graph.md)), `graph-doc-F6` ([graph.md](graph.md)), `x-ux-flows-X3` ([cross.md](cross.md)), `graph-doc-F4` ([graph.md](graph.md)), `audio-engine-F14` ([audio.md](audio.md)).
- **Each socket has its own liveness and reconnect rule.** This extends the roadmap line on five reconnect paths: only `/data` probes its peer, and three sockets never come back. `bridge-server-F9` ([bridge.md](bridge.md)), `bridge-server-F8` ([bridge.md](bridge.md)), `fe-panels-D2` ([fe-panels.md](fe-panels.md)), `fe-api-F4` ([fe-state.md](fe-state.md)), `fe-stores-F7` ([fe-state.md](fe-state.md)).
- **The wire contract is typed by hand on both sides.** The Rust side builds untyped JSON, the TypeScript side mirrors it by hand, and the ops name one thing in several ways. Generated types from the op schemas would remove the class of drift. `x-contract-X1` ([cross.md](cross.md)), `x-contract-X2` ([cross.md](cross.md)), `x-fe-dup-dead-X4` ([cross.md](cross.md)), `bridge-ops-F15` ([bridge.md](bridge.md)), `machines-S4` ([graph.md](graph.md)), `x-ops-surface-X9` ([bridge.md](bridge.md)).
- **The three engines disagree on faults, stamps and kinds.** The roadmap already lists the repeated control half. These are the places where the copies have different behaviour. `x-engine-symmetry-X3` ([cross.md](cross.md)), `x-engine-symmetry-X4` ([cross.md](cross.md)), `x-engine-symmetry-X5` ([cross.md](cross.md)), `record-F5` ([graphics-record.md](graphics-record.md)), `x-engine-symmetry-X10` ([cross.md](cross.md)).
- **The node bundles do not meet the authoring rules, and copy their helpers.** `show` is absent in most nodes, simple Python nodes are not Rust, one non-finite sample poisons state for ever, and WGSL and Python helpers are copied and have drifted. `nodes-biotuner-N5` ([nodes.md](nodes.md)), `x-node-shared-X18` ([nodes.md](nodes.md)), `nodes-biotuner-N22` ([nodes.md](nodes.md)), `nodes-audio-sim-N6` ([nodes.md](nodes.md)), `nodes-shaders-N5` ([nodes.md](nodes.md)), `x-node-shared-X7` ([cross.md](cross.md)), `nodes-eeg-ml-ai-N29` ([nodes.md](nodes.md)), `nodes-signal-b-N54` ([nodes.md](nodes.md)).
- **Duplication that has an obvious owner.** Each of these is one rule written several times, and some copies already disagree. `x-rust-dup-X6` ([cross.md](cross.md)), `x-fe-rules-X12` ([cross.md](cross.md)), `bridge-ops-F21` ([bridge.md](bridge.md)), `graph-core-S5` ([graph.md](graph.md)), `machines-S1` ([graph.md](graph.md)), `fe-machine-F10` ([fe-panels.md](fe-panels.md)).
- **Tests that cannot fail, gates that cannot match, and ops with no test.** The suites pass, and part of what they claim is not asserted. `tests-situations-T2` ([tests.md](tests.md)), `tests-situations-T7` ([tests.md](tests.md)), `tests-situations-T8` ([tests.md](tests.md)), `e2e-T1` ([tests.md](tests.md)), `tests-situations-T4` ([tests.md](tests.md)), `tests-harness-T1` ([tests.md](tests.md)), `tests-harness-T2` ([tests.md](tests.md)).
- **The trust boundary has gaps for reads.** The model is one user on a trusted network. Inside that model, a visited page can still read GET routes after a DNS rebind, and a patch file runs code with no notice. `x-security-X1` ([cross.md](cross.md)), `x-security-X2` ([cross.md](cross.md)), `x-security-X3` ([fe-state.md](fe-state.md)), `supervisor-agent-F12` ([platform.md](platform.md)).
- **Plain-HTTP LAN, touch and keyboard paths are weaker than the desktop path.** `AGENTS.md` asks for touch, tablet and desktop. These paths throw, do nothing, or act twice. `fe-api-F5` ([fe-state.md](fe-state.md)), `x-ux-flows-X18` ([cross.md](cross.md)), `x-fe-rules-X2` ([cross.md](cross.md)), `fe-ui-F1` ([fe-ui.md](fe-ui.md)), `fe-panels-D26` ([fe-panels.md](fe-panels.md)), `fe-shell-F9` ([fe-ui.md](fe-ui.md)).

## Largest estimated size reductions

- est. -1300 lines: Three inception headers spell each param over seven or more lines — `nodes-shaders-N32` ([nodes.md](nodes.md))
- est. -1000 lines: The bundle's test suite is outside every gate and tied to one laptop — `nodes-texture-N25` ([nodes.md](nodes.md))
- est. -540 lines: RibbonSpace carries a private LFO per param: 60 params that expressions already give — `nodes-shaders-N1` ([nodes.md](nodes.md))
- est. -400 lines: The VST3 fixture plugin keeps an editor, presets, MIDI and three variants no situation uses — `tests-harness-T2` ([tests.md](tests.md))
- est. -400 lines: AdaptiveMask runs its own prompt worker process, and that worker cannot start inside goofi — `nodes-texture-N1` ([nodes.md](nodes.md))
- est. -330 lines: A hand-written 300-line skeleton engine retests what the real audio engine situation proves — `tests-harness-T1` ([tests.md](tests.md))
- est. -230 lines: Node declarations repeat slot, axis and planner literals that SDK constructors could hold — `nodes-signal-a-N24` ([nodes.md](nodes.md))
- est. -180 lines: Nine simulation nodes repeat one block/value shell; three more share only the clock, seed and reset — `x-node-shared-X2` ([cross.md](cross.md))
- est. -155 lines: `SURVEY.md` is a shipped plan that contradicts itself — `nodes-biotuner-N40` ([nodes.md](nodes.md))
- est. -130 lines: Every spec resets the patch twice, through three different forms — `e2e-T7` ([tests.md](tests.md))
- est. -130 lines: ToJson and FromJson hand-write a JSON codec although every node build already compiles serde_json — `nodes-signal-b-N54` ([nodes.md](nodes.md))
- est. -130 lines: Every prelude-level WGSL helper is copied between shaders and has drifted — `nodes-shaders-N5` ([nodes.md](nodes.md))
- est. -120 lines: Python nodes copy the picture, fetch and small image helpers because no shared module holds them — `x-node-shared-X7` ([cross.md](cross.md))
- est. -120 lines: Slot and number declarations have no const constructor — `x-node-shared-X12` ([cross.md](cross.md))
- est. -115 lines: `FromJson` hand-writes a JSON parser that hangs, overflows and rejects valid text — `nodes-signal-a-N8` ([nodes.md](nodes.md))
- est. -110 lines: WGSL nodes copy about eight small helpers that the prelude could own — `x-node-shared-X6` ([cross.md](cross.md))
- est. -100 lines: Simulation shaders and three others copy the same WGSL helpers — `nodes-audio-sim-N25` ([nodes.md](nodes.md))
- est. -95 lines: `Specparam` has two least-squares solvers, and the bounds of one are never used — `nodes-eeg-ml-ai-N30` ([nodes.md](nodes.md))
- est. -80 lines: Grouping mints nested port chains that the scope rule of `add_link` makes unreachable — `graph-core-S4` ([graph.md](graph.md))
- est. -80 lines: The test client's tokio-tungstenite 0.30 compiles a second WebSocket and hash tree — `x-rust-dead-X11` ([cross.md](cross.md))
- est. -80 lines: The 10-20 electrode table exists three times: Python, TypeScript and Rust — `nodes-eeg-ml-ai-N29` ([nodes.md](nodes.md))
- est. -80 lines: Picture, plane and fingerprint readers are copied across the texture node files — `nodes-texture-N9` ([nodes.md](nodes.md))
- est. -75 lines: Hand-written lock-free queue is unsafe with two senders and can be a library type — `transport-pymod-F17` ([core.md](core.md))
- est. -70 lines: The port-minting path for nested members in `group_nodes` cannot run — `graph-core-D12` ([graph.md](graph.md))
- est. -65 lines: The three-line ellipsis truncation is written out at about 32 sites in 26 files — `x-fe-rules-X12` ([cross.md](cross.md))

## Coverage

Each line is one auditor: the assignment, the findings it reported, and the verdicts of its verifier.

| Assignment | Reported | Confirmed | Corrected | Refuted | Tracked |
|---|---:|---:|---:|---:|---:|
| `audio-control-vst3/full` | 35 | 28 | 1 | 2 | 4 |
| `audio-engine/full` | 34 | 32 | 1 | 1 | 0 |
| `bridge-ops/full` | 28 | 24 | 3 | 1 | 0 |
| `bridge-server/full` | 30 | 25 | 5 | 0 | 0 |
| `bridge-surface/full` | 34 | 27 | 6 | 1 | 0 |
| `core-data/full` | 26 | 20 | 5 | 1 | 0 |
| `core-node-sdk/full` | 21 | 14 | 4 | 3 | 0 |
| `docs-plugins/docs` | 36 | 30 | 4 | 1 | 1 |
| `e2e/tests` | 27 | 21 | 4 | 2 | 0 |
| `fe-api/full-ux` | 17 | 15 | 2 | 0 | 0 |
| `fe-inspector/full-ux` | 36 | 32 | 3 | 1 | 0 |
| `fe-machine/full-ux` | 35 | 26 | 6 | 3 | 0 |
| `fe-node-editor/defects` | 21 | 20 | 1 | 0 | 0 |
| `fe-node-editor/design-ux` | 37 | 23 | 12 | 2 | 0 |
| `fe-panels/defects` | 31 | 28 | 2 | 1 | 0 |
| `fe-panels/design-ux` | 40 | 29 | 6 | 5 | 0 |
| `fe-shell/full-ux` | 27 | 22 | 4 | 1 | 0 |
| `fe-stores/full-ux` | 27 | 21 | 6 | 0 | 0 |
| `fe-timeline/full-ux` | 29 | 22 | 7 | 0 | 0 |
| `fe-ui/full-ux` | 29 | 22 | 5 | 1 | 1 |
| `fe-viewers/full-ux` | 35 | 30 | 3 | 1 | 1 |
| `graph-core/defects` | 22 | 22 | 0 | 0 | 0 |
| `graph-core/design` | 20 | 17 | 3 | 0 | 0 |
| `graph-doc/full` | 28 | 24 | 1 | 3 | 0 |
| `graphics-engine/full` | 22 | 19 | 3 | 0 | 0 |
| `init-cli-window/full` | 30 | 24 | 3 | 3 | 0 |
| `machines/defects` | 20 | 18 | 1 | 1 | 0 |
| `machines/design` | 35 | 26 | 6 | 3 | 0 |
| `nodes-audio-sim/nodes` | 36 | 27 | 9 | 0 | 0 |
| `nodes-biotuner/nodes` | 45 | 34 | 10 | 1 | 0 |
| `nodes-eeg-ml-ai/nodes` | 42 | 27 | 11 | 4 | 0 |
| `nodes-image/nodes` | 21 | 17 | 4 | 0 | 0 |
| `nodes-shaders/nodes` | 35 | 30 | 4 | 0 | 1 |
| `nodes-signal-a/nodes` | 31 | 23 | 8 | 0 | 0 |
| `nodes-signal-b/nodes` | 55 | 48 | 6 | 1 | 0 |
| `nodes-texture/nodes` | 29 | 20 | 8 | 1 | 0 |
| `record/full` | 25 | 17 | 3 | 2 | 3 |
| `runtime/full` | 21 | 16 | 2 | 1 | 2 |
| `supervisor-agent/full` | 28 | 23 | 4 | 1 | 0 |
| `tests-harness/tests` | 29 | 23 | 4 | 2 | 0 |
| `tests-situations/tests` | 25 | 17 | 7 | 1 | 0 |
| `transport-pymod/full` | 28 | 24 | 3 | 1 | 0 |
| `x-arch-rules` | 18 | 9 | 5 | 3 | 1 |
| `x-concurrency` | 21 | 14 | 5 | 1 | 1 |
| `x-contract` | 11 | 8 | 2 | 1 | 0 |
| `x-engine-symmetry` | 23 | 15 | 5 | 2 | 1 |
| `x-errors` | 26 | 13 | 8 | 3 | 2 |
| `x-fe-dup-dead` | 24 | 14 | 9 | 0 | 1 |
| `x-fe-rules` | 21 | 8 | 10 | 3 | 0 |
| `x-node-shared` | 36 | 22 | 13 | 1 | 0 |
| `x-ops-surface` | 32 | 21 | 7 | 4 | 0 |
| `x-principles` | 18 | 14 | 3 | 0 | 1 |
| `x-rust-dead` | 11 | 7 | 3 | 1 | 0 |
| `x-rust-dup` | 15 | 12 | 3 | 0 | 0 |
| `x-security` | 13 | 9 | 2 | 2 | 0 |
| `x-ux-flows` | 32 | 26 | 4 | 2 | 0 |
