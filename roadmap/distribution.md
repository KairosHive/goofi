# Distribution: install, update, and run-time nodes under Smart App Control

This feature makes goofi a regular installed program on Linux, Windows and macOS, with the Rust
compiler in the bundle, an update button in the frontend, and full function on a Windows PC
with Smart App Control (SAC) on.

Status. Two parts are in goofi (see `AGENTS.md`). The base of the node path: `goofi_build`
compiles a Rust node with one `rustc` call and links it with the toolchain's `rust-lld` against
one runtime library; Windows opens no such library, goofi puts it in memory. The distribution:
`goofi-dist <dir> [<sign>...]` writes the release files, one archive of a directory that runs
with no tool of the machine, and signs its code with the command it is given; `install.sh`
installs, updates and removes it; `tests/dist.sh` is the gate of both in CI on Linux x64,
Windows x64 and macOS on Apple silicon; the release workflow builds, signs and gates the files
for a tag on main, and `tests/sac.ps1` is its gate of Smart App Control. No publisher identity
is set up, so a tag's files carry no signature; a run by hand signs with a test identity.
Everything else in this
file is a decision of the study (2026-12-08 to 2026-12-14) and is not built. The study's prototypes, probes, reports and its
long form of this file are on the branch `claude/affectionate-albattani-giwcir`. Commit
`a954f6a` of this repository holds the study's own loader, which linked the objects in memory on
every OS, with its capability gate, its unmap with holds, and a node's own thread-locals. It was
3,100 lines of low-level code and is not in goofi: `rust-lld` does that work. A number here is
the study's, from hosted runners with a test signer, and was not measured again, but the ones
under "Measured on 2027-01-01".

## Constraints

- One install and one update procedure for each OS, through a standard pathway. No administrator
  rights, no change of a system setting, no third-party prerequisite.
- A node that the user writes at run time has the speed and the features of a native node, with
  SAC on, and is wrapped safely.
- One path for a node on every OS. Only what the OS forces differs: Windows opens the finished
  library with goofi's own 250 lines (`goofi_build::link::mapped`).
- goofi's release files can be signed. A file made on the user's machine cannot: SAC blocks a
  node as a DLL (error 4551), a program built on the machine, and a signature made there.

## Decisions

- **A release** is made and signed by CI, one for each OS and architecture. The install root,
  per user, holds a small launcher, one immutable tree for each goofi version, and one tree for
  each component (the node toolchain, `uv`, the two interpreters, `ffmpeg`). The node toolchain
  is the minimal set for one `rustc` and one `rust-lld` call: no cargo, no network.
- **The runtime library** lies in the version tree (`rt/<tag>/`), signed, with the libraries of
  the shipped nodes. Windows judges the signed program, the signed runtime DLL, the signed
  compiler and the signed linker, and nothing else of a node load. On macOS a hardened program
  needs the `disable-library-validation` entitlement to open a node made on the machine.
- **Safety is a declaration and a consent check, not a sandbox.** goofi sorts the names
  that a node imports into capability classes and refuses a node whose grant does not hold one.
  No hard containment reached native speed: Wasmtime (19 % to 112 % slower), wasm compiled back
  to Rust or C (1.03 to 1.17), a confined child process (2.5 to 8 times on a light call).
- **Trust.** A session is `own`, `restricted` or `trusted`. A patch that this install saved
  (an HMAC tag inside the `.gfi`, keyed by the install) opens as `own`; any other opens
  `restricted`, which runs no code of the patch until the user trusts it in the browser.
- **Reload.** An edit closes the library of the build before when its last hold goes (a thread it
  started, a thread-local value with a destructor).
- **Bundles with dependencies.** The signed `cargo` drives the build with goofi as its
  `RUSTC_WRAPPER`. A build script is a library that the signed program puts in memory. A
  proc macro comes only from a prebuilt, signed set. C code: the release makes the C objects of
  the libraries it knows with each system's own compiler (one bundled C compiler is rejected:
  up to 1.25 times slower).
- **Device access.** `goofi_sdk::device`, implemented in the host: a node declares device
  params and reads stamped frames from a bounded ring. A bundle with device code of its own
  needs the class `system`, which the user gives for one bundle.
- **Python.** On Windows the interpreters are the Python Software Foundation's own builds, from
  its NuGet packages, which Smart App Control runs as they are. numpy is a wheel of the
  distribution, which the release signs. goofi starts a Python tool as `python -m <tool>`.
  goofi signs no other package (owner, 2027-01-01). The packages of the node bundles and the
  ones that a user adds come from PyPI, and most of their files have no signature: under
  Smart App Control they depend on the answer of Microsoft's cloud, and goofi reports a node
  whose package is blocked as unavailable. A set that the release signs would not cover what a
  user adds at run time, and would hold each package at the release's version.
- **Install.** One door now, the same on the three systems: `install.sh` from the release page
  (`curl | sh`; Git Bash on Windows), per user. It installs, updates and removes, and takes
  no option: one screen of rows, and one row is one text for every caller. A person chooses
  at a terminal, which is where the output is a terminal and its keys can be read: a tool
  that takes the output, as most tools of an agent do, fails that test with no variable of an
  agent, and an agent with a terminal of its own is a person to it. Every other caller
  gets the rows printed with their variables and nothing changed, and runs an action by
  `GOOFI_INSTALLER_MODE`, with `GOOFI_INSTALL`, `GOOFI_HOME` and `GOOFI_REMOVE_FILES` for the
  settings (owner, 2027-01-02). So a job names its action too. The two places are settings of
  a new install: a user has one goofi, which the installer knows by its toolchain and the
  `home` file that it wrote, and it replaces and removes no other directory. With a goofi
  found, on PATH or by the record of a new terminal's PATH, another directory in
  `GOOFI_INSTALL` stops the script; with none found the variable also names a goofi that is
  on no PATH.
  goofi is in two places, the program directory (`~/.local/share/goofi`) and its home
  (`~/.goofi`); an install takes another for each. The installer writes the
  home beside the program (`home`), and goofi reads it there unless `GOOFI_HOME` names one.
  The installer offers no headless install: the app is 2.4 MB of the program, and an archive
  with no app would double the release files (owner, 2027-01-01). No build makes a goofi
  without the app; `--headless` is a choice of a start (owner, 2027-01-02). The program directory is on
  the PATH of new terminals: one
  line in the start files of sh, bash and zsh, and on Windows the PATH of the user in the
  registry. Every later door is a manifest
  that names an archive of the same distribution and runs no step of its own, because goofi
  makes what it needs in the home at its start: winget (a zip with a portable program), a Scoop
  bucket, a Homebrew tap or cask, a snap. Later: a signed and notarized `Goofi.app`, and
  `goofi open`, which starts the server with no console and opens the browser.
- **Update.** The frontend button calls `update check` and `update apply`, the same ops as the
  CLI. `apply` checks a minisign signature before it parses the manifest and does not touch the
  running version. The launcher tries the new version at the next start and keeps it from the
  moment the version writes its ready mark; only a failure or 60 s of silence that the launcher
  saw itself removes it. Two offline root keys sign a keyring; one CI key signs manifests.
- **Signing** is a step of `goofi-dist`, with the command that the release workflow gives it:
  every file that the system loads as code, in the tree and in each wheel. One public
  code-signing identity on Windows, Developer ID and notarization on macOS, minisign on the
  manifest. Linux has no signature that the system reads.
- **Scope of the SAC promise.** goofi and every file goofi ships or builds never hit SAC. A
  binary of another vendor (a VST3 plug-in, an ASIO driver, a Python package other than
  numpy) passes or fails on that vendor's signature; a refusal is reported and is not fatal.
- **Rejected.** WebAssembly as the node path; goofi itself as unsigned objects; an update built
  on the user's machine; a node as a DLL that Windows opens; a loader of goofi's own for third-party binaries; a
  setting the user must change; Docker, WSL, a virtual machine;
  MSIX or the Microsoft Store as the main channel.

## Remaining

The node path. A prototype of each item is on the study branch.

- **The capability gate** (`a954f6a`): the classes, the refusal with its chain of functions,
  the checked versions of `syscall` and `dlsym`, and the check that a compile read no file
  outside the node's directory. Today a node binds any name of the runtime library and of the
  process.
- **Close on edit.** goofi keeps every node library open for the life of the process, so each
  edit of an in-process node adds one.
- **A node's own thread-locals on Windows** (`a954f6a`). Linux and macOS give a node its own; on
  Windows a node with one is refused with the reason. std's thread-locals are reached everywhere.
- **Shadow stacks**: the `/CETCOMPAT` mark, and the registration of a node's own `catch` by a
  second process.
- **Frame names on Windows.** A library in memory has no file, so a backtrace through node code
  has no names there.
- **The trust gate, the `system` grant and `goofi_sdk::device`, bundles with dependencies.**
- **The speed rule**, then rows on a real Windows PC and a real Mac. Open rows above 1.00: the
  audio call 1.02 to 1.04 on Windows on Arm and Linux x64.

Release and install. The distribution, its installer and the release workflow are in goofi.

- The distribution today: the runtime library and the libraries of the shipped nodes are files
  of it. It holds what goofi cannot make again, and a start writes nothing into it:
  the Python installs and environments, their bytecode and the caches are in the home's runtime,
  made at a start. The first start in a home fetches the two Pythons (uv's release host,
  then GitHub; on Windows NuGet, with the `curl` and `tar` of Windows), and the first start of
  a version numpy (PyPI; on Windows the distribution's wheel), with the distribution's `uv`.
  Nothing removes the Python of an old pin. The fetches are unpinned beyond their versions
  and with no checksum of goofi's own; a start after it needs no network. Windows runs Python
  3.12.10 for the nodes, the Foundation's last build of 3.12, and the other systems 3.12.13.
  The Python packages of the node bundles come
  from the network at a start that a terminal approves, and each start asks again until they
  are there; a home that is wiped makes the environments again without those packages. The
  program's library search list names the build machine's Python install after the
  distribution's. No licence text of a carried component is in it.
- The Rust compiler, its linker and its standard library are most of the archive that is left.
  They can be a fetched component too: a pinned and checked download at the first start that builds a node.
- What the machine must have: the build machine's glibc or a newer one, and its macOS version
  or a newer one; `libasound.so.2` on Linux; on Windows the Visual C++ runtime that the program
  imports beyond `vcruntime140`.
- The release job has run for no tag. A run by hand signs with a test identity: a certificate
  made in the job on Windows, the ad hoc identity with the hardened runtime and the two
  entitlements of `.github/entitlements.plist` on macOS. A tag needs the publisher's identity
  as the signing command of each system, in the step "The signing identity": on Windows
  `signtool sign` with a certificate of a public authority and a timestamp; on macOS `codesign`
  with a Developer ID and a timestamp, then the notary service. Open in it: the Python index
  with a pinned lock, the component trees, the manifest. The launcher, the version trees, the
  update ops, the keyring, the kill-point tests.
- The installer checks no signature and no checksum of its own: it trusts the release page's
  TLS. It stops no running goofi before an update or a removal; Windows refuses then. It
  writes the PATH for sh, bash and zsh, and for no other shell. On Windows it needs Git Bash.
- The package manager doors (winget, Scoop, Homebrew, snap), `Goofi.app` and the icon start.
- The ffmpeg component (a video recording runs PATH's `ffmpeg` today); index wheels for the two
  archive requirements; the refusal message for VST3, ASIO and Python imports; the
  `goofi-devices` udev rule.
- macOS: notarization. The program with the hardened runtime passes the gate on a hosted
  runner, which is a floor: see Not verified.
- Legal review: NDI, Intel OpenMP, ASIO, the software H.264 encoder, `depth_pro_2`, the copy of
  `vcruntime140.dll` in the installer.

## Open

Owner decisions. The study branch gives the reasons and, where it has one, a recommendation.

- The reading of "wraps nodes safely": consent and declaration, or containment at the cost of
  speed or a process boundary. A contained tier for the patches of another person.
- The `system` grant with no containment, or `goofi_sdk::device` only. A node's own GPU device.
- Bundles with dependencies: a signed cargo in the toolchain, the proc macro set, build scripts.
  What answers a C compile call that the release's index does not hold. gitoxide or MinGit.
- The publisher identities: a public code-signing certificate for Windows and an Apple
  Developer ID. Until they exist a tag publishes files with no signature, which Smart App
  Control does not run. Who holds the two root keys, and which legal entity signs.
- A door for Windows with no Git Bash: its own programs carry no signature, and Smart App
  Control blocked them in three rounds of four (measured).
- Crash isolation: a node that the user edits runs in process, or in the hosted child.
- Trust grants from the CLI and MCP as requests that the browser confirms.
- Software H.264 fallback. Which Python build ships. Windows on Arm: which bundles are absent.
- A uv tool door (`uv tool install goofi`). A paid installer with an account. Any version,
  installed from goofi itself.

## Measured on 2027-01-01

Hosted runners; each line was read in the job log.

- The real Smart App Control, on (policy `VerifiedAndReputableDesktop`), Windows 11 Enterprise on
  Arm, x64 programs, three jobs of two rounds. In all six rounds it ran the Foundation's Python
  3.12.10 and 3.14.6t, and the `python.exe` of an environment that uv made on one (a copy of
  the Foundation's launcher). Files with no signature depend on the answer of Microsoft's
  cloud, which was not stable. `uv.exe` 0.11.32, `rustc.exe`, the Python that uv fetches and
  the `python.exe` of its environment were refused in five rounds and ran in one. In that same
  round Git for Windows 2.56.1 ran (its `bash.exe`, `sh.exe` and `msys-2.0.dll` have no
  signature); it was blocked in the three other rounds that tried it.
- The same control and PyPI's files. numpy 2.6.0 for 3.14t: 21 of 22 library files blocked in
  five rounds, 14 in one. The nodes' environment with the packages of every bundle: 387 of 412
  library files blocked in both rounds of one job. Only a signature that the control trusts
  is certain.
- The example policy enforced with a test signer, Windows Server 2025 x64, the release form of
  goofi signed by `goofi-dist` (`tests/sac.ps1`, five runs of the release workflow): the
  unsigned program is refused; goofi starts in a new home five times, fetches its Pythons,
  makes its environments, builds a changed Rust node at each start and opens it, and loads a
  Python node; Windows blocks no file of it.
- macOS on Apple silicon: the distribution signed ad hoc with the hardened runtime passes
  `tests/dist.sh`, with a node built and opened on the machine (four runs).
- The release workflow, run from a branch with no tag: it builds the release profile, signs,
  and passes its gates on the three systems; the publish job is skipped. In the form that a
  tag publishes, with no signature, it passes `tests/dist.sh` on the three systems (one run).

## Not verified

- goofi under Smart App Control itself: no file of goofi carries a certificate that it trusts.
  `tests/sac.ps1` enforces the example policy with a test signer, and no cloud. A signature
  with a publisher's identity, a timestamp, and notarization. A Mac with System Integrity
  Protection on.
- Speed on a real PC and on macOS. A discrete GPU, Bluetooth on Windows, a 16 KiB or 64 KiB
  AArch64 Linux kernel.
- A node's library on Windows on Arm, an Intel Mac and AArch64 Linux: CI runs Linux x64, Windows x64
  and macOS on Apple silicon; the other three are type-checked only.
- The release workflow on a tag: the publish job has not run, and no release page served a
  file to the installer. The installer under a power loss, and its screen with the arrow keys
  in a Git Bash or a macOS terminal that a person types in: CI runs it by its variables, and
  the arrow keys ran in a Linux pseudo-terminal.
- The distribution on a machine that never held a build: the gate runs a debug build's
  distribution on the CI runner that built it, with the tools off PATH.
