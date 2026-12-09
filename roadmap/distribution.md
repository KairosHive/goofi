# Distribution: install, update, and run-time nodes under Smart App Control

goofi is development-only today: it builds with `cargo`, `npm` and `uv` from PATH. This feature
makes goofi a regular installed program on Linux, Windows and macOS, with the Rust compiler in
the bundle, an update button in the frontend, and full function on a Windows PC with Smart App
Control (SAC) on. Status: studied from 2026-12-08 to 2026-12-09; nothing is built in goofi. The
probe code of the study is in `.github/sac-probe/` on the study branch and goes away with it.

How the study measured. "Measured" means five runs of five that the study lead read.
- Windows: hosted runners (Windows Server 2025 x64, Windows 11 arm64) under two policies. The
  stand-in: an App Control policy made from the image's `SmartAppControl.xml` example, enforced,
  with one test signer in place of goofi's certificate, no cloud reputation. Microsoft's own
  policy: `SmartAppControlAuditNoISG.bin` (signed by Microsoft) in audit mode, read through
  CodeIntegrity event 3076 ("would be blocked").
- macOS: a hosted Apple silicon runner with System Integrity Protection off, code-signing flags
  forced by hand. This is a floor, not a proof.
- Linux: x86-64 on the study machine; AArch64 under qemu.

## Constraints

- One install and one update procedure for each OS, through a standard pathway. No administrator
  rights, no change of a system setting, no third-party prerequisite (no Docker, WSL, Visual
  Studio Build Tools, Xcode tools, Node.js, system Python or rustup).
- A node that the user writes at run time has the speed and the features of a native node, with
  SAC on, and is wrapped safely.
- The frontend runs in the user's default browser.
- goofi's release files can be signed. A file made on the user's machine cannot.

## Decisions

### What a release holds

- A release is made and signed by CI, one for each OS and architecture. Nothing that the OS
  loader reads is made on the user's machine.
- The install root, per user: a small launcher (`goofi`), one immutable tree for each goofi
  version (`versions/<v>`), and one tree for each component with a version of its own
  (`components/<name>-<v>`): the node toolchain, `uv`, the two interpreters, `ffmpeg`. An update
  that does not change a component does not download it.
- The node toolchain is the minimal set for one `rustc` call: `rustc`, its driver library, the
  standard library with its `.rmeta` files, the precompiled SDK rlibs with the crates a node may
  use, and the proc-macro libraries of the SDK. No cargo, no linker, no network and no build
  script run on the user's machine. On Windows goofi signs these files: the toolchain of the
  Rust project has no signature and gets event 3076 under Microsoft's policy (measured).
- goofi's own binaries link the C runtime statically (`VCRUNTIME140.dll` is not a part of
  Windows).

### Nodes: native objects linked in memory

A run-time-authored Rust node is native code that is never a file the OS loads.

- **Build.** One call of the bundled, signed `rustc` with `--emit=obj` against the precompiled
  SDK. Profile as today (opt-level 3, 16 codegen units, `panic=unwind`). The build step reads
  `--emit=dep-info` and refuses a node that reads an environment variable or a file outside its
  bundle at compile time. Measured on Windows x64 and arm64 under the enforced stand-in: one
  call makes object files and no PE file.
- **Load.** A loader of goofi's own links the objects in memory against ONE signed runtime
  library (std and the SDK closure as a Rust `dylib`) and a fixed list of C symbols. Six
  backends: ELF, COFF and Mach-O, each for x86-64 and ARM64. Pages are writable or executable,
  never both. Before it maps memory the loader refuses: a linker directive, a constructor, an
  import outside the runtime and the list, and an object made for another build of the runtime
  (the runtime exports a symbol whose name is a hash of the compiler, the flags and the SDK
  sources).
- **One public call.** `load(objects, runtime, grant)` is the only entry. The per-format loads
  become private when the loader moves into `goofi_build`.
- **What Windows judges.** The signed program and the signed runtime DLL, and nothing else.
  Measured under Microsoft's policy: the only events of a node load name the two files that
  carry the test signer. An unsigned runtime DLL is refused with error 4551 (measured).
- **macOS.** The program needs the `com.apple.security.cs.allow-jit` entitlement and maps the
  code with `MAP_JIT` (measured: without the entitlement the map fails). The layout grain is
  16 KiB on Apple silicon (measured: a 4 KiB layout ends the first node that writes a static).
- **Linux on AArch64.** The layout grain is 64 KiB, so 4, 16 and 64 KiB kernels work.
- **Speed.** Linux x86-64, five runs of nine rounds, the same request bytes to today's library
  and to the linked objects, replies bit-equal. Time of the objects over the library: Math 0.92,
  Math clamp 0.99, Filter 1.00, Fft 1.00, Psd 0.99, Reverb 0.94, Gain 0.98, BandFilter 0.56, the
  call alone 0.93 (signal) and 0.97 (audio). The control (objects at opt-level 1) gives 1.46.
- **A node's own `thread_local!`** is the one row that loses today: 1.58 times the library for
  each access on ELF, and 3.5 times with emulated TLS, which COFF and Mach-O need. See Remaining.
- **The shipped nodes** take the same path: their objects are built by the release and lie in
  the signed version tree. One path for every Rust node.
- **Reload.** An image can be unmapped, so a new build replaces the old one in process. An
  image that can start a thread or declares a thread-local stays mapped until its threads end.

### Nodes: what "wrapped safely" means here

1. **No file for Smart App Control, by a method the vendor accepts.** A signed program makes
   memory executable, as every JIT does. Measured under the enforced stand-in and under
   Microsoft's policy.
2. **No accidental harm to the host.** The wrapper's `#[forbid(unsafe_code)]` refuses `unsafe`,
   `#[no_mangle]`, `#[export_name]`, `#[link_section]`, `asm!` and any `allow`. A panic is an
   answer of the call. The runtime owns the one panic hook. A node cannot set the environment,
   change the directory or end the process: no grant holds those classes.
3. **A node asks for what it uses.** The loader reads the names an object imports and sorts
   them into classes: files, network, processes, threads, environment, time, stdio. A node
   whose patch does not hold a class is refused before its code runs. 79 of the 85 shipped
   nodes ask for nothing. The classes are the same on the six targets (agent report; the lead
   repeated the controls on Linux x86-64).
4. **Code from another person does not run until the user says so.** See the trust gate.

This is a declaration and consent check, not a sandbox. It does not limit what a granted class
does, or CPU, memory and stack. A soundness bug of the compiler defeats it; the Rust project does
not treat the type system as a security boundary. Hard containment of a hostile node at native
speed was not reached by any form the study measured:

- Wasmtime: 19 % to 112 % slower on four of seven rows after every fix.
- Node to wasm, wasm to Rust (`wasm2rs`), compiled by the bundled rustc: Filter 1.06 to 1.09,
  Emd 1.03 to 1.07, Psd 1.10 to 1.17, micro kernels up to 4.7.
- wasm2c with clang, SIMD and a segment register: Filter 1.06, Emd 1.07, and it needs a C
  compiler.

### The trust gate

- A session has one trust state: `own`, `restricted` or `trusted`. A patch that this install
  saved opens as `own`. Any other patch opens `restricted`.
- `restricted` stops: the build and the probe of workspace `.rs` and `.py` files, expressions,
  requirement installs, agent start, patch skills, `library save`, and every shipped node whose
  class is not `none`. The patch opens, shows its graph and plays what needs no code.
- The mark is a tag inside the `.gfi`: an HMAC-SHA256 over the sorted content hashes, with a
  32-byte key of this install (`~/.goofi/trust.key`, mode 0600). A patch that was edited outside
  goofi, or that comes from another machine, has no valid tag.
- Ops: `session code` (what a patch would run), `session trust`, `plugin trust`. A grant from
  the CLI or MCP is a request that the user confirms in the browser window.
- Windows gives no origin answer. Measured: `WldpCanExecuteFile` answers the same for a local
  file and for a file with the mark of the web, under every policy. Under an App Control policy
  with script enforcement it refuses every unsigned `.rs` and `.gfi` file, the user's own
  included; under Microsoft's SAC policy it allows all of them.

### Device access

- `goofi_sdk::device`, implemented in the host, the same for every node form: a node declares
  device params, the user picks a device, the node opens a slot and reads stamped frames from a
  bounded ring. Kinds: Bluetooth LE, serial, MIDI, HID, UDP, TCP, WebSocket, GPU passes.
- A device class is a capability class: the patch holds it or the node is refused.

### Python tier

- Windows: the release pipeline signs every PE file without a signature in both interpreter
  trees and in every wheel of the pinned bundle closure, packs each wheel again and serves the
  wheels from one static index. goofi installs with `uv` under `--require-hashes`. Measured
  under Microsoft's policy: 419 unsigned files of the closure get event 3076; the files that
  Python Software Foundation, Vizrt (NDI), Anaconda and Intel signed get none, so goofi adds no
  signature to those.
- goofi starts a Python tool as `python -m <tool>`. A console-script launcher that `uv` writes
  is unsigned and blocked (measured under the stand-in).
- A requirement from git becomes a wheel of goofi's index, built by CI from a pinned commit.
- A package install is approved through an op that the frontend asks, not a terminal prompt.
- Linux and macOS install the same lock from PyPI as today.

### Install

- Windows: a per-user Inno Setup installer (`PrivilegesRequired=lowest`, into
  `%LOCALAPPDATA%\Programs\goofi`), signed through Inno's `SignTool` hook (measured: with only
  the outer file signed it fails), published on the release page and as a winget manifest with
  `RequireExplicitUpgrade: true`.
- Linux: `install.sh` from the release page (the rustup and uv pattern). It checks the launcher
  archive against a SHA-256 that the script carries, installs into `~/.local/lib/goofi`, links
  `~/.local/bin/goofi` and changes no shell profile.
- macOS: a signed and notarized `Goofi.app` in a disk image, and a Homebrew cask with
  `auto_updates true`. The unit of update is the app, with the toolchain and interpreters inside.
- Start from an icon: `goofi open` starts the server with no console if none runs, waits for
  ready and opens the default browser. A "Quit goofi" op ends the server. `goofi` and
  `goofi serve` still only print the URL.
- Uninstall removes the install root and the runtime directory. It keeps `~/.goofi`.
- Windows Firewall: a program that listens on the LAN starts from a path that does not change
  with the version.

### Update

- The frontend button calls `update check` and `update apply`, the same ops as the CLI. The
  button applies updates for every door (installer, script, winget, cask).
- `apply` downloads a manifest and its detached minisign signature, checks the signature before
  it parses the manifest, refuses an older version, checks each archive and each unpacked file,
  and starts the new program once with `--probe`. The running version is not touched.
- The launcher tries the new version at the next serve start. The version becomes current when
  it reports ready. If it ends or stays silent, the launcher starts the version before and the
  page says why. The user can go back one version.
- A pointer is written beside itself and renamed in. A tree gets its name by one rename after
  its files are checked. One lock serves download, staging, trial and cleanup.
- The launcher is replaced by rename after a SHA-256 check from the signed manifest.
- Keys: two offline root keys sign a keyring; one CI release key signs manifests. A new keyring
  needs the current roots, its own roots and a higher serial.
- A restart is refused while a recording runs, unless the user confirms.

### Signing

- Windows: one public code-signing identity for goofi's own files: the launcher, the program,
  the runtime DLL, the node toolchain, the installer with its inner setup and uninstaller, and
  the unsigned files of the Python index.
- macOS: Developer ID and notarization for the app and every Mach-O file in it.
- All platforms: the release manifest carries a minisign signature. The update trusts that
  signature and not the transport.
- Signing is a CI step of every release. A fast development cycle is served by that automation.

### Outside the node path

- Scope of the SAC promise: goofi and every file goofi ships or builds never hit Smart App
  Control. A native binary of another vendor that the user adds (a Python package outside
  goofi's index, a VST3 plug-in, an ASIO driver, an agent CLI) passes or fails on that vendor's
  signature.
- A refused foreign binary is reported, not fatal. Every load of a foreign binary goes through
  one function for each platform. Win32 codes 4550 to 4559 and 4580 to 4582 mean "refused by
  code integrity". The message names the file and its signer. The plug-in or node is greyed and
  the patch keeps running.
- Video: `ffmpeg` is a component that goofi's CI builds and signs, found through
  `layout::tool(Tool::Ffmpeg)`, with the hardware encoders `h264_mf` and `h264_videotoolbox`.
- Plugins ship `frontend/dist/index.js` and its assets, built by the author. goofi runs no
  `npm`: remove the npm build from `plugins.rs` and `Tool::Npm` from the run-time path, and
  update `sdk/README.md`.
- Linux devices: `install.sh` stays unprivileged. A separate `goofi-devices` package (deb, rpm,
  AUR) installs one udev rule with `TAG+="uaccess"` for listed biosignal boards. Without it the
  device picker shows the one administrator command for this machine.

### Rejected

- **WebAssembly as the node path.** It loses speed on every measured form (numbers above). It
  agrees with the entry "wasmtime" under "Not to be done" in `audio-engine.md`.
- **goofi itself as a WebAssembly program under a small signed host.** The audio, graphics and
  device code is native and must stay native for latency. The host would hold most of goofi.
- **goofi itself as unsigned objects that a signed launcher links in memory**, to update with
  no new signature. One signed launcher always stays, and it would hold the least settled code.
  The whole program would lose the OS check of its code, module names in crash reports, and
  would look like a packer to security software. A release is the publisher's code and carries
  the publisher's signature.
- **An update built by the bundled compiler.** A program built on the machine is a file that
  SAC blocks (measured) and has no Developer ID on macOS.
- **cargo on the user's machine.** Build scripts and proc-macro DLLs made there are blocked
  (measured).
- **A signature made on the user's machine.** A certificate that only that machine trusts does
  not pass (measured).
- **A node as a DLL.** Blocked with error 4551 (measured).
- **A loader of goofi's own for third-party binaries** (Python wheels). It hides unknown code
  from the control that the user chose.
- **A setting the user must change**: SAC off, Developer Mode, a Defender exclusion, an
  administrator install, a group.
- **Docker, WSL, a virtual machine.**
- **MSIX or the Microsoft Store as the main channel.** The Store applies updates, and its
  policy 10.2.2 forbids a product that changes its function by code it brings in later.
- **Python in WebAssembly (Pyodide).** Few of the bundle's native packages exist there.

## Remaining

Loader and nodes:
- Thread-local access at native cost on the three formats. Direction: one arena in the runtime
  library's own TLS block, so that an access is one load and no call.
- Windows shadow stacks. Measured on x64: in a process with user shadow stacks (the program
  marked `/CETCOMPAT`, or the mitigation set by an administrator), a `catch` whose continuation
  is in loader memory ends the process with 0xC0000409. The registration call
  (`SetProcessDynamicEHContinuationTargets`) is refused for the own process (error 5). A Rust
  program has no shadow stacks by default, so goofi does not meet this unless it takes the mark.
  To measure: the registration by a second process; the `catch` of the SDK entry inside the
  signed runtime DLL.
- macOS ARM64: 4 of 85 nodes have one function with compact unwind only. Register compact
  unwind for the image or make the missing entries.
- Node names in backtraces and the counted unmap for COFF and Mach-O (done for ELF).
- Move the loader, the capability classes, the build step and the tag into `goofi_build`; make
  the per-format loads private; move the shipped nodes to the same path; drop the `cargo` build
  of nodes and `Tool::Cargo` from the run-time path.
- Speed rows on a real Windows PC and a real Mac. A hosted runner cannot prove a 5 % bound.
- The trust gate: state, tag, ops, the restricted mode in each engine, the browser confirmation.
- `goofi_sdk::device` and the host side of each kind.

Release and install:
- The release job: build, sign, the Python index, the component trees, the manifest.
- The launcher, the version trees, the update ops, the keyring; the kill-point tests on the
  Windows runners.
- The ffmpeg component (three OSes, x64 and arm64); a record test on a runner with no ffmpeg.
- The plugin loader without npm; a Playwright fixture with a prebuilt plugin and no npm on PATH.
- Index wheels for the git requirements; a closure test with no git.
- The refusal message for VST3, ASIO and Python imports; a fixture under the stand-in.
- The `goofi-devices` rule and packages; a VM test with a seat session.
- `goofi open`, the GUI-subsystem entry on Windows, the `.desktop` file, the Quit op.
- winget and Homebrew cask tests in hosted CI; an offline install and an uninstall test.
- Firefox and WebKit projects in the e2e suite.
- Check the ASIO licence statement in `audio-engine.md`: an agent reports that the ASIO SDK has
  a GPLv3 option since 2025-10-15.
- Legal review: NDI, Intel OpenMP, ASIO, the software H.264 encoder, `depth_pro_2`.

## Open

Owner decisions. A recommendation is given where the study has one.

- **The reading of "wraps nodes safely".** The design above is consent and declaration, not
  containment. If hostile patches must be contained, the cost is 3 % to 17 % of speed on the
  best measured form, or a process boundary for each node.
- **Crash isolation.** A node that the user edits runs in process, or in the hosted child as
  today. In process is faster to reload; a child survives a stack overflow. Recommended: in
  process for audio as today, the child for a signal or graphics node until its first clean run.
- **`WldpCanExecuteFile` for the user's own files.** Recommended: ask and obey. Under SAC it
  allows; under an enterprise policy with script enforcement node authoring is then off until
  the administrator allows the files, which is what that policy asks of a script host.
- **Trust grants from the CLI and MCP are requests** that the browser confirms. This is an
  exception to "one capability interface".
- **The Linux serial and HID administrator step**: the `goofi-devices` package, or the command
  in the device picker only.
- **Software H.264 fallback**: x264 in a GPL build, or OpenH264 downloaded from Cisco at first
  use.
- **An icon start opens a browser.** Today no start opens one.
- **Who holds the two root keys. Which legal entity signs.**
- **macOS**: the app as the unit of update, or version trees. The `allow-jit` entitlement.
- **Windows on Arm**: which bundles are absent or emulated.
- **Which Python build ships** (python.org or python-build-standalone, signed by goofi).

## Not verified

- Smart App Control itself, enforced, with its cloud, on a real PC. Microsoft's rule set was read
  in audit mode with no cloud reputation; the enforced runs used the stand-in.
- A public code-signing certificate. Every run used a test signer.
- A Mac with System Integrity Protection on; notarization; x86-64 macOS.
- Speed on Windows and macOS, and on any ARM64 machine.
- A real 16 KiB or 64 KiB AArch64 Linux kernel (qemu does not enforce the page size).
- Agent reports that the lead did not run again: the update prototype and its kill-point tests,
  the device API prototype, the capability classes on the Windows and macOS targets (a static
  scan on Linux), the trust gate prototype beyond its test suite, encoder numbers, package
  manager rules, licence statements.
- A test failure of the repository at `58533f6`:
  `running::a_cable_that_replaces_a_cable_takes_the_frame_of_the_one_it_replaced`. The cause
  was not examined.
