# Open after the stability, performance and reactivity audits

Everything the three audits left open. A defect is found by reading unless its line says
otherwise. A cost figure is measured where its line says so, and an estimate elsewhere. The probes
are under `backend/goofi-tests/examples/`.

## Defects

### Ordering and locks

- A preview op in flight when its `/control` socket closes is not ordered before `end_previews`
  (`goofi-bridge/src/lib.rs`, the end of `handle_control`): one that lands after it would stay
  applied with no history entry. 200 cut drags did not reproduce it, because the op reaches the
  graph lock first. A fixture needs a way to hold an op before that lock.
- `Recorder::stop` returns at a flush that refuses with the end boundary set and the take still
  current (`goofi-record/src/lib.rs`, `goofi-bridge/src/record.rs`).
- A load refused for a type the library lacks has already stopped a running recording
  (`ops/session.rs`, `load_patch`): that refusal needs the staged scan under the graph lock, and
  the stop flushes the engines through the same lock.
- The library reader probes a file under the graph lock at `library refresh`. A shader is
  validated by naga there too: 170 to 370 ms for one 1 600-line shader (measured,
  `compile_stall`). Moving it to `ready::prepare` conflicts with the graphics situation, which
  asserts that the refresh itself answers the greyed type with naga's line.

### Audio

- Growth on the callback: `render_block` grows the fifo, `Inbox::fill` resizes on a channel count
  that grew, `output_stream` resizes scratch when the device buffer grows, `midi_in` resizes its
  voices, the RTKit claim allocates, and `apply` drops a `Retired` value there when the outbox
  push fails. Reserve off the callback.
- `Ui::run` turns a window-thread panic into a caller panic, also inside `Plugin::drop`
  (`goofi-window/src/lib.rs`); a VST3 retune runs on the window thread under the runtime lock and
  the graph lock.

### Graphics, runtime and recorder

- The render thread waits with no deadline on a node the tick calls (`goofi-graphics/src/half.rs`).
- An ARRAY the graphics half cannot upload is dropped with no fault (`half.rs`, `arrive`).
- A child that dies in `process` is spawned again at every run.
- The `WORKING` encoder cache is never invalidated and stores a candidate index
  (`goofi-record/src/video.rs`).

### Supervisor and tools

- `goofi-init` sweeps `target/` by mtime without cargo's build lock.
- The `cargo --version` probe has no timeout (`goofi-build/src/lib.rs`).

### Frontend

- The data worker treats every 4000+ close as permanent, but the backend sends 4004 whenever a
  slot does not resolve at connect time (`api/dataWorker.ts`). Which case sends it for a slot
  that resolves later is not reproduced.
- A refused param or control edit is said in the notice, and the field still shows the refused
  value: `liveValue` resets only when the source moves (`Inspector.svelte`, `ControlPanel.svelte`).
- Five sockets reconnect five ways (`api/control.ts`, `api/dataWorker.ts`, `api/paramLive.ts`,
  `stores/presence.svelte.ts`, `stores/termSession.ts`): the params socket retries every 500 ms
  with no backoff, and three parse an inbound frame with no guard. `paramLive.test.ts` pins the
  500 ms.
- A replica's gap recovery closes the control socket and reports ops the manager executed as
  failed (`crdt/syncClient.svelte.ts`).
- One preview key serves every state of a machine (`stores/graph.svelte.ts`, `previewState`).
- A selected node's cables are drawn over every other node (the flow library's
  `elevateEdgesOnSelect` default), so a cable's hit path lies over the handle of the neighbour it
  ends on: a press there takes the cable, and a drag pans the canvas. Seen in `cables.spec.ts`
  with the node selected (one probe); the spec clears the selection for it. The lift of a plain
  cable drag between two slots of one node also selects that node.
- ColorPanel keeps `dragging` after a strip press with no change; a cancelled touch cable leaves
  the window listener and highlight tags; a side pane that closes unpainted keeps a stale
  inspector and its sockets; Ctrl+F refits the canvas; touch placement commits on the first lift
  under a pinch; a paint's `pointercancel` commits; `ColormapField` keeps a stale draft.

### Seen once, no cause

- `recording::arming_survives_a_rewire_and_rides_the_document` failed once in a run of the whole
  suite: after `node restart` the manifest said the first file closed because `disarmed`, where
  the fixture wants `reborn`. It then passed five times alone and ten times beside twelve busy
  loops.
- `audio::a_moving_param_glides_across_the_block` failed twice in ten runs beside nineteen other
  test processes: at "a computed value: no sample jumps", one sample moved 1/64, a whole unit
  across one block where the step moves three quarters. Not verified: the knob's first frame, the
  default 0 from before its value lands, reaches the binding.
- A process that opened and closed the `browser` device in a loop for a minute ended with a
  segmentation fault, once in eleven runs, six of them under gdb. The loop was the device cycle
  that is now fixed, so nothing reaches it; the cause in the paced clock's open and close is not
  found.

### Read, not verified

A position near 1e17 s (the machines thread), an evaluator with no bound on its run, more than
2000 curve keys through an op, the `Mailbox` capacity word, a table nested 2^depth, an `AudioIn`
stream the host invalidates, the record publish version, a markdown `href`, `agent send` on a
full PTY, a VST3 scan failure kept for the session, a failed Python probe kept, no panic
containment on the manager's own threads, the ffmpeg probe under the recorder's lock, node
removal waiting 500 ms a node, the machines thread's `logged` set, the autosave sidecar's plain
write.

## Cost: what still recomputes whole

A step lands with a probe number before and after. N nodes, E edges, S stages, P params,
B bindings, K plugin params.

### The settle

- The view's `readers` index is rebuilt from every live stream binding at each settle: keep it
  with the bindings, moved where one is derived or released.
- Audio and graphics `plan::compile` build the whole plan at every settle, also one that changed
  a param alone, and graphics sends it with no comparison: a stage memo per node, the order a
  memo over the edges, `Plan: PartialEq`.
- `derive_variables` re-derives every variable expression when any node changed: derive the
  referrers of what moved, as a param's binding is.
- The settle builds the view for every leaf and resolves every link, a second time inside `diff`.
- Indexes kept on the snapshot's pointers, where a call walks today: `uid_by_name` and
  `name_taken`, `library_entries` (O(T²) per scan), the link scans in `stub_feed`, `port_inner`
  and `add_link`, `ports_of` and `scope_members`, the re-parse of every expression in a rename,
  `has_group` and `claim` per machine, `feed_decls`, the `retain` sweep in `Hub::entry`.
- `Graph::epoch` is one counter for the whole graph: a knob drag reads as "the graph moved" to
  every reducer and `/data` socket, and each takes the graph lock to re-derive its address. The
  settle knows which `(uid, slot)` re-homed.
- `Machines::take` answers true for `Configure`, so a model handed over unchanged advances every
  head: one advance per machine edit.

### The manager's clocks

- Status beat, every 500 ms: per uid the hex, ufreq, error, tier and stage, `leaves.contains`
  O(N) each, `last.retain` O(N²), JSON built per driven node. 2 ms/s at 200 nodes (measured).
  Scope it to the uids a report touched.
- `LiveHub::fill`, every 50 ms and every op: every watched node's pair serialized and compared as
  text. Scope it to nodes with a `ParamValues` or `BindingErrors` report; the same memo feeds
  the beat.
- The follower's periodic pass evaluates every computed variable with no stream behind it,
  time-reading or not: 2 to 3 ms/s idle (measured). Scope it to expressions that declare `t`.
- MIDI: `resync` reads `referenced_groups` whole under the graph lock every 2 s, and the probe
  asks the sequencer for its ports every 2 s; "Midi Through" is always listed, so the no-device
  back-off never applies. Follow `System:Announce` on ALSA.
- A timeline edit serializes the whole `machines` and `timeline` roots again, a drag preview
  sends a track's whole note or key array, and `Timeline::new` compiles every curve track again.
  Project each track and machine as its own record; cache the functionals by source text.
- Each undo entry clones the variable store with every value it held (200 steps). Share the
  store as a persistent map.

### The engines' control halves

- A `Shared::replan` poke (a graphics size or render source that moved, a shader compile that
  landed, an audio channel count or ring resize) settles every engine whole: scope it to the
  node's own size and its downstream sizes.
- `schedule` sorts the ready list on every pop and calls `order.contains` per node,
  O(N² log N) per plan compile: a heap and a set.
- `Faults::settle` restates and diffs the whole fault set; audio clones `disabled` and scans
  `devices()` twice: per-node fault memos.
- Audio `published()` builds a `NodeCost` per node and enumerates the hosts at every settle:
  only when the device or the rate changed.
- `fit_rings`, `land_births` and the `making` scan in `drain` match every stage against every
  instance: the instance whose ring moved; `on_ready` sets the bit.
- The VST3 mirrors `seen`, `shown` and `known` are scanned over K params per block on the audio
  thread and per settle: dirty params.
- The audio plan apply runs `stages.iter().find` per stage and `reads_inbox` per inbox on the
  callback thread, O(S²) per plan swap: a stage index and a per-stage diff.

### The node halves and the frame paths

- Every audio and graphics half wakes every 10 ms; `sync()` rebuilds every `Param` with a scan
  per binding, `functional()` is derived again per binding, `open_io` reads the device strings
  again. 99 wakeups/s and 0.5 to 0.7% of a core per idle graphics node (measured). Wake on a tap
  or ring with readers, an arrival, a swap or a const change.
- `apply` and `apply_binds` store every const, rebuild and evaluate every binding, and
  `take_where` is O(B²), on every param edit: apply the field that moved.
- `Status::ParamValues` clones the whole evaluated map and `entry_error` is derived on every
  report of any kind: a delta per key; the error on `Fault` and `BindingErrors` alone.
- The render tick makes three bind groups per stage, writes the resolution and walks
  `plan.demanded()` per frame: on a plan or size change; the demand when a reader cell moved.
- The reducer loop runs `asked_box` over every spec per frame, `union_specs` and `plan` per
  served frame, takes the store lock twice for the cap and clones the taps: memos on the specs
  version, the frame shape and the cap.
- The recorder worker clones two Strings from `armed` per frame: an `Arc<Armed>` swapped on arm.

### Signal

- An in-process native node pays the codec on every run: `CodecNode` encodes the request, the
  library decodes it and copies every input in `gather`, encodes the reply into an unreserved
  `Vec`, and the host parses the meta again; `encoded_len` packs each meta a second time;
  `with_stamps` clones an `IndexMap` per output. About 190 µs a run at 200 Hz on ten chained
  `Math` nodes (measured). Pack the meta once, make the stamps typed fields with `source` an
  `Arc`, and pass frames in-process by handle.
- A Python node copies an array three times out (`tobytes`, the extract, the cast) and once in.
  Read it through the buffer protocol; an empty array has no byte view to cast.

### Audio

- `Pool::run` waits for every helper with no bound, and the overrun check runs after `process`
  returns. Any level of two or more stages unparks helpers, with no cost threshold. Both wait
  for the pool's measured crossover.
- Every output of every stage is written to its tap ring each block, read or not, and the
  control half drains it before it checks `readers`: the audio thread reads the slot's reader
  count itself. A MidiIn at 4 voices holds about 4.8 MB of rings (estimate).
- Every control-rate param gets a 64-sample region and a glide check each block (a VST3 plugin
  declares up to 4 096): a source that writes the scalar strip alone, and a per-slot "moved"
  generation.

### Graphics

- Every tap lands in its own mapped buffer: one staging buffer per tick is one map for all.
- A tap is read back at `system.viewer_fps`, not at the display rate a page declares below it.
- Only audio asks for a real-time grant and a seat on the performance cores. Move the grant to
  the supervisor and give the render clock one below audio's.
- Every ARRAY arrival and every float `Pixels` frame is converted to f16 on the CPU whether or
  not its stage is drawn. Keep the `Arc` and convert at draw, or upload f32 and convert in the
  blit.
- No `PipelineCache`: a patch that loads many shader types compiles each from source.
- An occluded window's stage is still drawn and submitted every tick; count it as no reader.
- The device opens at boot on the `HighPerformance` adapter with no graphics node, `--headless`
  included. Open it at the first graphics node or shader compile.
- `tick_max_us` excludes `drain_inbox`, nothing budgets GPU completion, and `Chain::configure`
  can fall back to `Fifo` presentation.

## Needs a device, a display or a measurement

- The probes on the current data plane: the hop (`hop_latency`), the producer cap table (30,
  1 000 and uncapped), the audio control tick, the graphics tap lag (`graphics_lag`), the viewer
  pace. The CPU of an empty patch, `psd-topomap` and `cycles.gfi` on a release build, and an
  audio patch on a null sink.
- `contended`, `late` and the pool waits on a real device, with and without the real-time
  grant; the pool's crossover for cheap nodes, deep chains and wide graphs.
- A VST3 birth on a real device: the stream keeps playing.
- The presentation mode and adapter on the owner's display; GPU completion timed apart from
  submission; the idle power of the device open on a hybrid laptop.
- An f32 viewer declaration on a 512² stage delivered no frame in 180 s on lavapipe; not
  reproduced on a GPU.
- plotluck's damage-rect drawing and the worker's paint loop (several streams slower than 2 Hz
  paint once a tick) on a display with a hardware GPU.
- The recorder's per-stream workers against a fast signal producer, an armed audio pair and a
  video at 1080p60: queue fill, drops and the manifest cadence.

## Open questions

- A device switch stops the old output stream before the new one opens (`follow`), so sound
  stops for the time the open takes; the old device returns only on a refusal. The patch clock
  is not touched. Keep it, or open first.
- Whether the device stream stops when the plan holds only sinks with no input.

## Cleanups that wait for a decision

Each removes duplicated code, and each changes something a reader depends on.

- `GraphStore` holds about 50 methods that are one `ctl.call` with a fixed op name, beside the
  general `g.op(name, payload, step)`. They are the one typed payload boundary today; generated
  payload types from the op schemas would replace them.
- `vocab.rs` prints the TypeScript vocabulary from row templates of its own, beside `catalog()`:
  a doc with an apostrophe gives invalid TypeScript. Printed from the catalogue, `op vocabulary`
  gains the fields the TypeScript has (`w`, `h`, `pick`).
- The layout planners land two ways: eight clone a `Layout` and return it, five return writes for
  `set_contents`. One form on `&mut Layout` removes `Write`, `Contents` and `set_contents`; an
  unchanged panel must keep its `Arc`.
- The three engines repeat their control half (`dirty`, the settle reset, `drain`, `request`,
  the fault settle): one struct in goofi-runtime, which needs the uid-to-handle map.
- `Axes` is read and written by hand per value model (codec, pymod, replay, JSON), and the three
  decoders disagree on a coord that is no string and on a rank past the bound.
- `VariableDef.doc` has no reader: serve it through `variable list`, or delete the 18 strings.
