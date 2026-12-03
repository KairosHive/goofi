# Stability: open defects

Found by reading unless a line says otherwise. Each fix lands with a fixture that fails on the
broken variant first, five runs each way.

## Decisions needed

- `Recorder::stop` waits with no deadline for every armed worker to close its file, and a worker
  closing a video waits in `Ffmpeg::finish` for the child: an encoder that never ends its
  container holds `record stop` and shutdown. The code says this is meant (`LEAVE_WAIT`: "a stop
  waits for its files, however long an encoder takes"), and the recording situation asserts that
  a shutdown drains. Decide the bound, and what the manifest says of a file that passed it.
- Video keeps real time by encoding the held picture once per missed frame (`video.rs`, `write`):
  a source that stalls for an hour is 216 000 frames piped in one call. Decide the longest hole a
  file fills.
- A system variable has no range: `audio.buffer_size` and `system.viewer_fps` take any number,
  and each reader guards for itself. A range on `VariableDef` that the store enforces is the one
  rule; it needs the ranges.

## Deadlock and ordering

- A preview op in flight when its `/control` socket closes is not ordered before `end_previews`
  (`goofi-bridge/src/lib.rs`, the end of `handle_control`): one that lands after it would stay
  applied with no history entry. By reading only: 200 cut drags did not reproduce it, because the
  op reaches the graph lock first. A fixture needs a way to hold an op before that lock.
- `Recorder::stop` returns at a flush that refuses with the end boundary set and the take still
  current (`goofi-record/src/lib.rs`); the flush waits for each control half's answer with no
  deadline (`goofi-bridge/src/record.rs`).
- A load refused for a type the library lacks has already stopped a running recording
  (`ops/session.rs`, `load_patch`): that refusal needs the staged scan under the graph lock, and
  the stop flushes the engines through the same lock.
- The library reader probes a file under the graph lock at `library refresh`.

## Engines

- A playing audio file settles the whole graph every control tick: each chunk is under a sixteenth
  of the playback ring, `room` reports a resize, and the playback ring's size cell is not in the
  instance's `wanted` list, so `fit_rings` never clears it (`goofi-audio/src/control.rs`, `Play`).
- `AudioPlayback` loops for ever on a chunk that never fits its ring (`control.rs`, the fill loop).
- A computed param wider than `BLOCKS_RING` is dropped with no error on `/control`
  (`control.rs`, `write_chunk_uninit`).
- `land_device` erases `tried`, so a device that opens and fails cycles open and close
  (`goofi-audio/src/lib.rs`).
- Allocations on the audio callback: `midi_in` voices (`midi_in.rs:100,159-161`), `Inbox::last`
  (`runtime.rs:170,192-194`), the RTKit claim.
- `Ui::run` turns a window-thread panic into a caller panic, also inside `Plugin::drop`
  (`goofi-window/src/lib.rs:123-125`); a VST3 retune runs on the window thread under the runtime
  lock and the graph lock (`goofi-audio/src/lib.rs`).
- The render thread waits with no deadline on a node the tick calls (`goofi-graphics/src/half.rs`).
- An ARRAY the graphics half cannot upload is dropped with no fault (`half.rs`, the upload arm).
- A child that dies in `process` is spawned again at every run.
- The `WORKING` encoder cache is never invalidated and stores a candidate index (`video.rs`).

## Supervisor and tools

- Boot removes every other version's runtime tree with no liveness check
  (`goofi-supervisor/src/session.rs`); a dev build and a release share the root.
- `goofi-init` sweeps `target/` by mtime without cargo's build lock.
- The `cargo --version` probe has no timeout (`goofi-build/src/lib.rs`).

## Frontend

- The data worker treats every 4000+ close as permanent, but the backend sends 4004 whenever a slot
  does not resolve at connect time, which a reload does (`api/dataWorker.ts`). Reconnect, or have
  the registry rebind.
- A refused param or control edit is said in the notice, and the field still shows the refused
  value: `liveValue` resets only when the source moves (`Inspector.svelte`, `ControlPanel.svelte`).
- Five sockets reconnect five ways (`api/control.ts`, `api/dataWorker.ts`, `api/paramLive.ts`,
  `stores/presence.svelte.ts`, `stores/termSession.ts`): the params socket retries every 500 ms
  with no backoff, and three parse an inbound frame with no guard. One reconnecting socket in
  `api/` is the fix; `paramLive.test.ts` pins the 500 ms.
- A replica's gap recovery closes the control socket and reports ops the manager executed as
  failed (`crdt/syncClient.svelte.ts`).
- One preview key serves every state of a machine (`stores/graph.svelte.ts`).
- ColorPanel keeps `dragging` after a strip press with no change; a cancelled touch cable leaves
  the window listener and highlight tags; a side pane that closes unpainted keeps a stale
  inspector and its sockets; Ctrl+F refits the canvas; touch placement commits on the first lift
  under a pinch; a paint's `pointercancel` commits; `ColormapField` keeps a stale draft.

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

## Seen once, no cause

- `recording::arming_survives_a_rewire_and_rides_the_document` failed once in a run of the whole
  suite: after `node restart` the manifest said the first file closed because `disarmed`, where
  the fixture wants `reborn`. It then passed five times alone and ten times beside twelve busy
  loops.

## Read, not verified

A position near 1e17 s (the machines thread), an evaluator with no bound on its run, more than
2000 curve keys through an op, the `Mailbox` capacity word, a table nested 2^depth, an `AudioIn`
stream the host invalidates, the record publish version, a markdown `href`, `agent send` on a
full PTY, a VST3 scan failure kept for the session, a failed Python probe kept, no panic
containment on the manager's own threads, the ffmpeg probe under the recorder's lock, node
removal waiting 500 ms a node, the machines thread's `logged` set, the autosave sidecar's plain
write.
