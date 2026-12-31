# Distribution: install, update, and run-time nodes under Smart App Control

This feature makes goofi a regular installed program on Linux, Windows and macOS, with the Rust
compiler in the bundle, an update button in the frontend, and full function on a Windows PC
with Smart App Control (SAC) on.

Status. Two parts are in goofi (see `AGENTS.md`). The base of the node path: `goofi_build`
compiles a Rust node to objects with one `rustc` call and links them in memory against one
runtime library. The distribution: `goofi-dist <dir>` writes the release files, one unsigned
archive of a directory that runs with no tool of the machine; `install.sh` installs and
updates it; `tests/dist.sh` is the gate of both in CI on Linux x64, Windows x64 and macOS on
Apple silicon; the release workflow publishes the files for a tag. Everything else in this
file is a decision of the study (2026-12-08 to 2026-12-14) and is not built. The study's prototypes, probes, reports and its
long form of this file are on the branch `claude/affectionate-albattani-giwcir`. Commit
`a954f6a` of this repository holds a cleaned form of three loader parts that were cut from goofi
to keep the change small: the capability gate, the unmap with its holds, and a node's own
thread-locals. Every number here is the study's, from hosted runners with a test signer, and was
not measured again.

## Constraints

- One install and one update procedure for each OS, through a standard pathway. No administrator
  rights, no change of a system setting, no third-party prerequisite.
- A node that the user writes at run time has the speed and the features of a native node, with
  SAC on, and is wrapped safely.
- One path for a node on every OS. Only what the OS forces differs (`objload/os`).
- goofi's release files can be signed. A file made on the user's machine cannot: SAC blocks a
  node as a DLL (error 4551), a program built on the machine, and a signature made there.

## Decisions

- **A release** is made and signed by CI, one for each OS and architecture. The install root,
  per user, holds a small launcher, one immutable tree for each goofi version, and one tree for
  each component (the node toolchain, `uv`, the two interpreters, `ffmpeg`). The node toolchain
  is the minimal set for one `rustc` call: no cargo, no linker, no network.
- **The runtime library** lies in the version tree (`rt/<tag>/`), signed, with the objects of
  the shipped nodes. Windows judges the signed program and the signed runtime DLL, and nothing
  else of a node load. On macOS the program needs the `allow-jit` entitlement.
- **Safety is a declaration and a consent check, not a sandbox.** The loader sorts the names
  that a node imports into capability classes and refuses a node whose grant does not hold one.
  No hard containment reached native speed: Wasmtime (19 % to 112 % slower), wasm compiled back
  to Rust or C (1.03 to 1.17), a confined child process (2.5 to 8 times on a light call).
- **Trust.** A session is `own`, `restricted` or `trusted`. A patch that this install saved
  (an HMAC tag inside the `.gfi`, keyed by the install) opens as `own`; any other opens
  `restricted`, which runs no code of the patch until the user trusts it in the browser.
- **Reload.** An edit unmaps the image of the build before when its last hold goes (a thread it
  started, a thread-local value with a destructor). The addresses stay reserved with no access.
- **Bundles with dependencies.** The signed `cargo` drives the build with goofi as its
  `RUSTC_WRAPPER`; no linker runs. A build script is linked in memory by the signed program. A
  proc macro comes only from a prebuilt, signed set. C code: the release makes the C objects of
  the libraries it knows with each system's own compiler (one bundled C compiler is rejected:
  up to 1.25 times slower).
- **Device access.** `goofi_sdk::device`, implemented in the host: a node declares device
  params and reads stamped frames from a bounded ring. A bundle with device code of its own
  needs the class `system`, which the user gives for one bundle.
- **Python.** On Windows the release signs every unsigned PE file of both interpreters and of
  the pinned wheel closure, and serves the wheels from one static index. goofi starts a Python
  tool as `python -m <tool>`.
- **Install.** One door now, the same on the three systems: `install.sh` from the release page
  (`curl | sh`; Git Bash on Windows), into `~/.local`, per user. Every later door is a manifest
  that names an archive of the same distribution and runs no step of its own, because goofi
  makes what it needs in the home at its start: winget (a zip with a portable program), a Scoop
  bucket, a Homebrew tap or cask, a snap. Later: a signed and notarized `Goofi.app`, and
  `goofi open`, which starts the server with no console and opens the browser.
- **Update.** The frontend button calls `update check` and `update apply`, the same ops as the
  CLI. `apply` checks a minisign signature before it parses the manifest and does not touch the
  running version. The launcher tries the new version at the next start and keeps it from the
  moment the version writes its ready mark; only a failure or 60 s of silence that the launcher
  saw itself removes it. Two offline root keys sign a keyring; one CI key signs manifests.
- **Signing** is a CI step of every release: one public code-signing identity on Windows,
  Developer ID and notarization on macOS, minisign on the manifest.
- **Scope of the SAC promise.** goofi and every file goofi ships or builds never hit SAC. A
  binary of another vendor (a VST3 plug-in, an ASIO driver, a Python package outside goofi's
  index) passes or fails on that vendor's signature; a refusal is reported and is not fatal.
- **Rejected.** WebAssembly as the node path; goofi itself as unsigned objects; an update built
  on the user's machine; a node as a DLL; a loader of goofi's own for third-party binaries; a
  setting the user must change; Docker, WSL, a virtual machine; a cache of the link on disk;
  MSIX or the Microsoft Store as the main channel.

## Remaining

The node path. A prototype of each item is on the study branch.

- **The capability gate** (`a954f6a`): the classes, the refusal with its chain of functions,
  the checked versions of `syscall` and `dlsym`, and the check that a compile read no file
  outside the node's directory. Today a node binds any name of the runtime library and of the
  process, as a node library did before.
- **Unmap on edit** (`a954f6a`). goofi keeps every image for the life of the process, so each
  edit of an in-process node adds an image.
- **A node's own thread-locals** (`a954f6a`). Today an object with thread-local data is refused
  with the reason; std's thread-locals are reached. Past a full arena the study builds the node
  again with the call model (`-Z tls-model=emulated`).
- **The memory functions on Windows**: the dynamic C runtime for goofi's binaries, and `memcpy`
  and its family bound from the `vcruntime140.dll` beside the program (1.05 to 1.20 of a
  library's speed on a node that only copies, with the static runtime of today).
- **Shadow stacks**: the `/CETCOMPAT` mark, and the registration of a node's own `catch` by a
  second process.
- **Windows runs no situation** (`windows-cleanup.md`): its CI job boots, which builds and
  links the shipped nodes. The macOS job runs the node situations.
- **Frame names.** An image has no file, so a backtrace through node code has no names.
- **Objective-C in a node.** The Mach-O reader refuses an object with selector references.
- **Load time.** The first load of a large bundle takes 28 to 115 ms, where a library opens in
  3 to 8 ms. The loader maps every section; the study dropped what no entry reaches.
- **The trust gate, the `system` grant and `goofi_sdk::device`, bundles with dependencies.**
- **The speed rule**, then rows on a real Windows PC and a real Mac. Open rows above 1.00: the
  audio call 1.02 to 1.04 on Windows on Arm and Linux x64.

Release and install. The distribution, its installer and the release workflow are in goofi.

- The distribution today: the runtime library and the objects of the shipped nodes are files
  of it, unsigned. It holds what goofi cannot make again, and a start writes nothing into it:
  the Python installs and environments, their bytecode and the caches are in the home's runtime,
  made at a start. The first start in a home fetches the two Pythons (uv's release host,
  then GitHub), and the first start of a version numpy (PyPI), with the distribution's `uv`.
  Nothing removes the Python of an old pin. The fetches are unpinned beyond their versions
  and with no checksum of goofi's own; a start after it needs no network. A fetched Python has
  no signature of goofi's: the Python decision above needs the interpreters as a signed
  component of the release again. The Python packages of the node bundles come
  from the network at a start that a terminal approves, and each start asks again until they
  are there; a home that is wiped makes the environments again without those packages. The
  program's library search list names the build machine's Python install after the
  distribution's. No licence text of a carried component is in it.
- The Rust compiler and its standard library are most of the archive that is left. They can be
  a fetched component too: a pinned and checked download at the first start that builds a node.
- What the machine must have: the build machine's glibc or a newer one, and its macOS version
  or a newer one; `libasound.so.2` on Linux; on Windows the Visual C++ runtime that the program
  imports beyond `vcruntime140`.
- The release job signs nothing and has run for no tag yet. Open in it: the signature, the
  Python index with a pinned lock, the component trees, the manifest. The launcher, the version
  trees, the update ops, the keyring, the kill-point tests.
- The installer checks no signature and no checksum of its own: it trusts the release page's
  TLS. It stops no running goofi before an update; Windows refuses the update then. Its
  command is a shell script, which cmd and PowerShell do not start.
- The package manager doors (winget, Scoop, Homebrew, snap), `Goofi.app` and the icon start.
- The ffmpeg component (a video recording runs PATH's `ffmpeg` today); index wheels for the two
  archive requirements; the refusal message for VST3, ASIO and Python imports; the
  `goofi-devices` udev rule.
- macOS: the embedded free-threaded Python under the hardened runtime.
- Legal review: NDI, Intel OpenMP, ASIO, the software H.264 encoder, `depth_pro_2`, the copy of
  `vcruntime140.dll` in the installer.

## Open

Owner decisions. The study branch gives the reasons and, where it has one, a recommendation.

- The reading of "wraps nodes safely": consent and declaration, or containment at the cost of
  speed or a process boundary. A contained tier for the patches of another person.
- The `system` grant with no containment, or `goofi_sdk::device` only. A node's own GPU device.
- Bundles with dependencies: a signed cargo in the toolchain, the proc macro set, build scripts.
  What answers a C compile call that the release's index does not hold. gitoxide or MinGit.
- A public code-signing certificate before the build starts: the only way to show the node path
  under the real Smart App Control. Who holds the two root keys, and which legal entity signs.
- Crash isolation: a node that the user edits runs in process, or in the hosted child.
- Trust grants from the CLI and MCP as requests that the browser confirms.
- Software H.264 fallback. Which Python build ships. Windows on Arm: which bundles are absent.
- A uv tool door (`uv tool install goofi`). A paid installer with an account. Any version,
  installed from goofi itself.

## Not verified

- The node path under Smart App Control itself: the enforced runs used a stand-in policy with a
  test signer. A Mac with System Integrity Protection on; notarization.
- Speed on a real PC and on macOS. A discrete GPU, Bluetooth on Windows, a 16 KiB or 64 KiB
  AArch64 Linux kernel.
- The loader on Windows on Arm, an Intel Mac and AArch64 Linux: CI runs Linux x64, Windows x64
  and macOS on Apple silicon; the other three are type-checked only.
- The release workflow: no tag was pushed, so no run built the release profile, and no release
  page served a file to the installer. The installer under a power loss, and in a Git Bash
  that a person types in: CI runs it with `-y`, and the prompts ran in a Linux pseudo-terminal.
- The distribution on a machine that never held a build: the gate runs a debug build's
  distribution on the CI runner that built it, with the tools off PATH.
