# R: the release form of goofi, round 16

Agent: release form. Branch `claude/affectionate-albattani-giwcir`. My files:
`.github/release-probe/**` (build.sh, check.mjs, policy.ps1, mac.sh, sweep.sh, distros.sh,
goofi.patch, package.json) and `.github/workflows/release-probe.yml`. The code change that the
layout needs is `S/r16/R/goofi.patch` (copy: `.github/release-probe/goofi.patch`), applied only in
the job. I changed no file under `backend/**` of the checkout. Memory had nothing on this work;
no fact here comes from memory.

Log references: `job <id> L<n>` is line n of `gh api repos/kairoshive/goofi/actions/jobs/<id>/logs`
as I fetched it (copies in `S/r16/R/logs/`).

Source of the builds: the probe builds the backend of `5e913f4^` (= 9ae3adc, env `RP_SOURCE`).
At 5e913f4 (native nodes as objects) a release build stops in goofi-bridge's build script:
`the shipped node .../node-bundles/audio/BandFilter.rs does not build: error[E0463]: can't find
crate for goofi_sdk` (Linux 22.04: run 49341351278, job 151837193097 L325-L358; Windows Arm: run
49341080336, job 151836201385 L229-L231). Two runners, one run each; the cause is not known. That
code is the integration agent's. So every result below is of the form before 5e913f4: shipped Rust
nodes are DLLs that goofi writes at boot, not objects with one runtime library.

## State

| # | Task | State | Evidence |
|---|------|-------|----------|
| 1 | Build, Linux x64 | done (ubuntu-24.04 and 22.04) | job 151805670103 L321-L392; job 151845675266 L306-L414 |
| 1 | Build, Windows x64 | done, without ASIO (asio-sys does not build) | job 151846749503 L276-L349 |
| 1 | Build, Windows Arm | done, without ASIO | job 151846751027 L250-L374 |
| 1 | Build, macOS Arm | in work: run of 6bbede7 | earlier mac jobs stopped in the build (see macOS) |
| 1 | macOS Intel, Linux Arm | not started (time) | - |
| 2 | Layout, clean PATH, new profile | done on Linux and Windows | findings 1-9 |
| 3 | Pass lines, Linux | done: 7 of 7 lines, 5 of 5 each, three runs of the job | job 151805670103 L466-L472 |
| 3 | Pass lines, Windows x64 and Arm, enforced | done: 6 of 7 lines 5 of 5; shader 3 and 2 of 5 | job 151931139502 L1504-L1511, job 151931139924 L1091-L1099 |
| 3 | macOS hardened runtime, entitlements | in work | - |
| 4 | Linux libraries, five distributions | done | job 151845675266 L406-L413, L766-L1231 |
| 5 | tests/e2e, Linux | done: 79 passed, 7 skipped, 0 failed | job 151805670103 L652-L654 |
| 5 | tests/e2e, Windows x64 | done: 72 passed, 7 failed, 7 skipped | job 151893456811 L916-L925 |
| 6 | Wheels per target and interpreter | done, from the index | `S/r16/R/wheels/wheels.txt` |

Summary at hand back: tasks 1, 2, 4, 5 and 6 are done for Linux x64 and Windows x64 and Arm;
task 3 is done on Linux and Windows; macOS (tasks 1 and 3) has no result. The last mac job
(151949676068, commit 6bbede7) was still queued at hand back, behind older queued mac jobs of this
workflow, which I may not cancel. The sweep fix (6e07319) and the signtool refusal text (job
151936457696, still in progress) were not read.

## 1. The build

### Times (s) and job wall time

| Phase | Linux 24.04 | Linux 22.04 | Win x64 | Win Arm |
|-------|-------------|-------------|---------|---------|
| uv 0.11.32 (download, sha256 checked) | 1 | 1 | 3 | 3 |
| two interpreters (uv python install, moved) | 2 | 2 | 2 | 2 |
| npm install (frontend) | 9 | 10 | 20 | 19 |
| program, `cargo rustc --release -p goofi-cli` | 405 | 236 | 706 * | 556 * |
| goofi wheel per interpreter (maturin) | 60 | 32 | 86 | 78 |
| bundles' packages, both interpreters | 43 | 42 | 74 | 213 |
| job, build to the last probe | 36 min 45 s | 39 min 58 s | 51 min 56 s | 46 min 44 s |

Jobs: Linux 24.04 job 151805670103; 22.04 job 151845675266; Windows jobs 151846749503 and
151846751027. sccache is on for Linux and Windows x64 (cold or warm, not controlled); none on Arm.
\* Two cargo builds: the first stops in asio-sys, the second has no `asio` feature (L308 x64,
L281 Arm). Win x64 without the first attempt, run 49357006604: 461 s (job 151893456811).

### Trees (on disk / packed tar.gz -6)

| Tree | Linux x64 | Windows x64 | Windows Arm |
|------|-----------|-------------|-------------|
| versions/3.0.0 | 136 / 46 MiB, 1 file | 83 / 32 MiB, 5 files (program, python314t.dll, python3.dll, vcruntime) | 72 / 30 MiB |
| python-ft-3.14.6t + packages | 740 / 221 MiB, 16 598 files | 575 / 176 MiB, 16 038 files | 255 / 79 MiB, 9 132 files |
| python-gil-3.12.13 + packages | 7 093 / 3 335 MiB, 54 661 files | 1 880 / 501 MiB, 50 678 files | 798 / 247 MiB, 17 126 files |
| uv-0.11.32 | 63 / 24 MiB | 73 / 25 MiB | 59 / 23 MiB |

The Linux GIL tree is 7 GiB because the GIL bundles pull torch 2.15.0 with its CUDA wheels (the
PyPI default on Linux x64). Windows Arm is small because many bundles do not install (task 6).

ffmpeg: no component build exists in this probe. The release form has no ffmpeg; video recording
(`video.rs:185`, `Tool::Ffmpeg` from PATH) is not covered. The pass-line recording is `.npy`.

Built from source in the bundle step: `biotuner` (git), `depth-pro-2` (git), and on the FT tier
`python-rtmidi==1.5.8` (no wheel, task 6); on Windows Arm also `llvmlite` and `numba`, and their
build fails (job 151846751027 L289-L365). A release must build these wheels in CI.

uv's sysconfig rewrite: uv writes the install prefix into the tree's sysconfig at install, and the
tree was moved after that. `sysconfig LIBDIR` names the build's temporary path (job 151805670103
L346). pyo3 takes its link directory from it: the first Linux build stopped with `unable to find
library -lpython3.14t` (job 151797397850 L416-L424); fixed in build.sh by
`CARGO_ENCODED_RUSTFLAGS=-L native=<tree>/lib`. A shipped tree names the CI path, so any build
against it on the user's machine (an sdist, maturin) reads a wrong LIBDIR. Not tested with such a
build. On macOS, libpython carries the absolute install name of uv's temporary path (job
151803673104 L214); build.sh sets `@rpath/libpython3.14t.dylib` and signs it ad hoc again.

ASIO: asio-sys does not build on either Windows runner with the SDK that steinberg.net serves now.
`host/asiodrivers.h` includes `host/pc/asiolist.h` from the SDK root, which asio-sys passes neither
to cl.exe nor to bindgen (`CXXFLAGS` fixed the first, `BINDGEN_EXTRA_CLANG_ARGS` did not fix the
second). On x64 bindgen also stops at `STL1000: Unexpected compiler version, expected Clang 22`
(job 151845674646 L304-L307). ci.yml takes the SDK from its cache, so a cold cache would meet this
too: a hypothesis, not tested in ci.yml. The release programs here have no ASIO host (the start log
says `ASIO is OFF in this build`).

## 2. Layout findings (clean PATH, new profile)

The program ran from `<root>/versions/3.0.0/goofi`. Linux: PATH=`/usr/bin:/bin`, a new HOME per
run. Windows: PATH = System32, Windows, Wbem, PowerShell; new USERPROFILE, LOCALAPPDATA, APPDATA,
TEMP per run. No cargo, uv, npm or git on PATH. With goofi.patch all non-graphics lines pass.
Each finding: where goofi reads a path or a tool at HEAD, and the smallest change through
`goofi_supervisor::layout`. goofi.patch does 1 to 5.

1. `layout.rs:142` `Tool::Uv => "uv"`: uv from PATH. Change: `Tool::Uv` is
   `component("uv", UV)/uv`, else PATH. `layout::install_root()` is the parent of `versions/`
   when the program runs from `<root>/versions/<v>/`; `layout::component(name, pin)` is
   `<root>/components/<name>-<pin>` when it exists.
2. `layout.rs:172`, `:177` `python_ft`, `python_gil`: venvs under the runtime. Change: the
   component trees when they exist. The pins move from `goofi-init/src/python.rs` into `layout`
   (one owner: `PYTHON_FT`, `PYTHON_GIL`, `UV`).
3. `layout.rs:230` `python_home`: `PYTHONHOME`, else the FT venv's base. Change: the FT
   component. `inproc/host.rs:116-117` sets PYTHONHOME from it. Result: the FT node ran in
   goofi's process from the component, on every OS (check.mjs reads `sys.executable`, numpy's
   path, `gil=false`).
4. `goofi-cli/src/main.rs:662-663`: with no terminal, missing packages stop the start. A tree that
   lacks a package for its target (Windows Arm: no torch) would stop every start. Change: say it
   and go on; the scan names each node whose imports fail.
5. `goofi-cli/src/main.rs:652`: a check that cannot run stops the start. It runs `uv pip install
   --dry-run` at each start, which needs the network and, for the git requirement `biotuner`, git.
   With no git: `Git executable not found` and the start ends (5 of 5 in four distributions, job
   151805670103 L687-L941). The Windows start log with the patch says the same and goes on (job
   151846749503 L423-L436). It also costs 11.0 s of the
   Linux first start (job 151893457391 L482-L483). Change in goofi.patch: say the error and go on.
   The better decision for the lead: a release does not run this check (its trees are complete).
6. libpython: `goofi-init/src/lib.rs:266-270` writes an absolute `-Wl,-rpath,<LIBDIR>` for the
   development build. The release build gives `$ORIGIN/../../components/python-ft-<pin>/lib`
   (readelf, job 151845675266 L406) and `@executable_path/...` on macOS. Windows: the interpreter
   DLL beside the program (build.sh). No change of goofi's code; the release build owns it.
7. `session.rs:102-113` `sweep_runtime` removes each directory of the runtime root that is not the
   version or `cache`. `versions/probe` and `components/probe` made in the Linux runtime root were
   removed by a start, 5 of 5 (job 151805670103 L489-L493). On Linux and Windows the install root
   is not the runtime root. If the macOS design puts `versions/` in
   `~/Library/Application Support/goofi` (the runtime root), a start deletes the installation.
   Change: the two roots are different directories (macOS: `.../goofi/runtime` or
   `.../goofi-runtime`), or `sweep_runtime` skips `versions` and `components`.
8. Files goofi writes at boot: the 85 shipped native nodes, written to
   `<runtime>/3.0.0/build/out/<key>/<Node>.dll` (`goofi-bridge/src/lib.rs` materialise). Path from
   layout: correct. Not signed: blocked under the stand-in (section 3). First start: `Preparing
   native nodes (cached builds are reused)` takes 61.6 s on Linux, 104.0 s on Windows x64 and
   71.8 s on Windows Arm (timed start logs: job 151893457391 L485, job 151893456811 L431, job
   151893457503 L433); a second start in the same home answers after 4 s (distributions). One
   run each; no cause is claimed. At 5e913f4 this path changed.
9. `layout.rs:145` `Tool::Ffmpeg` (`video.rs:185`), `plugins.rs:696,703` (npm), `:745` (uv sync),
   `goofi-build/src/lib.rs:173-174` (cargo): tools from PATH. ffmpeg needs a component (not built
   here). cargo and npm are tools of plugins and of new Rust nodes, outside the release form.

## 3. Pass lines

### Linux x64

Chrome 158.0.8127.88, llvmpipe, five runs, a new profile each. Three jobs, 5 of 5 on every line
in each: job 151805670103 L466-L472 (24.04), job 151845675266 L552-L558 (22.04), job 151893457391
L552-L558 (22.04).

| Line | Result |
|------|--------|
| headless start answers `session status` | 5 of 5 (first start, 75-94 s) |
| shader: Gradient -> Blur | 5 of 5, [1024,1024,4], max > min |
| Python FT tier, numpy, in goofi's process | 5 of 5 |
| Python GIL tier, cv2, a child on python-gil | 5 of 5 |
| recording (.npy, manifest) | 5 of 5 |
| frontend in Playwright, 236 node types | 5 of 5 |
| audio engine on the `browser` clock, > 48 000 frames, no error | 5 of 5 (95 040 frames) |

### Windows x64 and Arm under the enforced stand-in

Method of `.github/sac-probe/sac.ps1`: SmartAppControl.xml of the image, ISG off, one test signer
(`CN=goofi-test-signer`, `-User` rule) that stands for goofi's certificate. Every PE file of the
install root signed by it (vendor-signed files: `/as`); an unsigned copy of the program as the
control. Edge (msedge) as the browser.

Signing: x64 907 PE files, 874 unsigned and 33 vendor-signed as delivered (job 151893456811
L953-L973); Arm 647, 626 and 21 (job 151893457503 L515-L543). signtool refused, on both: FT
`DLLs/tcl86t.dll`, `DLLs/tk86t.dll`, `DLLs/zlib1.dll`, `tcl/dde1.4/tcldde14.dll`,
`tcl/reg1.3/tclreg13.dll`, GIL `DLLs/tcl86t.dll`, `DLLs/tk86t.dll`; on Arm also GIL `tcldde14.dll`
and `tclreg13.dll` (x64 7 files, Arm 9). The reason is cut in these logs; the next run prints it.
They stay NotSigned; no pass line loads them (tkinter and its Tcl).

Results of run 49367518651 (x64 job 151931139502 L468-L474, L1504-L1511; Arm job 151931139924
L516-L523, L1091-L1099):

| Line | x64 enforced | Arm enforced | no policy (x64, Arm) |
|------|--------------|--------------|----------------------|
| unsigned control `session list` | blocked 5 of 5 | blocked 5 of 5 | - |
| headless start answers `session status` | 5 of 5 | 5 of 5 | 1 of 1, 1 of 1 |
| Python FT tier in goofi's process (embedded interpreter, signed .pyd) | 5 of 5 | 5 of 5 | 1 of 1, 1 of 1 |
| Python GIL tier, cv2, a child on python-gil | 5 of 5 | 5 of 5 | 1 of 1, 1 of 1 |
| recording | 5 of 5 | 5 of 5 | 1 of 1, 1 of 1 |
| frontend in Edge | 5 of 5 | 5 of 5 | 1 of 1, 1 of 1 |
| audio on the `browser` clock | 5 of 5 | 5 of 5 | 1 of 1, 1 of 1 |
| shader frame | 3 of 5 | 2 of 5 | 1 of 1, 0 of 1 |

Shader: it fails with no policy too, so it is not the policy. Over three jobs per arch
(7af731e, a6bce55, 60c77f5; seven tries per job): x64 13 of 21, Arm 5 of 21; Linux 20 of 20. A
failing try gets no frame in 180 s, or (twice) a frame of zeros at the end of the window (job
151893456811 L1395); `session status` reports no error, and goofi logs nothing after `ready`
(job 151931139502 L1093-L1110). A defect of goofi or of the Windows CPU adapter, not traced.

Audio: in the two earlier jobs it failed 0 of 7 on both arches, a defect of the probe: on Windows
it stops the headless run with TerminateProcess (there is no SIGTERM), goofi treats that as a
crash, and the app start in the same profile opens "Recover unsaved work?" over the page (job
151893456811 L1401). The probe now skips the dialog as a user can and says so (`recover dialog:
shown, skipped` in each Windows run); Linux stops with SIGTERM and shows none.

What the stand-in blocked, enforced (x64 job 151931139502 L1513 and after; Arm job 151931139924
L1101-L1103 and after, the same set):

| Event | Files | Signer state | Loaded by |
|-------|-------|--------------|-----------|
| 3077 x3 and 3033 x3 each | the 85 shipped native node DLLs, `<runtime>\3.0.0\build\out\<key>\<Node>.dll`, in each of the 5 profiles (425 files) | NotSigned | goofi.exe |
| 3077 x15, 3033 x15 | `versions\3.0.0\goofi-control.exe` (the control) | NotSigned | powershell.exe |

Audit (3076, would block; x64 L1203-L1206, Arm L765-L767): the same 85 node DLLs and the control;
on x64 also Google's `updater.exe` (Valid, a runner process, not goofi's). Nothing else. So under
the stand-in the program, both interpreters, every `.pyd` and every DLL of the trees load when
the test signer signs them; the shipped native nodes, which goofi writes at boot, do not. No pass
line uses a native node, so none failed for it; the 85 native nodes are unavailable there.

### macOS

Not verified. No mac job has passed the build: 2be1c65 and a339fbd stopped at `-lpython3.14t`, later
ones at RUSTFLAGS split at the space in `Application Support` (job 151850112965 L277-L278), fixed
in 6bbede7.

## 4. Linux: libraries and distributions

`readelf -d` of the 22.04 build (job 151845675266 L406-L413): RUNPATH
`$ORIGIN/../../components/python-ft-3.14.6t/lib`; NEEDED `libpython3.14t.so.1.0`, `libasound.so.2`,
`libgcc_s.so.1`, `libm.so.6`, `libc.so.6`, `ld-linux-x86-64.so.2`; glibc versions up to
GLIBC_2.35. The 24.04 build asks for GLIBC_2.38 and 2.39 (job 151805670103 L391) and does not start
on Debian 12 (glibc 2.36): 5 of 5 `GLIBC_2.38 not found` (L694-L711).

Five distributions, the root mounted at `/opt/goofi`, 22.04 build, goofi.patch with finding 5
(job 151893457391 L770-L1232; the same in job 151845675266):

| Image | bare | with the ALSA and JACK runtime packages |
|-------|------|------------------------------------------|
| ubuntu:24.04 | 5 of 5 ENDED: libasound.so.2 not found | 5 of 5 answered (53 s, then 4 s) |
| debian:12 | 5 of 5 ENDED: libasound.so.2 | 5 of 5 answered (52 s, then 4 s) |
| fedora:42 | 5 of 5 ENDED: libasound.so.2 | 5 of 5 answered (53 s, then 4 s) |
| archlinux:latest | 5 of 5 ENDED: libasound.so.2 | 5 of 5 answered (52 s, then 4 s) |
| opensuse/tumbleweed | 5 of 5 ENDED: libasound.so.2 | 5 of 5 answered (53 s, then 4 s) |

Each answer named a new instance (no stale answer). Native imports by the trees' own interpreters,
one run per distribution and form (job 151845675266 L767-L1226):
- FT `import numpy, scipy`: ok in all ten.
- GIL `import numpy, cv2, torch`: FAIL in all ten: `libxcb.so.1` missing (eight), `libGL.so.1`
  (fedora with the audio packages). opencv-contrib-python is the GUI build.

Findings:
- libasound.so.2 is NEEDED: on a machine without ALSA the program does not start, so the
  `browser` clock cannot help. Smallest change: cpal's ALSA host loads libasound at run time
  (dlopen); with no library, no ALSA device. Not in goofi.patch.
- glibc: build on 22.04 (2.35) or older, or in a manylinux_2_28 container.
- cv2 on the GIL tier needs X11 and GL: name `opencv-contrib-python-headless` in the bundles
  (computer-vision, graphics, image-generation), if no node opens a window. Not verified.

## 5. tests/e2e against the installed program

`GOOFI_E2E_BIN=<root>/versions/3.0.0/goofi[.exe]`, PATH with node alone (and the system).

- Linux (24.04 and 22.04, three jobs): 86 tests, 79 passed, 7 skipped by the specs' own conditions
  (`hasTouch`; no sequencer for a virtual MIDI port), 0 failed (job 151805670103 L652-L654, job
  151845675266 L740-L742, job 151893457391 L741-L742).
- Windows x64, two jobs: 7 failed in both (job 151846749503 L963-L973: 8 failed, the seventh plus
  `integrity.spec.ts:45` on phone-landscape; job 151893456811 L916-L925):
  - `agent.spec.ts:78`, `:214`, `:295`: the harness is `_sh`, a plain `sh`; the clean PATH has no
    `sh` on Windows. A test assumption, not the release form.
  - `console.spec.ts:7`, `save-options.spec.ts:9` (expects `C:\Users\RUNNER~1\...`, receives
    `C:/Users/runneradmin/...`), `socket.spec.ts:1309`, `viewer.spec.ts:393` (`fits` expected,
    `608x608 texels of 1024x1024` received). Not traced. ci.yml runs the browser suite on Linux
    only, so there is no Windows control run of a development build.
- The plugin suite starts `target/debug/examples/plugin_host`, a test host that is not part of the
  release form: it did not start on either OS.
- No spec writes a `.rs` node: no test waits on a Rust node build. Windows Arm: not run (one
  runner, time).

## 6. Wheels (from PyPI, `uv pip compile --only-binary :all:`)

Method: `S/r16/R/wheels/wheels.sh`. For each target and interpreter: the closure of the bundles'
requirement files (FT: each `requirements.txt`; GIL: those and each `requirements-gil.txt`), then
each pinned package alone, `--only-binary :all: --no-deps`. Floors: manylinux_2_28, macOS 14.0.
The git requirements (biotuner, depth-pro-2) are not on the index: a wheel per target from CI.

| Target | FT 3.14t: no wheel | GIL 3.12: no wheel |
|--------|--------------------|--------------------|
| Linux x64 | python-rtmidi 1.5.8 | none (177 pins) |
| Linux Arm | python-rtmidi | none (177) |
| Windows x64 | python-rtmidi | none (159) |
| Windows Arm | python-rtmidi, llvmlite 0.50.0, numba 0.68.1 | does not resolve: torch has no win_arm64 wheel (depth-pro-2 needs torch>=2.7; image, image-generation, texture need torch>=2.6); cyndilib (graphics) has none. Of the files that resolve: google-crc32c 1.9.1, python-rtmidi |
| macOS Arm (14.0) | python-rtmidi | opencv-contrib-python 5.1.0.95 (its wheel needs macOS 15.0) |
| macOS Intel (14.0) | python-rtmidi, llvmlite, numba | does not resolve (torch 2.15.0: wheels for manylinux_2_28 x86_64/aarch64, macosx_14_0_arm64, win_amd64 only). Of the rest: cryptography 51.0.1, llvmlite, numba, sentencepiece 0.2.3 |

python-rtmidi (signal bundle) has no free-threaded wheel on any target; it built from source on
Linux and Windows x64 and failed on Windows Arm. numba and llvmlite reach the FT tier through
antropy, dcor and emd. The CI install on Windows Arm agrees (job 151846751027 L289-L365): the FT
files of biotuner, complexity, harmonic-geometry and signal fail (llvmlite, python-rtmidi); the GIL
files of signal, ai, graphics, image-generation and image fail.

## Open points

1. Release build at HEAD (5e913f4 and later) stops in goofi-bridge's build script (`goofi_sdk`
   not found for the shipped node BandFilter.rs), Linux 22.04 and Windows Arm, one run each. For
   the integration agent. Every result here is of 9ae3adc (`RP_SOURCE: 5e913f4^`).
2. Shader frame on Windows: x64 13 of 21, Arm 5 of 21 over three jobs each; Linux 20 of 20. Not
   the policy (fails with no policy). goofi reports no error and logs nothing; `node snapshot`
   says `nothing cached for this slot yet`. A defect, not traced.
3. The shipped native nodes under the stand-in: 85 unsigned DLLs that goofi writes at boot to
   `<runtime>\3.0.0\build\out\<key>\`, each blocked (3077 and 3033, NotSigned, by goofi.exe), in
   every profile. 5e913f4 replaces them by one runtime library (`goofi_rt.dll`) that goofi also
   writes at boot, so the same class stays open until that library ships signed in
   `versions/<v>` and is loaded from there.
4. First start: 64 to 105 s, most in `Preparing native nodes` (61.6 s Linux, 104.0 s Win x64,
   71.8 s Win Arm). A second start in the same home: 4 s (distributions). One run per number.
5. libasound.so.2 is NEEDED: no start on a Linux without ALSA (five of five distributions).
6. `opencv-contrib-python` on the GIL tier needs libxcb and libGL: cv2 does not import on any of
   the five distributions.
7. The start-time package check (`main.rs:628-680`) needs the network and git; goofi.patch makes
   its errors not fatal. The lead decides whether a release runs it at all.
8. `sweep_runtime` removes `versions/` and `components/` in the runtime root (first run of five
   Linux jobs: REMOVED each time). It matters if the macOS install root is the runtime root.
9. Wheels: python-rtmidi has no FT wheel anywhere; llvmlite and numba none for FT on Windows Arm
   and macOS Intel; torch none for Windows Arm and macOS Intel (so ai, image, image-generation,
   texture GIL files do not resolve there); cyndilib none for Windows Arm; git requirements
   need CI wheels.
10. signtool refuses 7 (x64) or 9 (Arm) Tcl/Tk and zlib1 DLLs of the PBS trees. Either the reason
    is fixed or the trees ship without tkinter.
11. ASIO: asio-sys does not build on the hosted Windows runners with today's SDK and LLVM.
12. Windows e2e: 7 failures in two of two jobs; 3 need `sh` on PATH (test assumption), 4 not
    traced (no Windows control run exists).
13. Linux GIL tree: 7 GiB on disk, 3.3 GiB packed (torch with CUDA from PyPI). The CPU index of
    torch would make it smaller; not measured.

Task-3 items of F-feature-matrix.md that are mine:
- 1 (embedded FT Python and PyPI extensions in a hardened-runtime goofi): not measured; mac.sh
  holds the variants (ad hoc; design `runtime,library` + allow-jit + disable-library-validation;
  `runtime`; `runtime,library` with each entitlement alone and with none), each five runs, plus
  five direct imports of numpy and PIL per interpreter. Waits on a mac job.
- 2 (libpython from `components/python-<v>` by the signed program): shown on 3 runners (Linux
  x64 by RUNPATH, Windows x64 and Arm by the DLL beside the test-signed program, enforced, 5 of
  5). macOS waits on a mac job; macOS Intel and Linux Arm not built.
- 3 (the real goofi, release form, under the enforced stand-in): done, section 3.
- 6 (NEEDED list, five distributions): done, section 4: libasound and glibc are findings.
- 9 (wheel coverage per target): the list is done (task 6); CI-built wheels for the missing
  packages are not.
- 12 (the Windows situations in CI): not started; it is a ci.yml change outside my paths.

## Not verified

- macOS: no mac job ran past the build (the queue of macOS runners; my earlier build defects).
  The hardened-runtime variants and the entitlement answers are not measured. mac.sh is ready.
- macOS Intel and Linux Arm: not built.
- Real Smart App Control: not used; only the stand-in. The hosted Windows runners are a floor.
- The sweep collision on macOS: shown on Linux with the macOS layout's names, not on a Mac.
- The fix of the sysconfig LIBDIR for builds against a shipped tree: not tested.
- `opencv-contrib-python-headless` as the cure for the cv2 import: not tested.
- ffmpeg as a component: not built; video recording not tested.
- tests/e2e on Windows Arm: not run.
- The ASIO cold-cache failure in ci.yml: a hypothesis from these runs, not run in ci.yml.
- The cause of the shader failures on Windows and of the slow first start.
- Times are single CI runs with sccache in an unknown state: no speed claim is made from them.
- goofi-cli with goofi.patch was compiled only in CI (no local cargo build of goofi-cli); the
  supervisor and init crates passed `cargo clippy -D warnings` locally.

## Proposed text for roadmap/distribution.md

```
### The release form (measured in round 16)

Decisions:
- `goofi_supervisor::layout` finds the components from the program's own path: the install root
  is the parent of `versions/` when the program runs from `<root>/versions/<v>/`, and
  `component(name, pin)` is `<root>/components/<name>-<pin>`. uv, the two interpreters and
  PYTHONHOME come from there; PATH and the runtime's venvs serve a development build only. The
  pins (`PYTHON_FT`, `PYTHON_GIL`, `UV`) live in `layout`.
- The install root is never the runtime root: `sweep_runtime` removes every other folder there.
- The Linux release is built on glibc 2.35 or older (ubuntu-22.04 or a manylinux_2_28 image).
- A release start does not check or install packages: its trees are complete. A failed check
  in a development start is said, and the start goes on.
- The Python trees are moved into `components/` after uv installs them; the build sets the
  link path and the macOS install name of libpython itself.

Remaining work:
- libasound is loaded at run time, so a Linux without ALSA starts (browser clock).
- The GIL bundles name `opencv-contrib-python-headless`, or say why a window is needed.
- CI builds wheels for the git requirements (biotuner, depth-pro-2) and for python-rtmidi on the
  FT tier; Windows Arm and macOS Intel list the bundles that cannot install (torch, cyndilib,
  llvmlite and numba on FT).
- The trees ship without tkinter and Tcl/Tk, or signtool's refusal of those DLLs is fixed.
- The runtime library of native nodes ships signed in `versions/<v>` and is loaded from there:
  under the stand-in every DLL that goofi writes at boot is blocked (3077, NotSigned).
- The release build at 5e913f4 stops in goofi-bridge's build script (`goofi_sdk` not found).
- First start: 64 to 105 s in `Preparing native nodes`; a second start: 4 s.
- The shader frame on Windows (x64 and Arm) does not arrive in some runs; no error is reported.
- ASIO: asio-sys does not build with today's SDK on the hosted Windows runners.
- An ffmpeg component; macOS (hardened runtime, entitlements per load), macOS Intel and Linux
  Arm are not measured yet.
```
