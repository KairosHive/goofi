# Stability: open defects

Found by reading. Each fix lands with a fixture that fails on the broken variant first.

## Deadlock and ordering

- A preview op in flight when its `/control` socket closes is not ordered before `end_previews`
  (`goofi-bridge/src/lib.rs`, the end of `handle_control`): one that lands after it would stay
  applied with no history entry. By reading only: 200 cut drags did not reproduce it, because the
  op reaches the graph lock first. A fixture needs a way to hold an op before that lock.
- `Recorder::stop` waits with no deadline for every armed worker to close its file, and a worker
  closing a video waits in `Ffmpeg::finish` for the child; an encoder that never ends its
  container holds `record stop` and shutdown. Bound the finish, and file the entry as unfinished.
- A load refused for a type the library lacks has already stopped a running recording
  (`ops/session.rs`, `load_patch`): that refusal needs the staged scan under the graph lock, and
  the stop flushes the engines through the same lock.

## Engines

- A playing audio file settles the whole graph every control tick: each chunk is under a sixteenth
  of the playback ring, `room` reports a resize, and the playback ring's size cell is not in the
  instance's `wanted` list, so `fit_rings` never clears it (`goofi-audio/src/control.rs:529`).
- Allocations on the audio callback: `midi_in` voices (`midi_in.rs:100,159-161`), `Inbox::last`
  (`runtime.rs:170,192-194`), the RTKit claim.
- `Ui::run` turns a window-thread panic into a caller panic, also inside `Plugin::drop`
  (`goofi-window/src/lib.rs:123-125`); a VST3 retune runs on the window thread under the runtime
  lock and the graph lock (`goofi-audio/src/lib.rs:971-978`).
- A computed param wider than `BLOCKS_RING` is dropped with no error on `/control`.

## Supervisor and tools

- Boot removes every other version's runtime tree with no liveness check
  (`goofi-supervisor/src/session.rs:85`); a dev build and a release share the root.
- `goofi-init` sweeps `target/` by mtime without cargo's build lock.
- The `cargo --version` probe has no timeout (`goofi-build/src/lib.rs:173`).
- `WORKING` encoder cache is never invalidated and stores a candidate index.

## Frontend

- The data worker treats every 4000+ close as permanent, but the backend sends 4004 whenever a slot
  does not resolve at connect time, which a reload does (`dataWorker.ts:89`). Reconnect, or have the
  registry rebind.
- Rejected param and control edits display as accepted: `liveValue` resets only when the source
  moves, and the inspector and control panel swallow refusals. Reset `pending` on rejection and notify.
- Duplicate and paste reject unhandled; add, group and auto-link log to the console only.
- Agent kill has no catch; the
  params socket retries every 500 ms with no backoff; `JSON.parse` on inbound frames is unguarded in
  `paramLive`, `presence` and `termSession`; a replica's gap recovery closes the control socket and
  reports ops the manager executed as failed.
- ColorPicker keeps `dragging` after a strip press with no change; a cancelled touch cable leaves the
  window listener and highlight tags; a side pane that closes unpainted keeps a stale inspector and
  its sockets; Ctrl+F refits the canvas; touch placement commits on the first lift under a pinch.
- `recording::arming_survives_a_rewire_and_rides_the_document` failed once in a run of the whole
  suite: after `node restart` the manifest said the first file closed because `disarmed`, where
  the fixture wants `reborn` (`goofi_record::Recorder::arm` saw a settled set without the
  stream). It then passed five times alone, ten times beside twelve busy loops, and in the next
  whole run. No cause is known, and no base commit was built to compare.

## Not read

`goofi-bridge/src/plugins.rs:830-879`, frontend tests, `generated.ts`, `vocab.ts`, Svelte styles.
