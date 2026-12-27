# Windows cleanup

What remains of a Windows audit (2026-09-24) needs a Windows CI runner to prove.
Related: `windows-agent-quoting.md`.

## Open defects in goofi

- `session::a_patch_is_built_saved_and_opened_somewhere_else_unchanged` fails on Windows: after
  `session load`, the LFO reborn at its saved uid never reports a stage (`creating` until the
  harness gives up), with nothing in the process log. The committed tree before the 2026-10-11
  repairs fails the same way, so the cause is older. Passes on Linux CI.

## Tests and CI

- The `platform` job builds the binaries and boots on Windows, and runs no situation there
  (`if: runner.os == 'macOS'` in `ci.yml`). On a Windows 11 machine (2026-10-11) with
  `--test-threads=1`, children, engines, headless, inspect, io, logging, plugins, python and
  transport passed and the run died at the session situation above; the handle table that broke
  a parallel run was iceoryx2's and is gone. Enable them, at four threads, once that situation
  passes and a runner run is watched.
- The e2e agent specs need a POSIX shell (`tests/e2e/globalSetup.ts` pins `sh`).
