# Distribution: install, update, and run-time nodes under Smart App Control

goofi is development-only today: it builds with `cargo`, `npm` and `uv` from PATH. This feature
makes goofi a regular installed program on Linux, Windows and macOS, with the Rust compiler in
the bundle, an update button in the frontend, and full function on a Windows PC with Smart App
Control (SAC) on.

Status. The node path is in goofi: `goofi_build` compiles a Rust node to objects with one `rustc`
call and links them in memory against one runtime library (see `AGENTS.md`). Everything else in
this file is a decision of the study (2026-12-08 to 2026-12-14) and is not built. The study's
prototypes, probes and reports are on the branch `claude/affectionate-albattani-giwcir` and
nowhere else. Every number in this file is the study's, from hosted runners with a test signer,
and was not measured again.

## Constraints

- One install and one update procedure for each OS, through a standard pathway. No administrator
  rights, no change of a system setting, no third-party prerequisite (no Docker, WSL, Visual
  Studio Build Tools, Xcode tools, Node.js, system Python or rustup).
- A node that the user writes at run time has the speed and the features of a native node, with
  SAC on, and is wrapped safely.
- One path for a node on every OS. Only what the OS forces differs, behind one small interface
  (`objload/os`). The bundling and the install differ by OS.
- The frontend runs in the user's default browser.
- goofi's release files can be signed. A file made on the user's machine cannot: SAC blocks a
  node as a DLL (error 4551), a program built on the machine, and a signature made there.

## Decisions

### What a release holds

- A release is made and signed by CI, one for each OS and architecture. Nothing that the OS
  loader reads is made on the user's machine.
- The install root, per user: a small launcher (`goofi`), one immutable tree for each goofi
  version (`versions/<v>`), and one tree for each component with a version of its own
  (`components/<name>-<v>`): the node toolchain, `uv`, the two interpreters, `ffmpeg`.
- The node toolchain is the minimal set for one `rustc` call: `rustc`, its driver library, the
  standard library with its `.rmeta` files, the SDK rlibs with the crates a node may use, and the
  proc-macro libraries of the SDK. A node file needs no cargo, no linker and no network. On
  Windows goofi signs these files: the Rust project's toolchain has no signature.
- The runtime library lies in the version tree (`rt/<tag>/`), signed. goofi loads it from there
  and writes none (`layout::beside_program`). The objects of the shipped nodes lie there too:
  one path for every Rust node.
- Windows judges the signed program and the signed runtime DLL, and nothing else of a node load.
- goofi's binaries use the dynamic C runtime, and the installer puts `vcruntime140.dll` (signed
  by Microsoft) beside the program. A node's objects bind `memcpy`, `memmove`, `memset` and
  `memcmp` to it: with the copy of the static C runtime a node that only copies reads 1.05 to
  1.20 of today's library, and 1.00 to 1.03 with the DLL's.

### The node path

- **The gate is a declaration and a consent check, not a sandbox.** The loader sorts the names
  that the reached code imports into classes, and refuses a node whose grant does not hold a
  class, with the chain of functions that reaches the name. It does not limit what a granted
  class does, or CPU, memory and stack, and a soundness bug of the compiler defeats it. No form
  of hard containment reached native speed: Wasmtime (19 % to 112 % slower on four of seven
  rows), wasm compiled back to Rust or C (1.03 to 1.17), a child process that the OS confines
  (native code, but a process hop for each call: 2.5 to 8 times on a light call).
- **Reload.** An edit unmaps the image of the build before when its last hold goes. The runtime
  library counts the holds: a thread that the image started, a thread-local value whose
  destructor has not run. The addresses of a dropped image stay reserved with no access, up to
  256 MiB, so that a stale call faults.
- **A full thread-local arena is not a refusal.** The host builds that node again with the call
  model of thread-locals (`-Z tls-model=emulated`) and loads it. Only an image past the arena
  pays for it (an access costs 1.8 to 2.8 times).
- **Panics and Windows shadow stacks.** The `catch` of the SDK entry is code of the signed
  runtime library and needs no registration. A `catch` in node code is registered by a second
  goofi process before the node runs: Windows refuses the registration that a process makes for
  itself. A Rust program has no shadow stacks unless it takes the `/CETCOMPAT` mark.
- **macOS.** The program needs the `com.apple.security.cs.allow-jit` entitlement.
- **Speed.** The replies of the objects and of a linked library are bit-equal. On the runners
  that resolve 5 %, every row of the objects is inside 5 % of the library. "Inside 5 %" is not
  the owner's rule yet.

### The trust gate

- A session has one trust state: `own`, `restricted` or `trusted`. A patch that this install
  saved opens as `own`. Any other patch opens `restricted`.
- `restricted` stops: the build and the probe of workspace `.rs` and `.py` files, expressions,
  requirement installs, agent start, patch skills, `library save`, and every shipped node whose
  class set is not empty. The patch opens, shows its graph and plays what needs no code.
- The mark is a tag inside the `.gfi`: an HMAC-SHA256 over the sorted content hashes, with a
  32-byte key of this install (`~/.goofi/trust.key`, mode 0600). A patch that was edited outside
  goofi, or that comes from another machine, has no valid tag.
- Ops: `session code` (what a patch would run), `session trust`, `plugin trust`. A grant from
  the CLI or MCP is a request that the user confirms in the browser window.
- A patch holds its capability classes; the one grant of today (`goofi_build::grant`) becomes
  the patch's.
- Windows gives no origin answer: `WldpCanExecuteFile` answers the same for a local file and for
  a file with the mark of the web.

### Bundles with dependencies

`library.md` says that a Rust bundle is a Cargo package and may use crates outside the SDK.

- The bundled, signed `cargo` drives the build, with goofi as its `RUSTC_WRAPPER`. No linker
  runs. A library crate becomes an rlib, and the loader links the objects of the rlibs with the
  node's objects.
- A build script becomes objects. The program that cargo starts for it is a hard link to the
  signed goofi program, which links the objects in memory and calls their `main`, under the
  grant of a program and never in goofi's process.
- A proc macro comes only from a prebuilt, signed set that a lock of goofi pins. A bundle that
  needs another macro is refused by name.
- A crate that the runtime library holds resolves to the runtime's version and features.
- goofi reads artifact paths from cargo's own messages, never from a fixed directory.
- A plain crate needs no grant: of 86 crates that a node author is likely to name, 66 ask no
  class, 18 ask classes of the normal grant and 2 ask `system` (Linux x86-64).
- Git for `library install`: gitoxide over HTTPS in the goofi program, no `git` program.

### C code in a dependency

- The signed goofi program is the C front by its file name (`goofi-cc`): it compiles only, and
  rustc puts the C objects into the rlib.
- One bundled C compiler (zig) for every user is rejected by the owner (2026-12-14): its code is
  up to 1.25 times slower than the system's own compiler on some libraries (zstd on Windows
  x64, soxr on Linux), and no flag removes those rows.
- Next: the release makes the C objects of the libraries it knows with each system's own
  compiler, signs them into an index, and `goofi-cc` answers a compile call from the index. A
  prototype exists and its rows are not read (round 17, paused).

### Device access

- `goofi_sdk::device`, implemented in the host, the same for every node form: a node declares
  device params, the user picks a device, the node opens a slot and reads stamped frames from a
  bounded ring. Kinds: Bluetooth LE, serial, MIDI, HID, UDP, TCP, WebSocket, GPU passes.
- A device class is a capability class: the patch holds it or the node is refused.
- A bundle that brings device code of its own (serialport, midir, btleplug, socket2, wgpu) needs
  the class `system`. The user gives it for one bundle, with the list of system libraries that
  the bundle names; a patch cannot hold it. A name binds only from a library that the grant
  names. This grant is consent, not containment.

### Python tier

- Windows: the release pipeline signs every PE file without a signature in both interpreter
  trees and in every wheel of the pinned bundle closure, and serves the wheels from one static
  index. goofi installs with `uv` under `--require-hashes`.
- goofi starts a Python tool as `python -m <tool>`: a console-script launcher that `uv` writes is
  unsigned and blocked.
- A requirement from git becomes a wheel of goofi's index, built by CI from a pinned commit.
- A package install is approved through an op that the frontend asks, not a terminal prompt.
- Linux and macOS install the same lock from PyPI as today.

### Install

- Windows: a per-user Inno Setup installer (`PrivilegesRequired=lowest`, into
  `%LOCALAPPDATA%\Programs\goofi`), signed through Inno's `SignTool` hook, published on the
  release page and as a winget manifest with `RequireExplicitUpgrade: true`. The updater writes
  `DisplayVersion` under HKCU.
- Linux: `install.sh` from the release page (the rustup and uv pattern). It checks the launcher
  archive against a SHA-256 that the script carries, installs into `~/.local/lib/goofi`, links
  `~/.local/bin/goofi` and changes no shell profile. glibc only. No Flatpak, AppImage or package
  repository.
- macOS: a signed and notarized `Goofi.app` in a disk image, and a cask in goofi's own tap. The
  bundle is never written after install: it holds a fixed Mach-O stub, the launcher and the
  shipped tree, and the version trees are in `~/Library/Application Support/goofi/versions/<v>`.
- Start from an icon: `goofi open` starts the server with no console if none runs, waits for
  ready and opens the default browser. A second start opens the page of the goofi that serves.
  A refusal is one page in the default browser. A "Quit goofi" op ends the server. `goofi` and
  `goofi serve` still only print the URL.
- Uninstall removes the install root and the runtime directory. It keeps `~/.goofi`.
- A program that listens on the LAN starts from a path that does not change with the version
  (Windows Firewall).

### Update

- The frontend button calls `update check` and `update apply`, the same ops as the CLI, for
  every door (installer, script, winget, cask).
- `apply` downloads a manifest and its detached minisign signature, checks the signature before
  it parses the manifest, refuses an older version, checks each archive and each unpacked file,
  and starts the new program once with `--probe`. The running version is not touched.
- The launcher tries the new version at the next serve start. It writes that the trial began,
  durably, before it starts the version. The version writes a ready mark when its server is
  bound, before its first answer; from that write the version is kept.
- One thing is a verdict about a version on trial: the launcher saw the process that it started
  end with a failure, or stay silent for 60 s, with no ready mark, no stop request and no
  refusal. The launcher writes its reason first and reads the mark after; the version writes
  the mark first and reads the reason after. So a version that serves is never the one removed.
- A trial with no record of its end (the machine went down) is not tried again by itself and not
  removed: the version before starts, and the page asks "try again" or "discard" (`update
  retry`, `update cancel`). No count of starts decides.
- A stop request, an exit with 0 before ready, and a start that the environment refuses (exit
  code 69: the port is held, a record cannot be written) are not verdicts.
- A record read answers absent, refused or damaged. Refused decides nothing.
- A new tree is written first, then flushed whole, then renamed durably, before the step that
  depends on it. A pointer is written beside itself and renamed in. One lock serves download,
  staging, trial and cleanup. The launcher is replaced by rename after a SHA-256 check.
- What a system forces to differ is one module (`os`): durable rename, flush, free space, the
  program path, the stop request, the opener of the browser.
- Keys: two offline root keys sign a keyring; one CI release key signs manifests. A new keyring
  needs the current roots, its own roots and a higher serial.
- A restart is refused while a recording runs, unless the user confirms.
- The protocol before this one (a ready file for one launcher, a count of trial starts) lost
  the update in 8 of 80 cycles on Windows x64.

### Signing

- Windows: one public code-signing identity for goofi's own files: the launcher, the program,
  the runtime DLL, the node toolchain, the installer with its inner setup and uninstaller, and
  the unsigned files of the Python index.
- macOS: Developer ID and notarization for the app and every Mach-O file in it.
- All platforms: the release manifest carries a minisign signature. The update trusts that
  signature and not the transport.
- Signing is a CI step of every release.

### Outside the node path

- Scope of the SAC promise: goofi and every file goofi ships or builds never hit Smart App
  Control. A native binary of another vendor that the user adds (a Python package outside
  goofi's index, a VST3 plug-in, an ASIO driver, an agent CLI) passes or fails on that vendor's
  signature.
- A refused foreign binary is reported, not fatal. Every load of a foreign binary goes through
  one function for each platform; Win32 codes 4550 to 4559 and 4580 to 4582 mean "refused by
  code integrity". The message names the file and its signer, and the patch keeps running.
- Video: `ffmpeg` is a component that goofi's CI builds and signs, found through
  `layout::tool(Tool::Ffmpeg)`, with the hardware encoders `h264_mf` and `h264_videotoolbox`.
- Plugins ship `frontend/dist/index.js` and its assets, built by the author. goofi runs no
  `npm` at run time.
- Linux devices: `install.sh` stays unprivileged. A separate `goofi-devices` package installs
  one udev rule with `TAG+="uaccess"` for listed biosignal boards.

### Rejected

- **WebAssembly as the node path**, and goofi itself as a WebAssembly program: speed (above).
- **goofi itself as unsigned objects that a signed launcher links**, to update with no new
  signature. A release is the publisher's code and carries the publisher's signature.
- **An update built by the bundled compiler**, **cargo with a linker on the user's machine**,
  **a signature made on the user's machine**, **a node as a DLL**: SAC blocks each.
- **A loader of goofi's own for third-party binaries** (Python wheels). It hides unknown code
  from the control that the user chose.
- **A setting the user must change**: SAC off, Developer Mode, a Defender exclusion, an
  administrator install, a group. **Docker, WSL, a virtual machine.**
- **A cache of the link on disk.** Every program of the user can write a file of the user, so a
  file cannot hold a trusted plan, class set or image.
- **MSIX or the Microsoft Store as the main channel.** Store policy 10.2.2 forbids a product
  that changes its function by code it brings in later.
- **Python in WebAssembly (Pyodide).**

## Remaining

The node path. Each item marked (study) has a prototype on the study branch.

- **Unmap on edit** (study). goofi keeps every image for the life of the process
  (`goofi_build::load`), so each edit of an in-process node adds an image, and a node with a
  thread-local takes a new place of the 16 KiB arena with each edit until the loader refuses.
  The hold count, the arena generations and the retired ranges are in the loader; the owner of
  a build must drop its image, and a thread must run the destructors of its values when the
  host drains them.
- **The call model past a full arena** (study): the second build and the `emutls` side of the
  runtime library.
- **The memory functions on Windows** (study): the dynamic C runtime for goofi's binaries, and
  `memcpy` and its family bound from the `vcruntime140.dll` beside the program. Today the
  runtime library is built with the static C runtime.
- **Shadow stacks** (study): the `/CETCOMPAT` mark and the registration of a node's own `catch`
  by a second process.
- **Windows runs no situation** (`windows-cleanup.md`): its CI job boots, which builds and
  links the shipped nodes. The macOS job runs the node situations. The study's driver ran 97
  loader cases on both, under the enforced stand-in policy and the hardened runtime; the cases
  that goofi's nodes do not reach have no situation.
- **Frame names.** An image has no file, so a backtrace through node code has no names, and a
  debugger or a profiler needs a symbol map that goofi writes (the symbolizer: study).
- **Objective-C in a node.** The Mach-O reader refuses an object with selector references (the
  binding: study). A dependency that calls an Apple framework needs it.
- **Load time** (study: a memo of the link in memory). The first load of a large bundle takes
  28 to 115 ms by system, where a library opens in 3 to 8 ms.
- **The capability classes of a patch** and the trust gate: state, tag, ops, the restricted mode
  in each engine, the browser confirmation (study: a prototype and its test suite).
- **The `system` grant and `goofi_sdk::device`** (study: the granted libraries of each OS and a
  device API prototype).
- **Bundles with dependencies** (study): the wrapped cargo, the objects of an rlib and the
  import records of a COFF archive, build scripts in memory, the signed macro set; then C code.
- **The toolchain without cargo.** The runtime library is built by `cargo` on the machine today
  (`goofi_build::runtime`). The release builds it and the SDK rlibs, and `Tool::Cargo` leaves
  the run-time path. The first build of the runtime library stopped in cargo's compiler probe
  in 2 of 4 runs on a new machine (study report, no cause).
- **The shipped nodes' objects in the release**, built with equal bytes, and the boot time of
  85 images.
- **The speed rule**, then rows on a real Windows PC and a real Mac. Open rows above 1.00: the
  audio call 1.02 to 1.04 on Windows on Arm and Linux x64. The study's reading: the node's own
  machine code differs between the two builds; make it equal first, then measure again.
- **The checked `syscall` on AArch64 Linux** holds the call numbers and was not run.

Release and install. Each has a prototype on the study branch (a stand-in program with the real
launcher, trees and update ops); none is in goofi.

- The release job: build, sign (`rt/<tag>/` and the toolchain included), the Python index with a
  pinned lock, the component trees, the manifest.
- The launcher, the version trees, the update ops, the keyring; the kill-point tests (65 cases
  and 51 planted defects in the prototype).
- The installers: Inno Setup, `install.sh`, `Goofi.app` and the cask.
- The icon start: the GUI-subsystem entry on Windows, the `.desktop` file, the Quit op, a
  dialog when the browser does not open. Not seen by a person yet.
- The ffmpeg component (three OSes, x64 and arm64); its encoder list and `goofi-record`'s must
  agree in one commit.
- The plugin loader without npm; `sdk/README.md` with it.
- Index wheels for the git requirements, and for packages with no wheel for a target.
- The refusal message for VST3, ASIO and Python imports.
- The `goofi-devices` rule and packages.
- macOS: the embedded free-threaded Python and its extension modules under the hardened runtime
  (which entitlement each load needs); how the signed program finds `libpython`.
- The needed libraries of a Linux release program (ALSA, JACK) on the five distributions.
- A durable apply costs 1.5 to 2 times an apply with no flush on Windows; its effect on a
  running recording is not measured.
- Legal review: NDI, Intel OpenMP, ASIO (an agent reports a GPLv3 option of the ASIO SDK since
  2025-10-15; check `audio-engine.md`), the software H.264 encoder, `depth_pro_2`, the copy of
  `vcruntime140.dll` in the installer.

## Open

Owner decisions. A recommendation is given where the study has one.

- **The reading of "wraps nodes safely".** The design is consent and declaration. If hostile
  patches must be contained, the cost is speed or a process boundary.
- **A contained tier.** Offer "run contained" for the Rust signal nodes of a patch of another
  person (a confined child, slower), or keep "stopped until trusted" only.
- **The system grant.** Accept that a bundle with OS code of its own runs after one consent that
  names its system libraries, with no containment. The alternative is `goofi_sdk::device` only.
- **A node's own GPU device** beside the engine's, or run-time GPU code as `.wgsl` only.
- **Bundles with dependencies.** Accept a signed cargo in the toolchain (about 10 MB for each
  OS). Which proc macros are in the prebuilt set. Build scripts run in memory, or are refused.
- **C objects.** What answers a compile call that the release's index does not hold. The
  study's proposal: the machine's own compiler when one is present; with none, a refusal that
  names the package.
- **Git.** gitoxide in the program (no SSH, no sparse checkout), or a signed MinGit.
  `library.md` says to bundle Git: the two files must agree after this decision.
- **A public code-signing certificate before the build starts.** It is the only way to show the
  node path under the real Smart App Control.
- **Crash isolation.** A node that the user edits runs in process, or in the hosted child as
  today for a signal node. In process is faster to reload; a child survives a stack overflow.
  Recommended: in process for audio as today, the child for a signal or graphics node until
  its first clean run.
- **`WldpCanExecuteFile` for the user's own files.** Recommended: ask and obey.
- **Trust grants from the CLI and MCP are requests** that the browser confirms: an exception to
  "one capability interface".
- **The Linux serial and HID administrator step**: the `goofi-devices` package, or the command
  in the device picker only.
- **Software H.264 fallback**: x264 in a GPL build, or OpenH264 from Cisco at first use.
- **An icon start opens a browser.** Today no start opens one.
- **Who holds the two root keys. Which legal entity signs.**
- **macOS**: the `allow-jit` entitlement. **Windows on Arm**: which bundles are absent or
  emulated. **Which Python build ships** (python.org or python-build-standalone).
- **A uv tool door (`uv tool install goofi`).** A wheel for each platform that holds the
  launcher as a script file, with no entry point. Recommended, and called useful by the owner
  (2026-12-14): an extra door, not in place of the native doors. It needs the PyPI name. Open
  row: on Windows on Arm `uv tool uninstall` right after a goofi command failed in 1 of 5
  rounds, with no cause.
- **A paid installer with an account** (the owner's idea, 2026-12-14). The source stays free to
  build with every feature; the signed installer and its updates are the paid goods. Downloads
  stay public. The server signs a licence record (account, `updates_until`) and the program
  holds the public key; a version runs in full when its release date is not after
  `updates_until`, else in a free tier that is one rule in the manager. The repository is
  `AGPL-3.0-only`, so contributions need a grant.
- **Any version, from goofi itself** (the owner, 2026-12-14). The server publishes a signed list
  of releases that never goes back; inside the newest list the user may choose any version, and
  an update with no choice takes only a newer one. To decide: what an older version does with a
  patch or a home that a newer version wrote, how many versions stay on disk, and whether a
  withdrawn version can still be installed.

## Not verified

- The node path under Smart App Control itself. The enforced runs used a stand-in policy with a
  test signer; Microsoft's rule set was read in audit mode. SAC accepts a publisher only through
  a public code-signing certificate, and the study had none.
- A Mac with System Integrity Protection on; notarization.
- Speed on a real PC and on macOS.
- A discrete GPU, Bluetooth with an adapter on Windows, a real 16 KiB or 64 KiB AArch64 Linux
  kernel, the contained child as a normal Linux user.
- The install doors with goofi itself: an install from the winget community source, a
  Developer ID app, a cask from a real tap.
- The update under a power loss: the flush order is proved by a trace only.
- Agent reports of the study that its lead did not run again: the class sets of the 86 crates
  outside Linux x86-64, the survey of `-sys` crates, the speed rows of the C and GPU nodes, the
  device API and trust gate prototypes, the round-17 C object index.
