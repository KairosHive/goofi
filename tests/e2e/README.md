# goofi e2e (Playwright)

End-to-end tests that boot the real `goofi` backend and drive the real SPA through
`window.goofi` (the agent façade). Committed, CI-runnable, isolated from `backend/` and
`frontend/`.

## Run

```bash
cd tests/e2e
npm install                      # first time
npx playwright install chromium  # first time
npm run e2e                      # typechecks, builds the frontend + backend, then runs the suite
npm test                         # just `playwright test`, against whatever is already built
npm run e2e:plugins              # typechecks, then runs `plugin-tests/` against the built plugin host
```

`npm run e2e` = `tsc --noEmit`, the frontend build plus `cargo build --workspace --all-targets` (one target selection, so the suite's host and `BIN` come from one resolve), then `playwright test`.

**One backend per worker.** `globalSetup.ts` spawns a fleet of `goofi`s on
`8500 + <worker slot>` (override the base with `GOOFI_E2E_PORT`, the width with
`GOOFI_E2E_WORKERS`) and reaps them afterwards; each worker derives its own port from
`TEST_PARALLEL_INDEX`, so no spec knows a port exists. That is what makes the suite parallel: a
worker still owns its backend alone, so the hermeticity rules below are unchanged — what a spec
leaks reaches the other specs on *its* worker. `--workers=1` still works and lands on the base port.
Each backend's stdout goes to `test-results/backend/backend-<slot>.log` (it no longer interleaves
into the report), and `globalSetup` warms the node-library cache with one `GOOFI_BOOT_ONLY=1`
boot before the fleet. There is no `/dev/shm` sweep here: a boot's own session sweep removes
what a dead session's exchanges left, by the session's prefix and the lock that says it is dead.

## Layout
- `playwright.config.ts` — the per-worker port arithmetic, the worker count, and the four
  projects, which are the GEOMETRIES the specs are asked in: `desktop` (every spec except
  `touch`), `phone` (`touch`, `integrity`, `machine` and `timeline`, Pixel 7 portrait), and
  `phone-landscape` + `tablet`, which re-ask `integrity` alone. The narrow scope is the point:
  `integrity` is the responsive test, and re-asking it is what makes it one.
- `globalSetup.ts` — the backend fleet: spawn, readiness, per-worker logs, the cache warm,
  and the reaper Playwright runs as global teardown.
- `lib/app.ts` — `waitForApp` readiness gate (catalog arrived over the control WS), plus the
  split/tab helpers the shell specs share.
- `lib/goofi.ts` — typed thin wrappers over the `window.goofi` façade, plus `waitForNode` /
  `waitForNoNode` (the doc round-trip must land before a just-added/removed node is read).
- `lib/raw.ts` — a `/control` socket of the test's OWN, which is what lets the seam spec ask the
  manager what it holds instead of asking the accused to testify.
- `lib/touch.ts` — real CDP touch input (`page.mouse` still reports `pointerType: 'mouse'`, which
  is exactly what the coarse doors stand down for) plus `emptySpot`.
- `lib/invariants.ts` / `lib/geometry.ts` — the structural sweep: box
  arithmetic and the checks for a page that scrolls, text clipped away, or a tap target under
  `--hit`. Never a design value — the net catches things falling apart, not things changing.
- `lib/inspector.ts` — the locator of the inspector pane that `touch.spec.ts` uses.
- `lib/harness.ts` — the agent-harness helpers `agent.spec.ts` drives.
- `tests/*.spec.ts` — the situations: `socket` (the seam), `integrity` (structural), `touch`
  (gestures), `agent` (the harness), and one per panel or flow the browser owns: `cables`, `console`,
  `inspector`, `listen`, `machine`, `metadata`, `midi-learn`, `recorder`, `recover`,
  `save-options`, `timeline`, `variables-layout`, `viewer`. The op vocabulary itself is proved in
  `goofi-tests`.
- `plugin-tests/*.spec.ts` + `playwright.plugins.config.ts` — the plugin panels (`session`,
  `cables`, `latency`), run by `npm run e2e:plugins` against the `plugin_host` example of
  `goofi-tests` (test clocks, three fixture plugins) on port 8599 (`GOOFI_PLUGIN_TEST_PORT`). The
  workspace build makes the host; this config builds nothing.

## Notes
- Reads through the façade are asynchronous w.r.t. the document round-trip: wait on
  `waitForNode`/`waitForNoNode` or `expect.poll(...)` rather than reading once.
