# Round 16, install: report of agent B

Branch `claude/affectionate-albattani-giwcir`. My commits: 4de644f (probes, patch, copy.sh),
35de789 (uv probe: Windows work folder on C:, other-drive control), fa63092 (doors probe: the mac
job alone), eb34420 (uv probe: fixture fix, held-after-exit probe, `cancel-in-progress: false`),
8afdc77 (update-r16.patch with the final comment).
Logs that I read are in `S/r16/B/logs/` (S = /tmp/claude-0/s/819258799340/scratchpad).

## State

| Task | State | Evidence |
|---|---|---|
| 1 macOS row, fixture | done on Linux, Windows x64, Windows on Arm; macOS NOT MEASURED: queued | run 49334082367, matrix jobs below; macOS: run 49350117401 job 151868767293 or run 49354366657 |
| 1 plain row 200 times | Linux done (200 of 200, tree and copy); macOS NOT MEASURED: queued | run 49334082367 job 151810942784 log lines 157, 172 |
| 1 spawnlock (cause) | Linux: 0 of 1000; macOS NOT MEASURED: queued | job 151810942784 line 144 |
| 2 uv door, Windows x64 | done: fix 5 of 5, broken 5 of 5 fails, other-drive control 5 of 5 fails | run 49338333680 job 151826268903 lines 295, 328, 361 |
| 2 uv door, Windows on Arm | in work: the door holds in every round, but the round lines are not equal 5 of 5 (fixture defect, fixed in eb34420, not yet run) | run 49338333680 job 151826268868 lines 372-378, 446-453 |
| 3 Windows on Arm through uv | in work: x64 wheel works with no flag; emulation step 5 of 5; cycle 4 of 5 equal lines, 1 round `uv tool uninstall` refused (no cause yet) | job 151826268868 lines 483-490, 520-526, 554-564 |
| 4 Chrome on Linux | done: cause shown, two controls 5 of 5 | run 49334082367 job 151810942061 lines 407-427 |
| 5 macOS terminal BROKEN(one-program) | cause read from screen text (round 15 log); fix in patch; macOS NOT MEASURED: queued | round 15 mac job 150195255512 log line 460; new: job 151868767293 |
| Remove update-r14.patch, copy.sh on the tree | done | commit 4de644f |
| update.patch | done, applies to HEAD tree, CHECK-DONE | `S/r16/B/logs/local/check3.txt` |

## The patch

`S/r16/B/update.patch` (also `.github/doors-probe/update-r16.patch`), 509 lines, repository
paths (apply at the repository root with `git apply`). Base: the tree
`.github/sac-probe/update` at commit 2f5a0493865be5a17901a844e588125b462cb0ef, which is also the
last commit that touches that tree (HEAD is 8afdc77). `git apply --check` at the root of a
`git archive` of FETCH_HEAD: applies. Files (+/-):

- crates/launcher/src/main.rs (+39 -10)
- crates/matrix/src/lib.rs (+58 -0)
- crates/matrix/src/os/unix.rs (+6 -0)
- crates/update/src/layout.rs (+9 -4)
- crates/update/src/manifest.rs (+4 -2)
- crates/update/src/os/mod.rs (+20 -0)
- crates/update/src/os/unix.rs (+15 -0)
- crates/update/src/os/windows.rs (+53 -1)
- crates/update/src/update.rs (+38 -30)

It holds uv-door.patch of round 15 (now deleted from `.github/uv-probe/`), so the lead does not
apply that file. The last change after the runs is a comment only (launcher main.rs, the
`relock` comment): it no longer says that the macOS child held the lock, because that is not
shown. check-update on the final tree: clippy exit 0 with 0 warnings on all 8 configurations, tests
5 of 5 ok, `CHECK-DONE` (`S/r16/B/logs/local/check3.txt`). Its `[left] 3 processes` line is the
script's own count; `pgrep -af r16B-target` after it printed nothing.

## Task 1: the update lock between a refused start and the next decision

What the code did: after a spawn that the system refuses, the launcher dropped the trial lock,
and the next `plan()` took it again with `try_lock`. If the lock was busy, `plan()` served the
current version and skipped `settle` without a word. Round 15 macOS failure (job 150117831482,
line 259): `NOT ASKED: the launcher does not say that the first start did not finish`, with
`next.json` still `begun: true`.

The fix (in the patch): the refused spawn returns `Outcome::Again(70, Some(lock))`, and the loop
passes the kept lock to `plan(root, serve, kept)`, so no other process can take it in between.
When a serve start finds the lock busy and an update waits, `Start::Plain` carries `unchecked`,
and the launcher prints:
`goofi: goofi did not check the update that waits: <reason>. The next start checks it.`
The serve goes on with the current version. That is what the user sees when the lock is busy.

Fixtures (matrix cases), with the fault hook `hold_point("start-again")` that holds the launcher
while the harness asks for the lock:

| Row | Linux (job) | Windows x64 (job) | Windows on Arm (job) | macOS |
|---|---|---|---|---|
| refused start, another process asks for the lock | held 5 of 5 (151810943677) | held 5 of 5 (151810943609) | held 5 of 5 (151810943844) | NOT MEASURED: queued |
| same, BROKEN(relock) | failed 5 of 5 (151810943717) | failed 5 of 5 (151810943634) | failed 5 of 5 (151810943869) | NOT MEASURED: queued |
| serve start while another process holds the lock | held 5 of 5 (151810943677) | held 5 of 5 (151810943821) | held 5 of 5 (151810943800) | NOT MEASURED: queued |
| same, BROKEN(busy-silent) | failed 5 of 5 (151810943717) | failed 5 of 5 (151810943099) | failed 5 of 5 (151810943996) | NOT MEASURED: queued |

All matrix parts of run 49334082367: Linux 68 + 68 cases, Windows x64 28+27+27+27+27, Windows
on Arm 28+27+27+27+27; each part says `0 not as they must be, 0 not run; processes left: 0`.
Local Linux, five each way: the same four rows (S/r16/B/logs/local/lockcases.txt).

The plain row 200 times on Linux (run 49334082367 job 151810942784): the tree as it is
`held 200 of 200` (line 157), with the change `held 200 of 200` (line 172), and
BROKEN(spawn-is-verdict) `failed 200 of 200` on both (lines 159, 174).

The cause of the one macOS failure is a hypothesis: some process held the lock at the second
`plan()`. Candidate: the child that `posix_spawn` makes on macOS keeps the descriptor of the
lock file for a short time after exec fails. spawnlock.rs measures this (three forms). Linux:
`busy right after the refusal in 0 of 1000 rounds` with the lock held over the refused start,
control after the start 0 of 1000, control with the first open kept 1000 of 1000
(job 151810942784, lines 144-146). The Linux result does not test the macOS hypothesis.

macOS rows to read when job 151868767293 (run 49350117401) ends:
- `grep -a '\[spawnlock\]'`: the line `the lock held over the refused start: busy right after
  the refusal in N of 1000 rounds`. N > 0 supports the hypothesis; N = 0 leaves the cause open.
  The two CONTROL lines must show 0 of 1000 and 1000 of 1000, else the probe failed.
- `grep -a 'refuses to run the version on trial'` after `200 runs of each case`: the first
  block (build in `.../tree/release`) is the tree as it is (an observation: held N of 200); the
  second (build in `.../release`) must be `held 200 of 200`; both BROKEN(spawn-is-verdict) lines
  must be `failed 200 of 200`.
- `grep -a 'another process asks for the update lock\|another process holds the update lock'`
  in the full matrix step: `held 5 of 5` for the plain rows, `failed 5 of 5` for
  BROKEN(relock) and BROKEN(busy-silent). The matrix summary must say `0 not as they must be`.

## Task 2: the uv door on Windows

Which file and which process: uv owns `<bin>\goofi.exe`. The launcher runs from that file for
the whole serve (it waits for the version). Windows does not let a program replace or delete the
image of a process that runs, but lets it rename it on the same volume.

The form: a launcher that a package manager placed alone (no `GOOFI_INSTALL_ROOT` and its folder
is not the root) moves its own running image to `<root>\run\launcher-<pid>.exe` and puts a
byte-equal copy back at uv's path (`os::free_program`, Windows only; no-op on Unix). It is the
same process, so the console, the exit code, Ctrl-C and `goofi open` do not change, and there is
no second launcher code path. A launcher of another door is in the root, so it does nothing
there. The form "uv's file starts the root launcher and ends" was not taken: the prompt comes
back while goofi serves, which is the `terminal BROKEN(entry-typed)` row that users see.

Results (run 49338333680, Windows work folder on C:, the drive of the root):

- windows-2025, job 151826268903, line 295: `x5 ... upgrade while serving exit=0 tool=v1.1.0
  entry of 1.1.0 env file of 1.1.0, still serves 2.0.0 ... uninstall while serving exit=0 said
  'Uninstalled 1 executable: goofi'; entry absent, tool env absent, still serves 2.0.0 ... then
  uv uninstall exit=0: root absent, entry absent, tool env absent; install again exit=0, first
  run serves 2.0.0`. As it must be, 5 of 5.
- BROKEN(program-held), the form of today, line 361: `upgrade while serving exit=1`,
  `uninstall while serving exit=2` (os error 32, os error 5), 5 of 5.
- Control, uv's bin on D: and the root on C:, line 328: fails as the broken form, 5 of 5. This
  is the measured limit of the fix: a rename does not cross a volume. Run 49334082324 (job
  151810941462, all work on D:) showed the same before I found it.
- Windows on Arm, job 151826268868: the fix step (lines 372-378) has `upgrade while serving
  exit=0` and `uninstall while serving exit=0` in every round, and the BROKEN(program-held) step
  (lines 446-453) has exit=1 and exit=2 in every round. Both steps report NOT AS IT MUST BE
  only because the line held the byte size of the root that stays, which changes by 1 to 3 bytes
  (3087792 against 3087794). That is a fixture defect: eb34420 says the size beside the line.
  New run: 49354366594 (pending; it replaced 49351818679, see Deviations).

The half state of today, seen in the control lines: after a failed upgrade, uv says `Nothing to
upgrade` while its bin holds the 1.0.0 launcher, and after a failed uninstall `goofi is not
installed` and `Executable already exists` until the user deletes the file.

Linux and macOS: uv run 49338333680, ubuntu-latest 151826268042 and ubuntu-24.04-arm
151826268638 success (every course as it must be). uv run 49334082324: macos-15-intel
151810940852 success. macos-latest: job 151810941001 was cancelled (a push by another agent
held my commit 35de789 and the concurrency group cancelled it); job 151826268867 of run
49338333680 NOT MEASURED: queued. Read: `grep -a 'every course as it must be\|NOT AS'`.

## Task 3: Windows on Arm through uv

`manifest::platform()` now asks `os::machine()`, which on Windows is the native machine from
`IsWow64Process2`. An x64 launcher in a `win_amd64` wheel, installed by uv with the interpreter
that uv picks (x64), installs and starts the arm64 release. BROKEN(build-platform) is the form
of today (the launcher asks for the release of its own build).

Job 151826268868 (run 49338333680):
- Cycle with the x64 wheel and no flag (lines 483-490): 4 of 5 rounds equal and whole. The
  fifth: `then uv uninstall exit=2: root absent, entry file (links=1)` and `install again exit=2
  'Executable already exists'` (plus the byte-size defect in one other round).
- BROKEN(build-platform) (lines 520-526): `first run serves ended(70)` in 5 of 5; one round also
  has the same `uv uninstall exit=2`.
- Emulation (lines 554-564), as it must be 5 of 5: the wheel's launcher x64, the installed
  version arm64; processes: launcher x64, version arm64. Processor time in 30 s of serving: the
  launcher 94, 62, 47, 78, 47 ms; the version 16, 16, 31, 0, 16 ms. `goofi --launcher-version`:
  x64 launcher 25, 26, 26, 27, 38 ms (median 26), arm64 launcher 11, 12, 12, 12, 22 ms (median
  12). Run 49334082324 gave 141, 78, 94, 16, 78 ms and medians 28 and 13 ms.
- So only the launcher runs emulated, while it lives (the whole serve). goofi-app runs native.
  The version measured is the stand-in, not the real goofi, so these figures say nothing about
  node speed.

The `uv uninstall exit=2` right after a goofi command: seen once in each of two x64 steps here,
and in run 49334082324. It is a defect with no cause shown. Facts: `--uninstall` exits before
`free_program`, and in BROKEN(build-platform) the start ends before it, so the round 16 copy is
not involved in those rounds. Not seen with the arm64 launcher or on windows-2025 in these runs.
Hypotheses, not shown: a service of the system opens an x64 image after it ran under
emulation, or the malware scanner. eb34420 adds `door.py --part held`: 40 rounds of
`--launcher-version` then at once `uv tool uninstall`, retried every 0.25 s, with the time until
the file is free, and the state of the service `XtaCache`: on Arm with the x64 launcher and the
arm64 launcher, and on windows-2025 as the control. Run 49354366594, pending. Read:
`grep -a 'uv uninstall refused at once in'` in the steps named `uv uninstall right after`.

The Arm step `Task 1, with the interpreter that uv picks` (arm64 wheel, x64 interpreter) is
refused as in round 15; it makes the job red and it is expected.

## Task 4: Google Chrome on the Linux desktop

Run 49334082367 job 151810942061. With a new profile, Chrome opens the window `Google Chrome
and ChromeOS Additional Terms of Service` (its first-run dialog) and no window of the page:
`readers 0` in 5 of 5 (lines 408-413). Control 1, the same start with the first run done (the
`First Run` file in the profile): `readers 1` and the window `goofi stand-in - Google Chrome`,
5 of 5 (lines 415-420). Control 2, Chrome started by the user with the page and
`--no-first-run`: readers 1, 5 of 5 (lines 422-427). Cause: Chrome's first run on a new profile,
not the runner. A real user sees the same dialog once, before the page.

## Task 5: macOS terminal BROKEN(one-program)

Screen text (round 15, job 150195255512, line 460): `the terminal shows GOOFI>
'/Users/runner/work/goofi/doors-target/release/goofi-open' --port 5361<goofi/doors-target/
release/goofi-open' --port 53619`. The shell on macOS is bash with readline, and the matrix pty
had no window size (80 columns). Readline scrolls a long typed line sideways (`<` and a
redraw), so the typed text never shows whole and the row times out after 60 s, not for the
reason that the variant is built to show. On Linux `/bin/sh` is dash, with no line editor:
`observed, held 5 of 5` (job 151810943677). The patch sets the pty size to 50 rows and 1000
columns (`TIOCSWINSZ`, matrix os/unix.rs). This is the cause as read; it is not proven on macOS.
Read in job 151868767293: `grep -a '\[matrix\] terminal'`. With the tree's matrix (step "The
terminal rows with the matrix of the tree as it is") the BROKEN(one-program) row must still time
out (held 0 of 5, the `<` in the screen); with the patch, in the full matrix step, it must not
time out and must say why it differs (the prompt or the text), and BROKEN(entry-typed) must fail
5 of 5 because the prompt comes back before the text of goofi.

## Deviations from the brief

- macOS rows of tasks 1, 2 and 5 are not measured: three macOS jobs waited in the queue; one
  (151810942549) was cancelled in the queue (no runner, 16:23 to 17:36), the cause not shown.
- fa63092 sets `if: false` on every doors job but `mac`, so the new doors run is the mac job
  alone. The lead must remove these lines for the next full run.
- eb34420 sets `cancel-in-progress: false` on the uv probe, so that a push does not cancel a
  queued macOS job.
- The Windows uv fixtures now work on C: (`$USERPROFILE\uvp`), not on the runner temp on D:.
- Windows on Arm 5 of 5 for tasks 2 and 3 is not reached yet (fixture defect fixed, rerun pending,
  plus the uninstall defect below).
- In round 16 a wrong relative `git rm --cached` staged a deletion in the shared index once; I
  put the entry back with `git update-index --cacheinfo` with the HEAD blob before any commit.

- Two mac-only doors runs wait: 49350117401 (fa63092) and 49354366657 (8afdc77, the final patch;
  its tree differs from the first only in one comment). The doors workflow has no concurrency
  group. Read whichever runs first; the read instructions above hold for both (job ids differ).
- The push of 8afdc77 replaced the pending uv run 49351818679 (eb34420, not started) with
  49354366594: a concurrency group keeps one pending run. Nothing measured was lost. Run
  49338333680 (its macOS job 151826268867) still waits and was not cancelled.
- The held-after-exit probe (`door.py --part held`) has not run anywhere yet; only
  `py_compile` and a YAML parse were checked locally.

## Defects seen with no cause shown

- `uv tool uninstall` exit 2 right after a goofi command ended, x64 launcher on Windows on Arm:
  1 of 5 in two steps of job 151826268868 and in run 49334082324 (job 151810940162).
- macOS 4 of 5 of round 15 (job 150117831482): fixed by the kept lock, cause still a hypothesis.
- doors job 151810942549 and uv job 151810941001 cancelled while queued (the second by a push
  of another agent that held my commit, by concurrency; the first not shown).

## Not verified

- Anything on macOS in round 16 (see above). Ctrl-C and the console of a uv-placed launcher on
  Windows: the matrix starts launchers from the root, where `free_program` does nothing, so the
  matrix terminal and stop rows do not cover the uv path.
- The cost of `free_program` at each start (one copy of the launcher file): not measured.
- A uv bin on another drive than `%LOCALAPPDATA%` for a real user (for example
  `UV_TOOL_BIN_DIR`): the fix does not work there (measured), and the launcher only logs it.
- Junk `launcher-<pid>.exe` files in `<root>\run`: the next alone start removes old ones; a
  start that is killed leaves one until then. Not measured.
- A real index (PyPI), real goofi, a real Windows on Arm PC.
- Linux and macOS symmetry for Rosetta (an x86_64 launcher on an arm64 Mac): not done.

## Proposed text for roadmap/distribution.md

```
- **uv tool door, round 16.** A launcher that a package manager places alone (no install
  root set, its folder is not the root) finds the user's root of the system, installs a version
  at its first start, and takes the release of the machine's processor (Windows: the native
  machine, so an x64 wheel on Windows on Arm starts the arm64 version; only the launcher runs
  emulated). On Windows it moves its running image into `<root>\run` and puts a copy at uv's
  path, so `uv tool upgrade` and `uv tool uninstall` work while goofi serves (x64: 5 of 5;
  the form before: 0 of 5). Limit: uv's bin on another drive than the root (the file stays
  held, as before). Open: `uv tool uninstall` refused right after the x64 launcher ended on
  Windows on Arm (1 in 5, cause not shown); Windows on Arm 5 of 5; macOS rows.
- **Update lock.** The launcher keeps the trial lock from a refused start to the next
  decision. A serve start that finds the lock busy while an update waits says that it did not
  check it. Open: the macOS rows of round 16 and the cause of the round 15 failure.
- **Chrome on Linux.** A new profile shows the first-run dialog and not the page; with the
  first run done, Chrome shows the page (5 of 5).
```

## Added after the hand-back

uv run 49338333680 ended. macos-latest job 151826268867 and macos-15-intel job 151826268917:
success, and each of their three parts says `==== every course as it must be ====`
(`S/r16/B/logs/uv-maclatest-r2.log`, `uv-macintel-r2.log`). So the uv door on macOS stays as it
was with the round 16 change. The earlier line "job 151826268867 NOT MEASURED: queued" no longer
holds.
