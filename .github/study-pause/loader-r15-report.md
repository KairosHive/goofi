# Loader, round 15 (agent L)

## State at the pause

Logs read are kept in `r15/L/logs/run<id>/` (the job logs of runs 48820517852, 48821016781,
48829138613, 48838823976).

Current patches, paths from the repository root, only `.github/sac-probe/objnode/**`:

- `/tmp/claude-0/s/819258799340/scratchpad/r15/L/objnode.patch`: part 1 plus part 2 (scratch
  `baee3be..4bfc457`). `git apply --check` clean against HEAD `b6972df` of objnode (objnode has
  no change since 4e354e2).
- `/tmp/claude-0/s/819258799340/scratchpad/r15/L/objnode-task5.patch`: task 5 and item F, on top
  of the first (scratch `4bfc457..930948f`). Both applied in order give the scratch tree.
- Lead check on `930948f`: `r15/L/check6.log`, CHECK-DONE, 0 warnings, tests 5 x 49.

Items:

- A: done for every job that ran. Evidence: run 48820517852 macos-15-intel parity job
  150107769823 `NEW PARITY-END cases=96 five-of-five=95 other=1` (the other is the part 1 form
  of start-fails); macos-latest parity job 150107769436 `cases=96 five-of-five=96`;
  macos-latest reload job 150107769651 `reload gpu | new | 1500 of 1500` x5; long jobs
  150107769776 (Intel) and 150107769814 (Arm) `10000 of 10000`, memory rows; first jobs
  150107769821 and 150107770086 `FILL ... image 257: the load fails: the thread-local arena`
  x5; cost jobs 150107769827, 150107769653. Run 48821016781 parity (2^62 stack) on all six
  runners: `holds.start-fails ... -> [0.0]; dropped: images still mapped 1, held 1`, 96/96.
  Not read: macos-latest parity/broken/long of run 48814419983 (cancelled, not by me).
  Findings: macOS first access 1.45-2.37 times round 14, growing with the arena size (about
  100 ns per KiB Intel Mac, 30 ns per KiB Arm Mac); task 1 correction: on macOS an out-of-reach
  image gets the relocation text, not the no-room text.
- B: done. Run 48829138613, parity jobs ubuntu-latest 150138449546, ubuntu-24.04-arm
  150138450005, windows-2025 150138449560, windows-11-arm 150138449860, macos-15-intel
  150138449927, macos-latest 150138449846: `STARTFAIL fixed 1000 ... images still mapped 0, held
  0` x5 and `STARTFAIL broken 1000 ... mapped 1, held 1` x5; running case `it ended (true): 0/0`
  fixed, `(false): 1/1` broken, x5 each; `NEW PARITY-END cases=97 five-of-five=97` on all six.
  Cost against part 1: cost jobs of the same run; not slower on Linux and Windows; on Intel Mac
  1.06-1.11 times, cause not found (open).
- C: done on Linux and Windows, in work on macOS. Linux: run 48829138613 first jobs
  150138449609, 150138449682 `FILLCALL ... 30000 images stay: 256 ... 29744 with the call model;
  the end: none` x5, `FILLNORULE ... image 257 is refused` x5, FITS x5. Windows: run 48838823976
  jobs 150172849598, 150172848785, the same with 2000 images x5. macOS: run 48829138613 job
  150138449829 (Arm) gave FILLCALL 30000 x2 then ended at 50 minutes; job 150138449534 (Intel)
  was still running at the pause. Arena size rows: arena jobs of run 48829138613 on all six
  runners. The size stays 16 KiB.
- D: done (scratch 4cc676c, 4bfc457). No run needed.
- E: done as a patch (`objnode-task5.patch`); not run in a SAC run.
- F: done as a patch in the same file; not run.

Runs still in progress at the pause:

- 48829138613, job 150138449534 (macos-15-intel, first): must show FILLCALL 30000 with none
  refused and the call ns of both kinds; it may end at 50 minutes as the Arm job did.
- 48846253486 (push `3ec92c0`, queued): part `fill` on macos-latest and macos-15-intel. It must
  show, five runs each: FILLCALL 2000 stay (256 arena, 1744 call model), none refused; FILLNORULE
  256 then image 257 refused; FITS tokio and gpu counts; the second build time. This push was
  made just before the pause message came; the part `fill` was checked with `bash -n` only.

Next step for the one who continues: read run 48846253486 and job 150138449534 into section C
(macOS rows), then hand the two patches to the lead. Open items: the macOS first-access cost
(copy only the live part of the block, then measure), the Intel Mac part 2 against part 1
difference, a placement in reach on macOS for one no-room text, and a SAC run of the task 5
patch on a runner whose policy holds EnableUserShadowStack. The workflow matrix at `3ec92c0` is
macOS with part `fill` only; restore the full matrix before the next full study run.

Base: `4e354e2` (objnode at round 14). Patches, paths from the repository root, only
`.github/sac-probe/objnode/**`:

- `r15/L/objnode.patch`: part 1 and part 2 (scratch `baee3be..4bfc457`). It replaces the part 1
  patch. `git apply --check` is clean on the branch head `b6972df`.
- `r15/L/objnode-task5.patch`: task 5 and item F, on top of it (scratch `4bfc457..930948f`).
  Both patches applied in order to a copy of objnode give the scratch tree byte for byte.

Part 2 commits: `4cc676c` (B, C, D), `4bfc457` (D: the objdep expected line), `930948f` (task 5, F).
Lead check on `930948f` (`r15/L/check6.log`): tests 5 x 49 passed; clippy objload and win on six
targets 0 warnings 0 errors; c-glue on two Windows targets 0 warnings 0 errors; CHECK-DONE.
Part 2 probe pushes: `b6972df` (run 48829138613), `53b45e6` (run 48838823976, Windows `first`
with 2000 fill images), `3ec92c0` (run 48846253486, part `fill` on macOS).

Scratch tree commits on top of `baee3be` (= objnode at 4e354e2):

- `53a6465` task 1: one bound of the retired ranges; one no-room text; `Image::data`
- `7393cda` task 4: tokio multi-thread runtime shut down in Drop, a panicking destructor,
  a thread start that fails
- `5ac5a65` C2: the hook addresses once per runtime
- `e65721b` task 2: one arena on every system, one refusal; C3: the thread record without an
  allocation; the pool node in a bundle of its own
- `5e7285f` task 4: a stack no system can reserve (`stack_size(1 << 62)`)

Lead check (`lead-r8/check-merged.sh`) on `5e7285f`: tests 5 x 48 passed; clippy objload and
win on six targets 0 warnings 0 errors; c-glue on two Windows targets 0 warnings 0 errors;
`x86_64-pc-windows-gnu` probe_rt build finished; CHECK-DONE. (log `r15/L/check3.log`)

Probe pushes (only `.github/loader-probe/**`, `.github/workflows/loader-probe.yml`):
a05983a, 1313939, 45c1115, e05a913.

Runs: 48814419983 (task 1 and first task 4 cases), 48817421147 (costs r13 vs r14, arena sizes),
48820517852 (patch at 45c1115 = e65721b, all parts, cost r13 vs r15), 48821016781 (parity
only, patch 5e7285f).

## Task 1: an edit of a large bundle never runs out of room

Cause. Each dropped image left its range retired (no access, kept) for ever, so that a stale
call into it faults and never runs another image's code. Ranges must be in reach (+-2 GiB on
x64 for a call, +-4 GiB for an Arm64 page address) of the runtime library. With a 4-5 MiB
`gpu` image, the retired ranges fill the reach: 3.6 GiB retired at the stop.

Fixture (the broken variant is the new loader with every retired range kept, `reloadkeep`;
the round 14 loader is `old`). Run 48814419983, five runs each:

| runner | fixed (bound) | broken (kept) | old (round 14) |
|---|---|---|---|
| windows-2025 | 1500/1500 x5 (job 150086117262) | 710/1500 x5 (150086117288) | 710 x5 |
| windows-11-arm | 1500/1500 x5 (150086117341) | 820/1500 x5 (150086117274) | 821 x5 |
| ubuntu-latest, ubuntu-24.04-arm, macos-15-intel | 1500 x5 | 1500 x5 | 1500 x5 |
| macos-latest | 1500/1500 x5 (run 48814419983, job 150086117311; run 48820517852, job 150107769651) | 1500 x4, 496/1500 x1 (job 150107769702) | 1500 x2, 491/499/507 x3 |

Broken text at the stop (Win x64): `load 711: no room in reach for an image of 5136384
bytes: 0 images are mapped, 3646832640 bytes of ranges are retired`. Old text: `... of the
runtime is more than 2 GiB from the image and is not a call target` (x64), `... is out of reach
of the instruction (page address: the runtime is more than 4 GiB away)` (Arm64).

Rule: the retired ranges are bounded at 256 MiB (`image::RETIRED`). When a retire goes past
the bound, the oldest retired ranges are released first. The no-room text (`no room in reach
for an image of N bytes: X images are mapped, Y bytes of ranges are retired`) is the answer
where the loader places the image in reach (Windows). Correction to part 1: on macOS (and on
Linux after its hints) the code mapping goes where the system puts it, so an image out of reach
is refused at its relocation with the old text. Arm Mac broken variant (run 48820517852):
`load 497: \`ltmp2\` is out of reach of the instruction (page address: the runtime is more than
4 GiB away)`. With the bound, Arm Mac gave 1500/1500 in 10 of 10 runs. One text on every system
needs a placement in reach on macOS; not done.

What the rule gives up: a stale call into a range released past the bound is no longer a sure
fault. It can land in a later image's code. The guard is now "the last 256 MiB of dropped code",
not "all dropped code". The address space of up to 256 MiB stays reserved with no access.

10000 loads, one run on each system (run 48814419983, `long`), memory in MiB resident/mapped:

| runner (job) | load 100 | load 10000 | retired at the end |
|---|---|---|---|
| ubuntu-latest (150086117109) | 54/554 | 60/556 | 58 ranges, 253 MiB |
| ubuntu-24.04-arm (150086116920) | 57/558 | 60/559 | 63 ranges, 255 MiB |
| windows-2025 (150086117280) | 54/4521 | 49/4520 | 52 ranges, 254 MiB |
| windows-11-arm (150086117590) | 40/4558 | 41/4557 | 60 ranges, 252 MiB |
| macos-15-intel (run 48820517852, 150107769776) | 32/33626 | 38/33626 | 64 ranges, 254 MiB |
| macos-latest (run 48820517852, 150107769814) | 55/425372 | 54/425372 | 68 ranges, 253 MiB |

Images that stay (`stay gpu`): with the bound alone (run 48814419983) Linux x64 stops at 724
images, Linux Arm at 781, each at the probe's own cap `the process is resident in more than
4 GiB`, not a loader refusal. With the task 2 rule (run 48820517852, ubuntu-latest long, five
runs): `292 images stay; the end: load 293 is refused: the thread-local arena (16384 bytes) has
no room for the node's 48 bytes with alignment 8; compile the node with \`-Z tls-model=emulated\``
x5. The `gpu` image takes thread-local space, so the arena is its limit for images that stay. The address reach limit for images that stay
is the same no-room text as above, with `X images are mapped` > 0.

## Task 2: one answer on three systems when the thread-local place is full

Rule (`objload/src/places.rs`): one arena of `places::ARENA` = 16 KiB per thread on every
system, places taken first fit (`Places::take(size, align)`, alignment up to 16). Past it, one
refusal with one text, `image::no_place`:

`the thread-local arena (16384 bytes) has no room for the node's 52 bytes with alignment 8;
compile the node with \`-Z tls-model=emulated\``

- Linux: the emulated fallback is removed (the arena is the static block of the host, at a fixed
  offset from the thread pointer).
- macOS: one pthread key for all images; each thread has one arena block made at its first
  access from the template of the live places (thunk unchanged; the descriptor's key is the one
  key, its offset the place plus the variable's offset).
- Windows: the runtime library's arena takes the shared rule (`win/rt/src/os/arena.rs`).

Why no "slower, no refusal" form: on Windows a node's thread-local access is inline code (the
TEB `ThreadLocalStoragePointer[_tls_index]` plus a SECREL offset). There is no call for the
loader to send to a slower path. So the answer for all three is the refusal, with the source
(`-Z tls-model=emulated`), which compiles the access as a call.

Arena cost per thread, Windows, 200 threads alive at once and 2000 made and joined, five runs
(run 48817421147):

| arena | Win x64 spawn+join us | Win x64 private/resident KiB | Win Arm spawn+join us | Win Arm private/resident KiB |
|---|---|---|---|---|
| 16 KiB | 126-131 | ~64 / ~36 | 67.5-72.6 | 64.0 / 36.0 |
| 64 KiB | 163-168 | 112 / 84 | 68.9-72.3 | 113 / 85 |
| 256 KiB | 144-148 | 303 / 276 | 123-131 | 310 / 281 |
| 1 MiB | 477-504 | 1077 / 1047 | 233-242 | 1079 / 1048 |

16 KiB is kept: 64 KiB costs 48 KiB more private memory per thread for no fewer refusals of
the probe's nodes.

FILL (`first` part, run 48820517852, five runs each): image 1 stays, 1500 loads dropped one by
one, then images that stay.

| runner | new: loads | new: images that stay | old (round 14) |
|---|---|---|---|
| ubuntu-latest | 1500/1500 x5 | 256, refusal at 257 x5 | 256, then "not at a fixed offset" (slow path) x5 |
| windows-2025 | 1500/1500 x5 | 256, refusal at 257 x5 | 255, refusal at 256 (old text) x5 |
| windows-11-arm | 1500/1500 x5 | 256, refusal at 257 x5 | 204, refusal at 205 (old text, `the runtime library's thread-local arena ...`) x5 |
| ubuntu-24.04-arm | 1500/1500 x5 | 256, refusal at 257 x5 | 256, then "not at a fixed offset" (slow path) x5 |
| macos-15-intel (job 150107769821) | 1500/1500 x5 | 256, refusal at 257 x5 (the same text) | 507, then `no key for the node's thread-locals: pthread_key_create: Resource temporarily unavailable` x5 |
| macos-latest | not run by the hand back | | |

`stay gpu` with the rule on ubuntu-24.04-arm: 292 stay, load 293 refused with the same text, x5.
windows-2025: 227 stay, load 228 refused, `... no room for the node's 64 bytes with alignment
8; ...` x5 (the `gpu` node's thread-local size is 64 bytes on Windows, 48 on Linux; the text
form is the same). windows-11-arm `reload gpu` with the rule: 1500/1500 x5.
LONG with the rule (run 48820517852): windows-2025 53/4521 -> 49/4518 MiB, ubuntu-latest 54/556 -> 60/558 MiB, ubuntu-24.04-arm
56/558 -> 60/560 MiB at loads 100 -> 10000.

Same refusal text on Linux x64 and Win x64, character for character. Steady calls
(ns for each call, median of 15): Linux x64 new 13.24-13.57, old fixed 13.25-13.56, old slow
16.26-16.57; Win x64 new 38.9, old 39.5. Speed part `call thread-local` new/old (old = round 14):
Linux x64 0.998-1.002, Linux Arm 0.999-1.001, Win x64 0.993-1.002 (five runs each).

Part 2 (C) changes the answer to a full arena: the loader still answers `no_place`, and the
host then builds the node with the call model, so the refusal no longer reaches the user.

## Task 3: three costs of round 14

C1, first `gpu` load on Linux x64 and its page faults. Time: first gpu new/old 0.997-1.034
(r13 vs r15, run 48820517852 job ubuntu-latest cost), against old again/old 1.013-1.033. No time
cost. Page faults: new 1375-1700, old 1119-1229, but old again 1118-1495 and new again
1120-1473 in the same rows: the spread of one arm covers the difference. With every retired
range released at once (COSTRELEASE) new is also 1156-1798. Not reproduced as a cost; not
tied to the retired ranges. No change.

C2, small load on macOS, protect phase 0.022 vs 0.012 ms. Hypothesis: the per-load symbol
lookups of the hook addresses. Change: `holds::Hooks` resolves them once per runtime open.
Result: Intel Mac (run 48817421147, r13 vs r14) small new/old 1.015-1.044; Linux Arm protect
0.007-0.009 ms both arms (run 48820517852), small new/old 1.035-1.071; Linux x64 small new/old
0.985-0.997; Win Arm 0.963-0.998. The change did not remove the Linux Arm difference; its cause
is not found. Price stated: up to 0.002 ms on the protect phase of a small load. macOS result
of round 15 not read (jobs queued).

C3, the first call on a new thread. Cause: the runtime library records the thread at the first
destructor registration (a heap record, a vector of entries, a find of the image by the
destructor address). Change: the record is inline in a `thread_local` of the runtime (no Box).
Result r13 vs r15: Linux x64 first access thread-local 521-712 -> 892-1163 ns, new/old
1.62-1.86 (old again/old 1.00-1.25); Linux Arm 1.27-1.44; Win x64 1.19-1.31; Win Arm
1.07-1.32. (Win x64 r13 vs r15 also: first gpu new/old 0.92-1.00, first small 0.99-1.02.) Against round 14 (speed part, old = r14): Linux x64 0.92-1.11, Linux Arm
0.99-1.12, Win x64 0.90-1.00: the inline record did not change the cost. Price stated: about
400 ns on the first call of a node on a new thread (one allocation of the entries vector, a
read lock and a linear find of the image). The second call is the same as before: 50-70 ns.
Local parts (Linux x64, microbenchmark): find 72-112 ns, `here()` 115-149, hold and push
167-201, register 57-73.

Per-image forward that carries the image handle: not built. It removes the find (72-112 ns) and
no more. It needs the image records before the link, one stub for each taken name in each
image, and a naked register forward for three calling conventions.

Return-address identity under tail calls (fixture `r15/L/tailscan.py`, a probe object for four
targets at opt-level 2, 3 and s): `Thread::new` and `inherit_and_run` are always reached by
`call`/`bl`. `register` is reached by a tail jump at opt-level s on aarch64-apple-darwin,
aarch64-pc-windows-msvc, x86_64-pc-windows-msvc and x86_64-linux. `register` finds the image by
the destructor address, not by the return address, so it is sound. For start and enter, a tail
call can only move the return address to the caller's frame: the same image, or no image, which
aborts with a text. It never gives a wrong image. No change.

## Task 4: three parity cases

All on run 48820517852 (patch e65721b) and run 48821016781 (patch 5e7285f), parity part.

- `holds.pool`: a tokio multi-thread runtime shut down in the node's `Drop`, 50 edits:
  `50 of 50 loads; answers: [2.0, 2.0]; an image held right after a drop: false; then the last
  hold went (true): images still mapped 0, held 0`, x5. `holds.pool-background` (the Drop does
  not wait for the workers): `an image held right after a drop: true`, then mapped 0 held 0, x5.
  HOLDS broken variant (no holds): exit 139 (SIGSEGV) x5 on Linux x64, Linux Arm, Win Arm.
- A destructor that panics (`edge` at the thread exit and at a drain): the process ends with
  std's `thread local panicked on drop` abort. The user sees the process end, with that text on
  standard error. Same as a panic in a destructor of a normal program.
- A thread start that fails (`holds.start-fails`, a stack of 4 EiB): the node sees
  `spawn` return an error (`-> [0.0]`). The image keeps the hold of the start for the life of
  the process: `dropped: images still mapped 1, held 1`. This is a leak of one image for each
  failed start; no crash. The first version (stack 2^46) started on Win Arm (`[1.0]`), so the
  stack is now 2^62.

Part 2 (B) replaces this leak with the rule that gives the hold back.

Parity totals: NEW 96 cases, 96 five of five (ubuntu-latest, ubuntu-24.04-arm, run 48820517852);
the differences against old are the new cases alone.

## Part 2

### A. The macOS jobs and the rows not read in part 1

Read when they ended (run 48820517852, patch e65721b, old = round 13 or 14 as the part names):

- macos-15-intel parity (job 150107769823): NEW 96 cases, 95 five of five. The one other is the
  part 1 form of `holds.start-fails` (stack 2^46): `the thread started`, then mapped 1 held 1 x4
  and mapped 0 held 0 x1 (the thread ended before the drop in one run). That form is replaced by
  the 2^62 stack and the part 2 fixture (B). All other new cases x5, `holds.pool` and
  `holds.pool-background` as on Linux.
- macos-15-intel reload (job 150107769737): thread-local, hold, hold-emu, tokio and gpu:
  1500/1500 x5, mapped 0 held 0 at the end. reload gpu: span 258 MiB.
- macos-15-intel broken (job 150107769562): RELOADKEEP gpu 1500/1500 x5 and RELOADOLD gpu
  1500/1500 x5 (Intel Mac never ran out of reach; the bound does not change it).
- macos-latest reload gpu with the bound (run 48814419983, job 150086117311): 1500/1500 x5, 68
  ranges 253 MiB retired, resident/mapped 51/425372 -> 55/425370 MiB.
- First access on macOS, the price of the one key (speed part, new = part 1, old = round 14;
  medians of 300 threads, ns, five runs):

  | runner (job) | row | old | new |
  |---|---|---|---|
  | macos-latest (150107769380) | thread-local | 916-1375 | 1459-2000 |
  | macos-latest | hold | 583-1750 | 1208-2542 |
  | macos-latest | std thread-local | 334-708 | 1000-1500 |
  | macos-15-intel (150107769748) | thread-local | 2438-3712 | 3246-5436 |
  | macos-15-intel | std thread-local | 1116-1894 | 1838-4323 |

  new/old 1.45-1.96 (thread-local, Arm Mac), old again/old 0.955-1.088. The second call is the
  same in both arms (83-125 ns Arm Mac, 120-217 ns Intel Mac). Cause (a hypothesis with a
  dose-response, not a fixed variant): the allocation and the copy of the whole arena block at a
  thread's first access. The arena part on Intel Mac (run 48829138613, job 150138450050; old =
  round 14) gives first access medians of 4962-6725 ns at 16 KiB, 7947-11783 at 64 KiB,
  21744-31612 at 256 KiB and 97462-116255 at 1 MiB, against 3070-4558 ns for round 14 at every
  size: about 100 ns per KiB of arena. Arm Mac (job 150138449607): 1375-1791 ns at 16 KiB,
  3250-3667 at 64 KiB, 7875-10708 at 256 KiB, 30417-34500 at 1 MiB, against 709-1375 for
  round 14: about 30 ns per KiB. A copy of only the bytes up to the last live place is the
  next fixture. I did not change the macOS code in part 2.
- macos-15-intel long (job 150107769776): reload gpu 10000/10000, resident/mapped 32/33626 MiB
  at load 100, 38/33626 at load 10000, 64 ranges 254 MiB retired. `stay gpu`: 49 stay, load 50
  refused with the no_place text x5: the gpu node takes 320 bytes of thread-locals on Intel Mac
  (48 on Linux, 64 on Windows). Part 2 (C) moves images past 49 to the call model.
- macos-latest long (job 150107769814): reload gpu 10000/10000, 55/425372 MiB at load 100,
  54/425372 at load 10000, 68 ranges 253 MiB retired; `stay gpu` 49 stay, load 50 refused (320
  bytes) x5.
- macos-15-intel first (job 150107769821), FILL with the one key: 1500/1500 loads, 256 stay,
  257 refused x5; FILLSTD (4 bytes) 1024 stay x5; FILLREACH (tokio, 88 bytes) 170 stay, 171
  refused x5, where round 14 kept 300 of 300. Round 14 FILL: 507 stay, then no pthread key x5.
- macos-latest broken (job 150107769702): the kept variant fails 1 of 5 (load 497, relocation
  text), round 14 3 of 5. See the correction in task 1.
- Cost r13 against part 1 on macOS (run 48820517852, jobs 150107769827 Intel, 150107769653
  Arm), new/old (old again/old), five runs: first small 0.958-1.005 (0.965-1.052) Intel,
  0.980-1.003 (0.993-1.019) Arm; protect phase of a small load 1.039-1.084 (1.000-1.042) Intel,
  1.020-1.116 (0.923-1.076) Arm; first access thread-local 1.53-1.89 (0.99-1.01) Intel,
  1.59-2.37 (0.96-1.11) Arm; first access hold 1.49-1.66 Intel, 1.57-2.56 Arm. The first
  access is the macOS price of part 1, as above.
- macos-latest first (run 48820517852, job 150107770086), FILL with the one key: 1500/1500
  loads, 256 stay, 257 refused x5; FILLSTD 1024; FILLREACH 170 (round 14: 300 of 300); round 14
  FILL 507 then no pthread key x5. The same as Intel Mac.
- Not read: macos-latest parity/broken/long of run 48814419983 (cancelled, not by me; not rerun).

### B. A thread start that fails gives its hold back

Cause: `on_start` takes a hold for the thread that std is about to start; the thread's enter
takes it over. When `Thread::new` returns an error there is no thread, and nothing gave the hold
back (part 1 fixture: mapped 1, held 1 after the drop).

Rule (`win/rt/src/hook.rs`, one code on every system): `on_start` takes the hold, keeps the
image in a thread-local `STARTING`, and sends the forward to `start` in place of std's
`Thread::new`. `start` calls std's `Thread::new` with the same arguments and, when it returns
`Err`, puts the hold back. The forwards are unchanged. `Thread` is one word with no niche on
unix and Windows in std 1.100.1, so the result has the ABI of `io::Result<usize>`.

Fixture (`probe.sh` STARTFAIL; `edge` node mode 0: N starts with `stack_size(1 << 62)`):
broken = the part 1 runtime library (`part1.patch`), fixed = part 2; the same host and objects.
Run 48829138613, five runs each way:

| runner (job) | fixed 1000 | broken 1000 | fixed running | broken running |
|---|---|---|---|---|
| ubuntu-latest | mapped 0, held 0 x5 | mapped 1, held 1 x5 | ended (true): 0/0 x5 | ended (false): 1/1 x5 |
| ubuntu-24.04-arm | mapped 0, held 0 x5 | mapped 1, held 1 x5 | ended (true): 0/0 x5 | ended (false): 1/1 x5 |
| windows-2025 | mapped 0, held 0 x5 | mapped 1, held 1 x5 | ended (true): 0/0 x5 | ended (false): 1/1 x5 |
| windows-11-arm | mapped 0, held 0 x5 | mapped 1, held 1 x5 | ended (true): 0/0 x5 | ended (false): 1/1 x5 |
| macos-15-intel (job 150138449927) | mapped 0, held 0 x5 | mapped 1, held 1 x5 | ended (true): 0/0 x5 | ended (false): 1/1 x5 |
| macos-latest (job 150138449846) | mapped 0, held 0 x5 | mapped 1, held 1 x5 | ended (true): 0/0 x5 | ended (false): 1/1 x5 |

All answers `-> [1000.0]` (each start refused). Mixed case (`running`): a thread of the image
runs while a start fails; after the drop mapped 1 held 1; the thread answers 42; when it ends
the image goes (fixed) or stays with one leaked hold (broken).

Parity of the part 2 patch (run 48829138613): ubuntu-latest and ubuntu-24.04-arm NEW 97
cases, 97 five of five; the 2 new cases `holds.start-fails 1000 ...` and
`holds.start-fails-running ...` x5 as above. windows-2025 (job 150138449560) and
windows-11-arm (job 150138449860): NEW 97 cases, 97 five of five, the same new lines. Jobs:
ubuntu-latest 150138449546, ubuntu-24.04-arm 150138450005. The part 1 patch with the 2^62 stack
(run 48821016781): windows-2025 and windows-11-arm NEW 96/96 five of five, `holds.start-fails`
`-> [0.0]; dropped: images still mapped 1, held 1` x5 (the leak that B removes); macos-15-intel
the same, 96/96 (run 48821016781). macos-15-intel part 2 (job 150138449927) and macos-latest part 2 (job
150138449846): NEW 97/97 five of five. macos-latest with the 2^62 stack (run 48821016781): 96/96,
`-> [0.0]`, mapped 1 held 1 x5. macos-latest part 1 (run 48820517852, job 150107769436): NEW 96/96, with the 2^46 form of
start-fails (the thread started, `[1.0]`, mapped 1 held 1 x5).

The cost of a start that succeeds (cost part, new = part 2, old = part 1, the same hosts;
medians of 300 threads, ns, five runs):

| runner | first access hold (new / old) | new/old | thread-local new/old |
|---|---|---|---|
| ubuntu-latest | 791-861 / 772-871 | 0.976-1.038 (old again 0.973-1.051) | 0.971-1.108 (1.003-1.029) |
| ubuntu-24.04-arm | 640-656 / 636-664 | 0.976-1.006 (0.994-1.019) | 0.960-1.033 (0.970-1.025) |
| windows-2025 | 1600-1700 / 1600-1700 | 0.941-1.000 (1.000-1.062) | 1.000-1.062 (0.941-1.000) |
| windows-11-arm | 2900-3500 / 3000-3500 | 0.943-1.067 (0.933-1.033) | 1.000-1.081 (0.973-1.056) |

| macos-15-intel (job 150138449891) | 5079-5944 / 4754-5478 | 1.056-1.085 (0.966-1.039) | 1.076-1.107 (0.987-1.016) |
| macos-latest (job 150138449931) | 2083-2791 / 1875-2583 | 1.069-1.163 (0.966-1.143) | 1.000-1.118 (0.961-1.049) |

The `hold` row starts its thread through the forward and `start`. Not slower than part 1 on the
Linux and Windows runners: each new/old is inside or next to the spread of old again/old.
(Windows counts in 100 ns steps.) On Intel Mac part 2 is 6-11 % slower than part 1 in both rows,
outside old again/old; on Arm Mac the spreads overlap. Both arms use the same runtime library
in this part, and the `thread-local` row makes its thread in the host, so `start` is not on its
path; the objload change of part 2 (`NoPlace`, `load_or_call_model`) is not on it either. Cause
not found; the requirement "not slower than part 1" is not shown on Intel Mac.

### C. A full arena: the host builds the node again with the call model

Rule (`objload::image::load_or_call_model`, one function on every system): the host loads the
node as built. When the loader answers `no_place` (typed: `image::NoPlace { size, align, arena
}`, read back from the text with `NoPlace::read`), the host builds the node again with
`-Z tls-model=emulated` and loads that. The answer carries the why:
`the node uses the call model of thread-locals: the thread-local arena (16384 bytes) has no room
for its 52 bytes with alignment 8`. A failed second build answers `<no_place text>; the build
with the call model failed: <error>`. The next build of the node is a normal build, so it goes
back to the arena when the arena has room. objload test `full_arena_call_model`.

FILL past image 257, five runs each. Linux: run 48829138613 (`first` part, 30000 images).
Windows: run 48838823976 (push `53b45e6`, the `first` part on Windows alone, 2000 images), because
30000 images took 556-758 s a run on Windows and the jobs of run 48829138613 ended at their 50
minutes after 3-4 runs (those runs: 30000 stay, none refused, x4 Win x64, x3 Win Arm).

| runner (job) | with the rule (FILLCALL) | without the rule (FILLNORULE, broken) | second build | call ns: arena / call model |
|---|---|---|---|---|
| ubuntu-latest | 30000 stay: 256 arena, 29744 call model, none refused x5 (22.5-23.9 s) | 256, image 257 refused x5 | 0.115-0.124 s | 12.9-15.8 / 33.6-34.0 |
| ubuntu-24.04-arm | 30000: 256 + 29744, none refused x5 (21.8-22.0 s) | 256, 257 refused x5 | 0.153-0.160 s | 18.48-18.56 / 33.1-33.4 |
| windows-2025 (job 150172849598) | 2000 stay: 256 arena, 1744 call model, none refused x5 (3.7-3.8 s) | 256, image 257 refused x5 | 0.289-0.321 s | 44.9-46.0 / 54.8-55.5 |
| windows-11-arm (job 150172848785) | 2000: 256 + 1744, none refused x5 (3.9 s) | 256, 257 refused x5 | 0.274-0.287 s | 37.2-47.2 / 49.7-63.5 |
| macOS | not run (queued) | | | |

The broken text at 257: `the thread-local arena (16384 bytes) has no room for the node's 52
bytes with alignment 8; compile the node with \`-Z tls-model=emulated\``.

Steady access cost, an image past the arena against one inside it (ns per call of this node,
one thread-local read and write a call, the same run): Linux x64 13 -> 34 (2.1-2.6 times),
Linux Arm 18.5 -> 33.2 (1.8 times), Win x64 45 -> 55 (about +10 ns, 1.2 times), Win Arm
37-47 -> 50-64 (about +13 to +16 ns). The second build costs 0.12-0.16 s on Linux and
0.27-0.32 s on Windows (a probe node of 5 objects; a larger node costs its own build time).

The limit after the rule: no thread-local limit on the count of images. 30000 stay on Linux x64,
Linux Arm, Win x64 and Win Arm with no refusal (Windows: 3-4 runs). Locally (Linux x64, `SPEED_FILLCALL=30000`, one run) the stop was
image 21829, `the system refused executable memory: Cannot allocate memory (os error 12)`:
the limit of mappings of the process (hypothesis: `vm.max_map_count`, not tested), the same for
images with or without thread-locals.

The arena size. Images of each kind that fit in 16 KiB (FITS, without the rule, x5): the fill
node (52 bytes) 256 on the four runners; the tokio bundle (88 bytes) 170 on the four runners;
the GPU bundle 171 on Linux (48 bytes at the refusal) and 170 on Windows (64 bytes). Intel Mac
(part 1, `stay gpu`): 49, the GPU node takes 320 bytes there. Cost of a larger arena, 2000 threads made and joined and
200 alive at once (run 48829138613, `arena` part, five runs):

| runner | 16 KiB | 64 KiB | 256 KiB | 1 MiB |
|---|---|---|---|---|
| ubuntu-latest join us / resident KiB | 41.5-41.9 / 42.1 | 42.1-42.9 / 89.9 | 47.1-47.3 / 280.9 | 77.1-81.4 / 1045.1 |
| ubuntu-24.04-arm | 29.3-29.9 / 46.0 | 29.4-30.5 / 93.7 | 32.4-32.7 / 284.8 | 42.7-44.4 / 1048.9 |
| windows-2025 join us / private KiB | 72.1-73.5 / 63.8 | 93.6-94.4 / 112 | 76.0-80.4 / 303.6 | 214.9-228.1 / 1077.7 |
| windows-11-arm | 151-174 / 64 | 159-166 / 113 | 255-265 / 310 | 463-466 / 1079 |

An arena is not untouched: every thread gets a full copy (Linux: the `.tdata` block; Windows:
the TLS block of the runtime library). Each 48 KiB more costs about 48 KiB of resident memory
per thread on all four runners, and 64 KiB costs 21 us more per thread on windows-2025. The
first access on a new thread does not change with the size on Linux. So 16 KiB stays: with the
rule a full arena is not a refusal, so a larger arena would only move cost from the nodes past
the arena (about 10-20 ns per access) to every thread of the process. Intel Mac (job
150138450050): a thread that runs no node costs the same at every size (148-194 us made and
joined, 8.8 KiB resident: the block is made at the first node access), but the first node
access on a thread grows by about 100 ns per KiB (see A). So 16 KiB on every system.

### D. Text that the hold rule made wrong

`places.rs` module doc and rule (a place goes back when its image goes), `win/rt/src/os/arena.rs`,
`os/linux/tls.rs`, `ProbeTls.rs`, the parity comment and the `again` doc of `gate.rs`, and the
objdep expected line (`pinned None`, as run 54 shows, in place of `pinned Some("it can start a
thread, ...")`). No `pin rule`, `is pinned, and` or `never unloaded` is left. `pinned` stays where
it is true: an image past the gate that sets the panic hook, adds a spawn hook or reaches the
runtime's generic thread code (`objload::outlives`); the panic hook case stays.

## Task 5

Facts from SAC run 48811331314 (commit 4e354e2), logs `probe/run54/{x64,arm,hardened}.txt`.
The rule: a script case goes only when a parity case in the same stage gives the same fact. I
compared each pair with the numbers masked (`r15/L/t5/cmp.py`, `cmpmac.py`).

Removed, Windows (`win/sac-fragment.ps1`, `deps/objdep-fragment.ps1`), stages `baseline` and
`enforced`, x64 and Arm (all SAME unless noted):

| script tag | parity case |
|---|---|
| objnode: signed host links the objects in memory and calls the node | probe.obj |
| objnode: BROKEN no unwind table (a panic cannot be caught) | probe.no-unwind |
| objnode: BROKEN object of another build of the runtime (refused by its tag) | broken.stale (the text differs only in the build hash, which parity masks) |
| objnode: own thread_local, native TLS (r4/S: linked; before r4 a REFUSAL) | probetls.obj |
| objnode: own thread_local, emulated TLS | probetls-emu.obj |
| objnode: own thread_local, native model: two instances, a new thread, destructors | tls.obj |
| objnode: own thread_local, emulated model: two instances, a new thread, destructors | tls-emu.obj |
| objnode: the probe node, catch in the runtime library | probeguard.obj |
| objnode: a node with writable statics | probestatic.obj |
| objnode: grant none, the control that uses <class> (10 classes) | uses.<class>.grant-none |
| objnode: grant <grant>, the control that uses <class> (10 classes) | uses.<class>.grant-<grant> (stdio: the parity answer holds the script answer and adds the load line) |
| objdep: node objects + zdep rlib, linked in memory, native TLS | dep.obj |
| objdep: BROKEN the node objects without the rlib, native TLS | dep.no-rlib |
| objdep: grant none, the node with zdep, native TLS | dep.grant-none |
| objdep: the rlib twice, native TLS | dep.rlib-twice |

Removed, macOS (`mac/mac-fragment.sh`), hosts `jit` and `forced-jit` (parity runs under both):

| script tag | parity case |
|---|---|
| objnode jit: BROKEN no unwind registration (a panic cannot be caught) | probe.no-unwind (script exit=134, parity exit=signal 6: the same abort, `failed to initiate panic`) |
| objnode jit: BROKEN object of another build of the runtime (refused by its tag) | broken.stale (hash masked) |
| objnode jit: own thread_local, native TLS (...) | probetls.obj |
| objnode jit: own thread_local, emulated TLS | probetls-emu.obj |
| objnode jit: grant none / grant <grant>, the control that uses <class> | uses.<class>.grant-* |
| objnode jit: own thread_local, native model / emulated model: two instances, ... | tls.obj, tls-emu.obj |
| objnode jit: a node with writable statics | probestatic.obj (jit) |
| objnode forced-jit: a node with writable statics | probestatic.obj (forced-jit) |
| objnode forced-jit: own thread_local, emulated TLS | probetls-emu.obj (forced-jit) |
| objdep jit: node objects + zdep rlib / BROKEN without the rlib / BROKEN the rlib twice / grant none, native TLS | dep.obj, dep.no-rlib, dep.rlib-twice, dep.grant-none (jit) |
| objdep forced-jit: node objects + zdep rlib, native TLS | dep.obj (forced-jit) |

Kept: every `one rustc call` build case (the builds are facts of the stage, and `$cases` uses
them); the cases of the other signatures (the macOS variant loop: linker, hardened, uem,
jit-dlv, forced, forced-uem); `objbind: BROKEN binds, socket under a grant of kernel32 alone`
(the parity answer `` `socket` REFUSED `` does not show the reason); the objcrates cases (parity
uses the reach node, the script the crates node: another fixture); the emulated objdep cases;
every shadow stack case.

Item F (in the same patch):

1. In `$cases`, a stage whose tag asks for a shadow stack (`host marked /CETCOMPAT`,
   `mitigation UserShadowStack`, `mitigation UserShadowStack+UserShadowStackStrictMode`) runs
   `objhost shadow` first. When the policy has no `EnableUserShadowStack`, it prints
   `[objnode: <tag>: NOT MEASURED] the stage asks for a shadow stack and the process policy has
   no EnableUserShadowStack :: <policy>`, and every row of that stage has the tag
   `<tag> (NOT MEASURED)`. Nothing that is measured changes. Run 54 would have marked the three
   x64 stages (policy 0x100) and the Arm stages (policy not answered, os error 50).
2. Three hold cases in each `$cases` stage, on objects built in the stage (`hold`, `edge`):
   `holds: a thread of the node outlives the drop, its destructor at its exit` (`held`: the
   forward of `Thread::new`, the forward of the thread entry, a thread-local destructor at the
   thread's exit), `holds: 20 edits, each called on a second thread` (`reloads ... 20`), and
   `holds: 1000 thread starts the system refuses` (`edge ... start 1000`: `start` and its `Err`
   path). They count under a shadow stack only where the stage's policy line holds
   `EnableUserShadowStack`. These cases have not run.

Review of the forwards for a shadow stack, by reading only: each forward is entered by the
image's `call`; it makes a balanced `call` of `on_start`/`on_enter` (one push, one pop on both
stacks), restores the stack pointer, and leaves by `jmp` (x64 `jmp r11`) or `br x16` (aarch64,
after it restored x30). The return address that the image's call pushed is never changed, and
the target (std's `Thread::new`, `start`, std's entry) returns by `ret` to it. So the normal and
the shadow stack agree. An indirect `jmp` is not checked by the shadow stack.

## cfg lines

- Part 1: `objload/src/lib.rs`: `#[cfg(any(target_os = "linux", test))] mod places;` changed to
  `#[cfg(any(not(windows), test))] mod places;` (Windows: the runtime library has the places).
- Part 1: `deps/pool/Pool.rs`: `#[cfg(pool_background)]`, `#[cfg(not(pool_background))]`, a node
  cfg of the probe, not a system cfg.
- Part 2 adds no `cfg` (checked: no `#[cfg` or `cfg!` in `git diff 5e7285f 930948f`). The start
  rule and the call model rule are one code on every system. System differences stay in
  `objload/src/os/` and `win/rt/src/os/`.

## Not verified

- macOS part 2: B and the arena rows are read; C (FILLCALL past 257) has two Arm Mac runs of 30000
  only; FILLNORULE and FITS on macOS are in run 48846253486, not read.
- The macOS one-key arena code ran on Intel Mac (parity, reload, broken, speed of run
  48820517852) and on Arm Mac (reload gpu, speed). Not read: the macOS `long` (resident and
  mapped memory at loads 100 and 10000), FILL with the one key, and cost r13 against r15 on both
  Macs: those jobs had not ended at the hand back.
- macOS first access: 1.45-1.96 times round 14 on Arm Mac. The cause (allocation and full copy
  of the block) is a hypothesis with no fixture.
- The item F cases (NOT MEASURED mark, hold cases under shadow stacks) have not run; the
  PowerShell was not parsed (no pwsh here). The mac fragment passes `bash -n`.
- The forwards under a shadow stack: reviewed by reading only. No runner in run 54 had a
  shadow stack (x64 policy 0x100).
- The Linux stop at 21829 images (local, one run) is not tied to `vm.max_map_count` by a fixture.
- A green job is not counted as a result; only rows read are.

## Roadmap text

```
Loader:
- Retired ranges: bound 256 MiB, oldest released first. A stale call past the bound can reach
  a later image.
- Thread-locals: one 16 KiB arena per thread on every system. When it is full the host builds
  the node again with -Z tls-model=emulated and says why; the next build goes back to the
  arena. Price: one more build (0.12-0.16 s for a small node on Linux) and about 20 ns more per
  thread-local access of that image. macOS uses one pthread key and a per-thread block.
- A thread start that fails gives its hold back (same code on every system).
- Remaining: on macOS the first call of a node on a new thread is 1.45-1.96 times round 14
  (Arm Mac). Test: copy only the live part of the block.
- Remaining: first call of a node on a new thread costs about 400 ns more than round 13 on
  Linux x64 (record, entries vector, find). A per-image forward would remove the find only.
- Remaining: the protect phase of a small load on Linux Arm is 3-7 % slower than round 13;
  cause not found.
- Remaining: the hold cases under a user shadow stack need a runner whose policy holds
  EnableUserShadowStack.
```
