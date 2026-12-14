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
- Smart App Control itself was on once, on the Windows 11 arm64 runner. It blocked a program
  built on the machine (event 3077) and every file with the test signer, the host included. It
  accepts a publisher only through a certificate of Microsoft's trusted root program, and the
  study has none. So the node path under the real control is not shown yet.
- macOS: a hosted Apple silicon runner with System Integrity Protection off, code-signing flags
  forced by hand. This is a floor, not a proof. Its speed rows are noisy (a control row of 5 %
  reads 1.02 to 1.05), so it proves no speed bound.
- Linux: x86-64 on the study machine; AArch64 under qemu. The machine is shared and noisy.

## Constraints

- One install and one update procedure for each OS, through a standard pathway. No administrator
  rights, no change of a system setting, no third-party prerequisite (no Docker, WSL, Visual
  Studio Build Tools, Xcode tools, Node.js, system Python or rustup).
- A node that the user writes at run time has the speed and the features of a native node, with
  SAC on, and is wrapped safely.
- One path for a node on every OS: the same code builds, loads and runs it on Linux, Windows
  and macOS. Only what the OS forces differs, behind one small interface. The bundling and the
  install differ by OS.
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
  use, and the proc-macro libraries of the SDK. A node file needs no cargo, no linker and no
  network. A bundle with dependencies adds a signed `cargo`; see "Bundles with dependencies".
  On Windows goofi signs these files: the toolchain of the Rust project has no signature and
  gets event 3076 under Microsoft's policy (measured).
- goofi's binaries use the dynamic C runtime, and the installer puts `vcruntime140.dll`
  (signed by Microsoft) beside the program: that DLL is not a part of Windows, and its
  `memcpy` is the one today's node libraries call. A node's objects bind `memcpy`, `memmove`,
  `memset` and `memcmp` to it. Not checked: the licence terms for the copy in the installer.

### Nodes: native objects linked in memory

A run-time-authored Rust node is native code that is never a file the OS loads.

- **Build.** One call of the bundled, signed `rustc` with `--emit=obj` against the precompiled
  SDK. Profile as today (opt-level 3, 16 codegen units, `panic=unwind`). The build step reads
  `--emit=dep-info` and refuses a node that reads an environment variable or a file outside its
  bundle at compile time. Measured on Windows x64 and arm64 under the enforced stand-in: one
  call makes object files and no PE file.
- **Load.** A loader of goofi's own links the objects in memory against ONE signed runtime
  library (std and the SDK closure as a Rust `dylib`) and a fixed list of C symbols. Three
  object formats (ELF, COFF, Mach-O), two processors (x86-64, ARM64). Pages are writable or
  executable, never both. Before it maps memory the loader refuses: a linker directive, a
  constructor, an import outside the runtime and the list, and an object made for another
  build of the runtime
  (the runtime exports a symbol whose name is a hash of the compiler, the flags and the SDK
  sources).
- **Only what the node reaches.** The loader marks the sections that the node's entries reach,
  through relocations, groups and unwind entries, as a linker does for today's library. A
  section that is not marked gets no memory, and its names are not imports. Measured on Linux:
  every node of the study answers the same; the probe node goes from 185 to 138 sections; a
  loader that keeps every section fails the six tests of the rule. Measured on Windows x64,
  Windows on Arm (also under the enforced stand-in) and macOS: a node with no crate and nodes
  that use rand, tokio and parking_lot load with the classes of the reached code and answer as
  today's library.
- **Compiler helpers on Windows.** The runtime library lends the helper functions that it links
  from the compiler's builtins and does not export (128-bit division, conversions between
  128-bit integers and floats). No system DLL has them (measured: a wgpu node and a device
  node were refused by such a name, and load with the lend).
- **One loader, one pipeline.** One `Image`, one `load(objects, runtime, grant)`, one memo. A
  reader for each object format turns bytes into one model: sections with a kind, symbols with
  flags, relocations in one vocabulary of fixes with an explicit addend. The reader decodes
  what its format hides (the addend in the patched bytes, the COMDAT record, the atoms of a
  Mach-O section) and decides nothing. One code does the rest for every format: one duplicate
  rule, one constructor rule, one reach graph, one layout, one relocation loop with one patch
  for each fix, one refusal text for each cause. A fact of a format is data that the reader
  gives. Everything that names an operating system is one directory (`os/`) with the same
  items for each system: the runtime library and a name in it, memory (map, seal, retire), the
  thread-local place, the unwind tables, the granted libraries, the checked versions of the
  bounded names, the stamp of a file for the memo. No other loader code has a `cfg` of a
  system. The three readers are 230, 235 and 381 lines (1283, 1004 and 1522 before).
  Measured on Linux, Windows and macOS, x86-64 and ARM64 each: the 78 cases of one driver
  answer five of five before and after (81 after, with three new cases); the lines that changed
  are those where the systems differed without a reason of the system. The load of the wgpu
  bundle against the three-loader form: 0.96 to 0.99 on Linux x64, 0.93 to 0.96 on Linux Arm,
  0.91 to 0.96 on Windows x64, 0.82 to 0.86 on Windows Arm, 0.54 to 0.73 on the Macs. Steady
  calls are inside the control on the runners that resolve 5 %.
- **One hold rule.** The runtime library counts the holds on each image: a thread that the
  image started and that has not ended, and a value of its thread-locals whose destructor has
  not run. The loader binds the thread start and the destructor registration of the standard
  library to the runtime for this. An edit unmaps the image when the last hold goes. A thread
  runs the destructors of its own values, at its exit or when the host drains them. The same
  rule on every system. Measured on the six runners, 5 of 5: 1500 of 1500 edits with no image
  left mapped for a node with a thread-local destructor (native and emulated) and for a node
  that uses tokio; each destructor runs once, on its own thread; an image stays mapped while
  its thread runs. Without the hold the process ends with a fault, 5 of 5 on each runner.
  Steady calls are inside the control. The price: the first call of a node on a new thread,
  once for each thread and image, takes less than 1 µs more on each runner (Linux x64: 1.0 to
  1.2 µs, before 0.5 to 0.6 µs). An image that takes the panic hook past the gate stays mapped
  (the gate refuses the hook). A thread start that fails gives its hold back (measured on the
  six runners, 5 of 5: 1000 failed starts leave no image mapped; without the rule one stays).
  Not covered: a callback that a node gives to a system library under the `system` grant;
  that stays the contract of the node's `Drop`.
- **One thread-local arena.** Every thread has one arena of 16 KiB for the thread-locals of
  node images, on every system. Every image takes a new generation; a place goes back only
  when its image is dropped and none of its code can run, and it is given again whole, never
  split. Measured on the six runners, 5 of 5: a node with a plain thread-local loads 1500 of
  1500 times with each image dropped before the next; 256 images of a small node stay at once,
  170 of a node that uses tokio. Without the generation a thread reads the other image's value
  (5 of 5, shown on Linux only).
- **A full arena is not a refusal.** The loader answers a full arena with a typed answer, and
  the host builds that node again with the call model of thread-locals
  (`-Z tls-model=emulated`) and loads it; the `why` chain says so. Measured on the six runners,
  5 of 5: 30000 images stay at once on Linux, 2000 on Windows and macOS, none refused; without
  the host's rule image 257 is refused. The price is only for an image past the arena: a call
  of the test node takes 34 against 13 ns on Linux x64, 33 against 18 on Linux Arm, 55 against
  45 on Windows x64, 50 to 64 against 37 to 47 on Windows Arm, 150 against 77 on the Intel
  Mac, 35 to 61 against 24 to 39 on the Arm Mac. The second build takes 0.12 to 0.32 s (agent
  report).
- **One bound on retired ranges.** The addresses of a dropped image stay reserved with no
  access, so that a stale call faults. The loader keeps at most 256 MiB of such ranges and
  releases the oldest first, on every system. Measured, 5 of 5: the wgpu bundle, loaded and
  dropped, reaches 1500 of 1500 on the six runners and 10000 of 10000 on both Macs with flat
  resident memory. With every range kept Windows x64 stops at 710 and Windows Arm at 820
  ("no room in reach"), because the kept ranges fill the window that the runtime library can
  reach. The trade: a stale call into a range released past the bound is not a sure fault.
- **A grant binds from its own libraries.** A library of a grant is opened once for the
  process, and a grant still binds a name only from the libraries it names (measured on the
  six runners: the same name is refused after another grant of the process opened its library).
- **A refusal has one source.** The memo gives an image only to a grant that holds its classes;
  otherwise the full load makes the refusal, so the text and its `why` chain are the same with
  and without a memo. The names in a refusal are sorted.
- **The memo on Windows.** The key holds the file's update sequence number (the volume's change
  journal), because the owner of a Windows file can set each of its times. A volume without an
  active journal gives no memo. Measured on Windows x64 and Arm: kept and used on a volume with
  a journal, a changed byte misses.
- **What Windows judges.** The signed program and the signed runtime DLL, and nothing else.
  Measured under Microsoft's policy: the only events of a node load name the two files that
  carry the test signer. An unsigned runtime DLL is refused with error 4551 (measured).
- **macOS.** The program needs the `com.apple.security.cs.allow-jit` entitlement and maps the
  code with `MAP_JIT` (measured: without the entitlement the map fails). The layout grain is
  16 KiB on Apple silicon (measured: a 4 KiB layout ends the first node that writes a static).
  A function that has compact unwind only gets a frame entry that the loader makes (measured:
  a panic through such frames is caught; without the entries the process aborts).
- **Windows on Arm.** The image is placed within 128 MiB of the runtime library, so a call
  into the runtime is direct (measured: 1 to 3 stubs for each node; a far placement needs 12 to
  20 and costs nothing that the bench can see).
- **Panics and Windows shadow stacks.** The `catch` of the SDK entry is code of the signed
  runtime library, so it needs no registration. A `catch` in node code (the node's own
  `catch_unwind`, a thread start) is registered by a second goofi process before the node runs:
  Windows refuses the registration that a process makes for itself (error 5). Measured on x64
  in a process with shadow stacks (the mitigation, strict mode, a host marked `/CETCOMPAT`):
  both forms catch the panic; without them the process ends with 0xC0000409. A Rust program
  has no shadow stacks unless it takes the mark.
- **Linux on AArch64.** The layout grain is 64 KiB, so 4, 16 and 64 KiB kernels work.
- **Speed.** The same request bytes go to today's library and to the linked objects; the
  replies are bit-equal. Time of the objects over the library, medians of nine rounds, two
  runs each. A control row (objects made 5 % longer) reads 1.05 on both Windows runners.
  - Windows on Arm (steady): Gain 1.03 to 1.04, the audio call alone 1.03, Reverb 1.02,
    BandFilter 1.00, 256 SDK calls 1.02, the signal call alone 0.98 to 0.99.
  - Windows x64 (other machines in each run): Gain 1.01 to 1.04, Reverb 1.01 to 1.04, the
    audio call alone 1.00 to 1.02, BandFilter 1.00.
  - Linux x86-64: medians 0.56 to 1.02 with a spread up to 80 %. macOS: no steady row.
  - The objects are not always faster. Every row above is inside 5 %.
- **Memory copies on Windows need the `memcpy` of `vcruntime140.dll`.** A node that only
  copies 16 KiB for each call, with the copy of the static C runtime: 1.05 to 1.06 on x64,
  1.07 to 1.20 on Arm, and today's library with the static C runtime loses the same. With the
  memory functions bound to `vcruntime140.dll`: 1.00 to 1.03 on x64, 1.00 to 1.01 on Arm
  (two runs of two rows on each runner, each way). Rows of 256 and 1024 bytes on Arm: 1.02.
- **A node's own `thread_local!`** uses the native model on the three formats (measured: two
  instances, a new thread and destructors). Cost of an access over today's library: 1.00 on
  Windows on Arm (steady), 1.01 to 1.03 on macOS (noisy), under 1.00 on ELF. The emulated model
  costs 1.8 to 2.8 for an access; only an image past a full arena uses it.
- **The shipped nodes** take the same path: their objects are built by the release and lie in
  the signed version tree. One path for every Rust node.
- **Reload.** An image can be unmapped, so a new build replaces the old one in process. The
  hold rule says when; only an image that takes the panic hook past the gate stays mapped.
- **Load time.** The loader reads only the object members of an rlib, parses each object once
  for the gate and the link, and reads the relocations of reached sections only. Measured on
  Linux, process time, medians of five alternating pairs: the wgpu bundle (283 objects) 293 ms
  before these changes and 87 ms after; the device bundle 117 ms and 60 ms. Today's library
  opens in 0.3 ms. A build's image is loaded once and shared by every instance of the node, as
  a library is today: the owner of the build keeps it. Measured: a second use in one process
  costs 0.4 ms. The load runs through `ready::prepare`, so no tick waits for it.
  One walk of an archive gives its objects and its import records, and the files of a bundle
  from 2 MiB are read and parsed on more than one thread (at most 8); the image bytes and the
  refusal do not depend on the order of the threads (a case of the driver). A name is looked
  up once among all objects. Measured, the first load of the wgpu bundle in a process, before
  and after, 5 runs: 38 to 40 ms and 28 to 30 ms on Linux x64, 47 to 48 and 34 to 36 on Linux
  Arm, 128 to 134 and 67 to 70 on Windows x64, 108 to 114 and 50 to 54 on Windows Arm, 121 to
  141 and 100 to 115 on the Intel Mac, 61 to 74 and 45 to 61 on the Arm Mac. A later load of
  it reads 0.70 to 0.80 of the load before on Linux and Windows, 0.76 to 0.84 on the Macs.
  Steady calls stay inside 1 % of the control on Linux and Windows. The host takes the objects
  and the import records from one call: the first load on Windows reads 0.94 to 0.97 (x64)
  and 0.90 to 0.97 (Arm) of the load before, 5 runs.

### Nodes: what "wrapped safely" means here

1. **No file for Smart App Control, by a method the vendor accepts.** A signed program makes
   memory executable, as every JIT does. Measured under the enforced stand-in and under
   Microsoft's policy.
2. **No accidental harm to the host.** The wrapper's `#[forbid(unsafe_code)]` refuses `unsafe`,
   `#[no_mangle]`, `#[export_name]`, `#[link_section]`, `asm!` and any `allow`. A panic is an
   answer of the call. The runtime owns the one panic hook. A node cannot set the environment,
   change the directory or end the process: no grant holds those classes.
3. **A node asks for what it uses.** The loader reads the names that the reached code imports
   and sorts them into classes: files, network, processes, threads, environment, time, stdio,
   and `system` (see "Device access"). A node whose patch does not hold a class is refused
   before its code runs. 79 of the 85 shipped nodes ask for nothing. Measured on Linux, Windows
   x64, Windows on Arm and macOS: each control node is refused by name without its class and
   runs with it; a hook, a global change and an exit are refused under every grant. A name that
   the table does not know is a refusal: two such gaps showed as refused nodes (the lock of std
   on macOS, a socket close on Windows) and are closed.
   A refusal says why the node asks for the class: the shortest chain of functions from an
   entry of the node to the name (measured on Linux, macOS and Windows x64 and Arm; a loader
   without the chain is the control). A chain shows that the name is reached, not that it is called.
   The classes of a node belong to one compiler: rustc 1.100.1 puts a part of std's
   thread-local start, with a print to stderr, into the object of parking_lot, and the node
   asks `stdio`; rustc 1.97 does not (measured by a build under each). A stored answer is
   keyed by the build tag.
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
- The node's objects linked in memory inside a child process that the OS confines (Linux:
  Landlock and a seccomp allowlist; Windows: an AppContainer; macOS: a sandbox profile). The
  confinement holds on Linux (measured: the child is refused a file, a socket and a process
  start; a panic is caught inside) and on Windows x64 and Arm, also under the enforced stand-in
  (measured: an AppContainer child in a job is refused the three, catches a panic and starts a
  thread). On Windows the child must start detached with standard handles: a console start
  under a child-process policy ends with 0xC0000142 (measured both ways). A child that
  prohibits dynamic code cannot hold a linked node (measured: the link fails with error 1655).
  The code runs at native speed, but each call pays a process
  hop (agent report, Linux, noisy): frame rows 1.08 to 1.22, the signal call alone 2.5 to 3.0,
  a light audio node 5.8 to 8.0, and a wake of a parked child can take more than one audio
  block. It can serve as an option for a patch of another person, not as the node path.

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

### Bundles with dependencies

`library.md` says that a Rust bundle is a Cargo package and may use crates outside the SDK.
The design keeps that.

- The bundled, signed `cargo` drives the build, with goofi as its `RUSTC_WRAPPER`. No linker
  runs. A library crate becomes an rlib (rustc writes the archive itself). The loader reads the
  objects out of the rlibs and links them in memory with the node's objects.
- A build script becomes objects. The program that cargo starts for it is a hard link to the
  signed goofi program, which links the objects in memory and calls their `main`. A build
  script runs under the grant of a program: the node classes, an exit, and system names from
  a fixed list of system libraries. It never runs in goofi's process.
- A proc macro comes only from a prebuilt, signed set that a lock of goofi pins. A bundle that
  needs another macro is refused by name. rustc loads every proc macro of the closure when it
  compiles the node (agent report, Linux), so the whole set must be signed on Windows.
- A crate that the runtime library holds resolves to the runtime's version and features.
- The same symbol in two objects is a refusal on ELF and Mach-O; COFF follows its COMDAT rule.
- goofi reads artifact paths from cargo's own messages. A cargo from 1.100 keeps a directory
  for each package, and a fixed `release/deps` path finds nothing (seen on the runners).
- Where a hard link is not possible (another volume) the launcher is a copy of the signed
  program; the copy carries the same signature (measured on Windows under the policy).
- The object that carries the build tag for a dependency is compiled as a `cdylib` unit. As a
  plain unit it holds a linker directive (`/INCLUDE:`), which the loader refuses (measured: the
  build script of `quote` failed with it on Windows).
- A plain crate needs no grant. With the reach rule a node that uses one function of a crate
  asks for what that function reaches. A survey of 86 crates that a node author is likely to
  name (audio, numbers, random, formats, async, collections, locks, network, time, logging,
  text, compression), one typical call each, measured on Linux x86-64 against today's library:
  86 of 86 answer the same; 66 ask no class, 18 ask classes of the normal grant, and 2 ask
  `system` (mio and socket2, for `epoll_create1` and `socket`). rustc 1.97 made these builds.
- **Bounded names.** A few C names reach everything by their signature, and plain crates call
  them for one harmless purpose: parking_lot_core parks a thread with `syscall` (the futex) on
  Linux and looks up `WaitOnAddress` with `GetModuleHandleA` and `GetProcAddress` on Windows;
  getrandom calls `syscall` and `dlsym`; num_cpus calls `sched_getaffinity`. The loader binds
  each of these names to a checked function of goofi. It answers one fixed list (a private
  futex wait or wake, the thread id, random bytes; glibc's `getrandom` by lookup; the
  processors of the calling process; the three wait exports of the synchronization API set)
  and refuses any other call as the system refuses an unsupported one, with a reason that
  goofi reports. Each permitted call is one the base list already allows by another name, so
  the class of a bounded name is none. With the `system` grant the system's own function
  binds. Only a name whose argument decides what it reaches is bounded: `open`, `read` and
  `poll` have a class in the table and the node asks for it at load. Measured on Linux:
  parking_lot, dashmap, atomic_wait, getrandom, uuid, num_cpus, env_logger and faer asked
  `system` before and do not now; a call outside the list is refused with its reason; with the
  check removed the same call succeeds. Not read yet on Windows. On macOS parking_lot asked no
  `system` before.
- The memo of a link holds whether the grant has `system`: the grant decides which function
  a bounded name binds (a fixture showed the wrong image without it).
- A thread-local of a dependency links on the three formats (measured on Windows x64 and Arm
  under the enforced policy, and on macOS).
- **C code in a dependency.** The signed goofi program is the C front by its file name
  (`goofi-cc`): it refuses a step that links and starts a C compiler to compile only. rustc
  puts the C objects into the rlib. The compiler is the bundled zig (`zig cc`) on every OS,
  always: the front reads no compiler of the machine, so the code and the bits of a node do
  not depend on what the user has installed. The target name that zig takes for each OS and
  processor is a table; the flags are one list for every target. Measured on Linux x64 and
  Arm, macOS Arm, Windows x64 and Arm (seven hosted runners, 5 of 5): zstd-sys and soxr-sys
  build, the node answers the same values on every runner, and it asks `environment,time`
  (on Windows also `stdio`) and no `system`; libusb1-sys asks `system` (Linux, earlier run).
  The flags, each measured both ways: `-fno-sanitize=undefined` and `-fno-stack-protector`
  (zig compiles a file at `-O0` with a sanitizer and a canary that gcc, clang and cl do not
  add, and no library of the node path has their functions); `-s` (zig adds debug information
  to every object: 3 to 7 times the bytes, and the C bundle loads in 2.4 to 5.7 ms without
  it where it took 3.7 to 8.7 ms; with `-g0` a COFF object still names a temporary path and
  differs in each build); `-Wno-error=date-time`. The front gives zig the oldest macOS
  version that the caller asked for in its target, because zig ignores the flag for it.
  Speed of zig's C code against each system's own compiler: see "Open".
  Measured on macOS, Windows x64 and Windows on Arm (also under the enforced stand-in): the
  two crates build through `goofi-cc` with the signed zig (63 compiler calls, no linker, no
  build-script program), the node asks `environment,time` (on Windows also `stdio`), and the
  zstd answer is the same on every system; on Windows an unsigned zig is blocked (error 4551).
  The floats of soxr differ between systems from the third digit. On Linux the objects of zig
  and the gcc library agree in every bit at the default flags, and differ by rounding (3e-7 of
  the peak) when both contract to FMA (measured). On macOS the objects of zig and the library
  of the runner's clang agree in every bit, for soxr and zstd (measured). On
  Windows the objects use the MinGW ABI of zig (its only difference there is `long double` on
  x64: agent report). zig has no Apple framework headers and no headers of a system dev
  package, so a crate whose C includes them does not build (hidapi and vendored libusb on
  macOS; alsa-sys, freetype-sys). Crates that need perl, cmake, NASM or autotools do not
  build. Agent survey of the 30 most used `-sys` crates with C: 17 of 29 build on Linux, 15 of
  27 for Windows.
- Measured, five runs. Linux: a bundle with a pure crate, two crates with build scripts and
  serde with derive builds offline with no linker start, and the node answers; plain cargo
  starts the linker nine times; a macro outside the set is refused. macOS: the same bundle
  builds with no developer tools in reach (7 build-script launchers by hard link, 1 prebuilt
  macro, no other program made), the node links 85 objects and answers; plain cargo fails with
  no linker. Windows x64 and Arm under the enforced stand-in: the same (7 launchers, the signed
  macro loaded by the signed rustc, no linker, 87 and 85 objects, the node answers); an
  unsigned macro and plain cargo with `link.exe` fail there.
- Git for `library install`: gitoxide over HTTPS in the goofi program, no `git` program
  (measured: clone, shallow clone and fetch). SSH remotes need an `ssh` program.

### Device access

- `goofi_sdk::device`, implemented in the host, the same for every node form: a node declares
  device params, the user picks a device, the node opens a slot and reads stamped frames from a
  bounded ring. Kinds: Bluetooth LE, serial, MIDI, HID, UDP, TCP, WebSocket, GPU passes.
- A device class is a capability class: the patch holds it or the node is refused.
- A bundle that brings device code of its own (a crate that calls the OS: serialport, midir,
  btleplug, nix, socket2, libloading, wgpu) needs the class `system`. The user gives it for
  one bundle, with the list of system libraries that the bundle names; a patch cannot hold it
  and `all` does not include it. Every system name is bound from those libraries alone, by a
  rule for each OS (Linux: a bare name from the system directories; Windows: a bare DLL name
  from System32; macOS: a full path on the system volume). A library that the code opens at
  run time must be on the list too. A granted library answers only its own names. Some names
  are never bound (memory protection, process memory, tracing).
- Windows: a name binds through the import record of its DLL, else by a lookup in each granted
  DLL. A name can have two records with different DLLs; the loader keeps both (measured: with
  the last alone the device node was refused on `CoIncrementMTAUsage`). An export that
  forwards is followed inside System32.
- This grant is consent, not containment: the code calls the OS as today's library does. The
  list of libraries is one for the process while a grant lives, not one for each node.
- Measured against today's library, the same answers, five runs. Linux: serial, sockets, MIDI,
  Bluetooth, nix, `dlopen`; a wgpu node (compute and a triangle, Vulkan on a CPU device).
  macOS: serial (IOKit), sockets, MIDI (CoreMIDI), Bluetooth (CoreBluetooth), nix, `dlopen`;
  the wgpu node on Metal (the runner's integrated GPU). Windows x64 and Arm, also under the
  enforced stand-in, where today's library is blocked with error 4551: serial (setupapi),
  sockets, MIDI (winmm), a DLL that the dependency opens, WinRT Bluetooth (the runner has no
  adapter: the same error as the library); the wgpu node on DX12 (a CPU adapter).
  Each broken control is refused by name: no grant, a library outside the system, a list
  without the library, a user copy of a library. One control failed on macOS: a grant without
  the Metal framework still bound Metal, because every file of the system volume was accepted.
  The rule is now: a name binds from a library that the grant names, or from one that this
  library re-exports, read from the load commands of the images in the process (measured: the
  grant without Metal is refused by name, and every other line answers as before).
- A user-installed Vulkan loader or layer outside the system directories is refused; today's
  library opens it. A driver that a system library opens follows the system's own rules.
- A second GPU device in a node does not share textures with the engine's device.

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
  `RequireExplicitUpgrade: true`. Measured with a prototype on both hosted runners, 5 of 5:
  install, serve, button update and uninstall, with no change in a machine-wide place, from a
  real standard account (the group Users only, Medium integrity; a password logon) on Arm. On
  x64 one run lost the update in 2 of 5 cycles and the next run passed 5 of 5: a defect of
  the trial start, see "Remaining". The same installer with `PrivilegesRequired=admin` does
  not end for that account (5 of 5). The updater writes `DisplayVersion` under HKCU; without
  it winget lists the old version and installs over the running one.
- winget, measured with a local manifest: 5 of 5 on the x64 runner with winget 1.11 and with
  1.30, where the test needs two settings that a user of the community source never needs.
  0 of 5 on the Arm runner with the same 1.30: there winget marks the download as from the
  Internet, and the start of an unsigned installer with that mark waits at the dialog "Open
  File - Security Warning" ("The publisher could not be verified"), which no one answers on
  a runner (5 of 5 on both runners). From winget's source: only a source of trust level
  Trusted marks its installers trusted, the community source is one, and to add a source
  needs an administrator. So only the real listing in winget-pkgs can show this door on Arm.
- Linux: `install.sh` from the release page (the rustup and uv pattern). It checks the launcher
  archive against a SHA-256 that the script carries, installs into `~/.local/lib/goofi`, links
  `~/.local/bin/goofi` and changes no shell profile. Measured with a prototype, 5 of 5, as a
  user with no sudo right on Ubuntu, Debian, Fedora, Arch and openSUSE. glibc only: on Alpine
  the script refuses with a message. No other Linux door: Flatpak and AppImage need a runtime
  of their own or a sandbox that takes device access away, and a package repository needs root.
- macOS: a signed and notarized `Goofi.app` in a disk image. A user who is not an
  administrator copies it into `~/Applications` (measured with an ad hoc app, 5 of 5).
  Homebrew: a cask in goofi's own tap. The main cask repository does not take goofi now (its
  notability rule), and a user who is not an administrator cannot run the administrator's
  Homebrew (measured).
- macOS, the bundle is never written after install. `Goofi.app` holds a fixed Mach-O stub
  (`Contents/MacOS`; a script there is a resource to Apple, not code), the launcher
  (`Contents/Helpers`) and the shipped tree (`Contents/Resources/seed`). The version trees
  are in `~/Library/Application Support/goofi/versions/<v>`; the first start copies the
  shipped tree there, so one path serves a shipped and a fetched tree. The launcher places
  the shipped tree only if that version is absent; an older version never becomes current.
  Measured with a prototype, 5 of 5: after a button update the seal is valid and the bundle
  unchanged, `open` serves the new version, the version before is kept; the same for a user
  who is not an administrator, from `~/Applications` and from `/Applications`; after
  `brew upgrade` to an equal or older cask goofi still serves the newest tree, and a newer
  cask serves its own. Controls, 5 of 5: with the trees in the bundle the seal is invalid
  after an update, and `brew reinstall` loses the update.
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
- The launcher tries the new version at the next serve start. It writes that the trial began,
  durably, in the pending record before it starts the version, and every end that it sees
  writes the end. The version writes a ready mark in the install root when its server is
  bound, before its first answer. From that write the version is kept: every holder of the
  update lock first makes a marked version current, and a version that outlived its launcher
  makes itself current when it reports ready.
- A trial that began and has no ready mark, no reason and no holder of the lock ended with no
  record of its end (the machine or the launcher went down). goofi does not try that version
  again by itself and does not remove it: it starts the version before, and the page asks "try
  again" or "discard" (`update retry`, `update cancel`, the same ops from the command line).
  A background download or apply of that version does not arm it again; a newer version, a
  rollback and the installer of that version do. No count of starts decides: a count cannot
  tell a bad version from a machine that went down.
- Only one thing is a verdict about a version on trial: the launcher saw the process that it
  started end with a failure, or stay silent for 60 s, with no ready mark, no stop request and
  no refusal. It writes its reason first and reads the mark after; the version writes the mark
  first and reads the reason after, and a version that reads the reason does not serve. So a
  version that serves is never the one that is removed. The page shows the reason. The user
  can go back one version.
- A launcher that got a stop request (Ctrl-C, Ctrl-\ or Ctrl-Break, the close of the terminal
  or console, a stop from the page) does not judge and starts nothing. A version that ends
  with 0 before ready is not judged. The version stays on trial.
- A start that the environment refuses (the port is held, the ready mark or the session record
  cannot be written) ends with exit code 69 and a text that says why. It is not a verdict. A
  version that cannot write its mark does not serve.
- `update cancel` removes a version that waits for its trial, from the command line when no
  version serves and from the page. A spawn that the system refuses is no verdict: the version
  before starts in the same run and the page asks.
- `goofi open` is the start from an icon: it serves if no goofi of this install serves on the
  port, and opens the page in the default browser. A second start opens the page of the goofi
  that serves and ends with 0. A refusal (the port is held, a record is damaged) is also one
  page in the default browser, served once from the loopback: the browser is the one place
  that a start from an icon needs on every system. Measured with the real opener on the hosted
  runners: Edge on Windows x64 and Arm and Safari on macOS read the page and the notice; the
  Linux runner has no desktop.
- A record read answers absent, refused or damaged. Refused decides nothing. A damaged
  `current` stops goofi and the installer repairs it; a damaged record of the update stops the
  trial and `update cancel` removes it.
- A commit that cannot be written is shown on the page with its reason. The version serves, and
  each start tries the write again.
- A new tree is written first; then eight threads give each file and directory to the drive;
  then one whole flush; then the durable rename, before the step that depends on it (`fsync` on
  Linux; `fsync` and one `F_FULLFSYNC` on macOS; `FlushFileBuffers` and a write-through rename
  on Windows). Removals are not flushed. Measured, 20000 files and 385 MB, the range of five:
  8 to 10 s on Linux, 12 to 13 s on macOS, 35 to 42 s on Windows x64, 70 to 72 s on Windows on
  Arm. A flush of each file after its write took 13 to 18 s, 39 to 43 s, 187 to 325 s and 139
  to 156 s. With no flush: 5 s, 15 to 24 s, 20 to 30 s, 33 to 38 s. The macOS form relies on
  Apple's statement that `F_FULLFSYNC` persists what was given to the same device by `fsync`
  before (agent's source, not tested by a power loss).
- One code path on every OS. What a system forces to differ is one module (`os`) with one
  implementation for each system: durable rename, flush, a read that another program holds,
  free space, the program path, the stop request, the exit code of a signal, the opener of
  the browser.
- Measured with the prototype on Linux, macOS, Windows x64 and Windows on Arm. The protocol
  before (a ready file for one launcher, a count of trial starts) lost the update when a
  version outlived its launcher and goofi started again: 8 of 80 cycles on Windows x64, 5 of 5
  in a fixture on each system. This protocol: 65 cases hold 5 of 5 (a kill or a refused write
  at each point of apply, staging, trial, commit and cleanup; the trial with no record of its
  end; the stop requests; the refusals; cancel and retry; the icon start; uninstall and a
  second install while a version waits or is on trial; unreadable records; the flush order),
  and 51 defects put in on purpose fail 5 of 5 (52 on Windows). The doors (install, first run,
  update by the button, rollback, uninstall; a version that waits, a refused second start and
  a cancel) hold 5 of 5 with it, on Windows from a standard account.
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
- **cargo with a linker on the user's machine.** Build-script programs and proc-macro DLLs
  made there are blocked (measured).
- **A signature made on the user's machine.** A certificate that only that machine trusts does
  not pass (measured).
- **A node as a DLL.** Blocked with error 4551 (measured).
- **A loader of goofi's own for third-party binaries** (Python wheels). It hides unknown code
  from the control that the user chose.
- **A setting the user must change**: SAC off, Developer Mode, a Defender exclusion, an
  administrator install, a group.
- **Docker, WSL, a virtual machine.**
- **A cache of the link on disk.** Every program of the user can write a file of the user, and
  a key for a signature lies in a file those programs can read. So a file cannot hold a trusted
  plan, class set or image. A hint that the loader checks at each load saved nothing (measured).
- **MSIX or the Microsoft Store as the main channel.** The Store applies updates, and its
  policy 10.2.2 forbids a product that changes its function by code it brings in later.
- **Python in WebAssembly (Pyodide).** Few of the bundle's native packages exist there.

## Remaining

Round 16 (from 2026-12-14) serves the owner's words "make sure the path we're following truly
works, for all features of goofi without any runtime performance impact". The rounds 15 of the
loader and of the install are merged. The five agents of round 16 have handed back; from
here one agent works at a time. State:

- goofi itself builds a Rust node as objects (commits `5e913f4`, `3c99593`, `2bca807`,
  `1747d7f`; report `.github/study-pause/integration-r16-report.md`): one `rustc --emit=obj`
  call against the rlibs of one runtime library (`backend/goofi-rt`), linked in memory by the
  loader; no library of a node is made; the SDK macro is `entries!` and the build tag
  replaces `goofi_version`. Read by the lead in the job logs:
  - The situation that builds, links and describes all 85 shipped Rust nodes is ok on Linux
    x64, on Windows x64 and on the Arm Mac (CI, rustc 1.100.1). On the Arm Mac the head's
    situations job passed (64 situations of its selection, and the other test binaries).
  - Linux situations of the head: 195 passed, 1 failed
    (`python::inproc::an_object_freed_away_from_its_thread_...`). The same test fails on the
    tree before the change in 1 of 5 runs of the situation binary, so the object path is not
    its cause. It is a defect of the Python in-process tier with no cause shown.
  - Windows x64 situations stop at 600 s in a Python harness test, with the change and
    without it (agent: the same 41 tests pass before the stop in both).
  - The policy run with the probe readers changed to `entries!` (49367816051): every tag and
    exit code equals the run before the rename, and the driver runs 97 of 97 cases under the
    policy on Windows x64 and Arm and under the hardened runtime.
  - Speed in the real engines against the commit before (release, 5 runs each way; this
    bench resolves about 5 %, not 1 %). Windows x64, one job: every run row within 3 %
    (Reverb 1.02). Agent report for Linux, three jobs: signal Math, Filter and Psd 0.86 to
    0.93, audio rows within 7 % in either direction. An edit of a node file to its first
    output takes 0.55 to 0.71 of the time before on both systems. "No run-time cost" at 1 %
    is still the task of the speed bench (below).
  - A runtime library that goofi wrote at boot and then loaded was the class the policy
    blocks. `1747d7f`: when `rt/<tag>/` is beside the program goofi loads that file and
    writes none (situation `release`, agent: 5 of 5, two broken variants fail 5 of 5). The
    release job must place and sign it; a release layout with it is not run yet.
  - Agent report, not checked: all 85 nodes take 0 bytes of the thread-local arena; 79 ask
    no capability class; a release build of HEAD finishes 5 of 5 on Linux; the runtime
    library is built with the static C runtime on Windows (the speed bench showed that this
    costs a copy 3 to 9 % there: to change).
  - Open: a first build of the runtime library on a new machine stopped 2 times in 4 in
    cargo's compiler probe (no cause, no fixture); goofi keeps every image for the life of
    the process, as it kept every node library; `objload` and `buildstep` are still a path
    dependency into the study tree, and the runtime exists twice (`backend/goofi-rt` and
    the probe's `win/rt`); no debugger view of a node; the speed rows of the hosted Arm Mac
    spread by 30 % and show nothing in two runs (an edit to its first output: 0.60 and 0.66,
    then 0.64 and 0.60);
    goofi-init of main fails on Windows on Arm and on the Intel Mac, so no gate ran there.
- The real goofi program in release form, round 16 (probe `.github/release-probe/`, report
  `.github/study-pause/release-form-r16-report.md`). Every result is of the commit BEFORE
  nodes became objects (`5e913f4^`): at `5e913f4` the release build stopped in the build
  script of goofi-bridge ("can't find crate for goofi_sdk", two runners). So the new node
  path in release form under the policy is not shown yet; that is the next step. Read by the
  lead in the job logs, the program in `<root>/versions/3.0.0/` with a clean PATH and a new
  profile, five runs:
  - Linux x64: headless start, shader frame, Python FT tier in goofi's process, Python GIL
    tier as a child, a recording, the frontend (236 node types), audio on the `browser`
    clock: 5 of 5 each. `tests/e2e`: 79 passed, 7 skipped, 0 failed.
  - Windows x64 and Windows on Arm under the enforced stand-in, every PE file signed by the
    test signer: the same lines 5 of 5 but the shader frame (3 of 5 and 2 of 5). The unsigned
    control is blocked 5 of 5. The policy blocked the 85 node DLLs that goofi writes at boot
    (events 3077 and 3033, not signed, loaded by goofi.exe) in every profile, and nothing
    else of goofi. This is the old node path; it shows why a node cannot be a library file.
  - The shader frame on Windows fails with no policy too (agent: x64 13 of 21, Arm 5 of 21
    over three jobs; Linux 20 of 20). No error is reported. A defect, not traced.
  - Linux in five distributions (Ubuntu 24.04, Debian 12, Fedora 42, Arch, openSUSE): a bare
    image ends at the start, 5 of 5: `libasound.so.2` is a needed library. With the audio
    packages (agent report) all start 5 of 5. A build on Ubuntu 24.04 needs glibc 2.38 and
    does not start on Debian 12; a build on 22.04 needs 2.35.
  - Agent report, not read by the lead: nine places where goofi reads a tool or a path that
    the installed layout must give through `goofi_supervisor::layout` (uv, the two
    interpreters, `PYTHONHOME`; a start-time package check that needs the network and git and
    stops the start; `sweep_runtime` removes `versions/` and `components/` when the install
    root is the runtime root); the first start takes 64 to 105 s in "Preparing native
    nodes" (one run each); `cv2` of the GIL tier does not import without libxcb and libGL;
    signtool refuses 7 (x64) or 9 (Arm) Tcl/Tk and zlib DLLs of the Python trees; asio-sys
    does not build on the hosted Windows runners; Windows e2e: 7 failed (3 need `sh`, 4 not
    traced); wheels that do not exist: python-rtmidi for the free-threaded tier on every
    target, torch for Windows on Arm and the Intel Mac, llvmlite and numba for the
    free-threaded tier on Windows on Arm and the Intel Mac.
  - Not measured: anything on macOS (no macOS job got a runner past the build), so the
    embedded Python under the hardened runtime is still open; the Intel Mac; Linux Arm;
    ffmpeg as a component.
  - A consequence for the object path: `5e913f4` places the runtime library at boot. A file
    that goofi writes and then loads is what the policy blocked here. The runtime library
    must be a signed file of the version tree, loaded from there.
- A linked node costs nothing at run time. A bench that sees 1 % now exists
  (`.github/speed-probe/`): one process holds today's library, a copy of it, two linked
  images and a control with 5 % more work; a row counts when both copy rows are inside 1 %.
  It reaches that on Linux and Windows, on the Intel Mac for some rows, on the Arm Mac
  mostly not. Read by the lead, one job for each runner, 5 runs, objects over library:
  - Windows on Arm: the audio call alone 1.03 to 1.04, Gain 1.03, a 16 KiB copy 1.09. Cause,
    shown by a fixture: the runtime library of the probe carries the `memcpy` of the static
    C runtime. With the C runtime DLL that today's library uses: 1.00, 1.00 and 1.00. On
    Windows x64 the copy row goes from 1.04 to 1.06 down to 0.99 to 1.00 the same way. This is
    the decision "goofi's binaries use the dynamic C runtime", now for the runtime library.
  - The machine code of the SDK audio entry is equal in both forms, instruction by
    instruction, but for the target of its `memcpy` calls (agent report).
  - Still above 1.00: Reverb 1.02 on both Windows runners; Math 1.09 on Linux x64; the audio
    call 1.02 to 1.03 and Gain 1.01 to 1.03 on Linux x64; Gain 1.01 and the signal call 1.01
    to 1.02 on Linux Arm. Rows below 1.00: Fft 0.87 to 0.88 on Windows x64 and Linux x64,
    Math 0.90 on Windows on Arm, Reverb 0.95 and the thread-local access 0.43 on Linux x64.
  - The agent's finding for those rows: the node's own code is not the same code in the two
    forms (the probe's `rustc` call and cargo's call differ), so a row can be slower or
    faster. On Linux x64 the audio call differs only by the place of the entry in the
    runtime library. Next: the object build gives the node the same machine code as today's
    library, checked instruction by instruction; then the rows again; then what remains is
    the loader's.
- Install, round 16, is merged into the update prototype (`87e8360`; report
  `.github/study-pause/install-r16-report.md`). Read by the lead in the job logs, on Linux,
  Windows x64, Windows on Arm and the Arm Mac:
  - The update lock. The launcher keeps the trial lock from a refused start to the next
    decision; a serve start that finds the lock busy while an update waits says "goofi did
    not check the update that waits" and serves the current version. Both rows hold 5 of 5,
    the two broken variants fail 5 of 5; every matrix part has 0 cases not as they must be
    (the Arm Mac: 136 cases).
  - The cause of the macOS failure of round 15, measured on the Arm Mac: when the launcher
    lets the lock go after a refused start and asks again at once, the lock is still busy in
    538 to 878 of 1000 rounds (five rows, longest 108 us; the two controls count 0 and 1000).
    On Linux that count is 0 of 1000. The plain row of the tree before the change held 199,
    197 and 200 of 200 in three macOS runs; with the change 200 of 200 in each.
  - The macOS terminal row: with a wide terminal in the matrix it holds 5 of 5, and the
    broken variant fails 5 of 5. The tree before the change holds 0 of 5.
  - Chrome on Linux did not show the page because a new profile shows Chrome's first-run
    dialog (0 of 5). With the first run done, and with a start by the user, it shows the page
    (5 of 5 each). A real user sees that dialog once.
  - Not read yet: the doors run of the merged tree on every system (run 49401939656).

Every feature against the design. An inventory of HEAD (`.github/study-pause/features-r16.md`,
an agent report from the code; the lead checked its node counts: 85 `.rs`, 85 `.py`, 52
`.wgsl` in 15 bundles) has 44 lines; 11 have a measured row. Only a Rust node gets other
machine code or another call shape than on main; everything else is the signed program, the
same Python bytes or vendor code (an inference, not a measurement). Gaps that can fail the
design, in order:

- The embedded free-threaded Python and extension modules from PyPI in a macOS program with
  the hardened runtime: which entitlement each load needs. Then a Mac with SIP on (owner).
- How the signed program loads `libpython` from the interpreter component. Today: an absolute
  rpath and a DLL copy beside the program.
- The real goofi program under the enforced stand-in. Only probe programs ran there.
- The speed rule. "Inside 5 %" is not the owner's rule; the Windows on Arm audio rows are
  steady at 1.03 to 1.04, and Linux and macOS have no steady row.
- The 85 shipped nodes through the path with equal bytes, and the boot time of 85 images.
- The needed libraries of a Linux release program (ALSA, JACK) on the five distributions.
- macOS (owner, a Mac with SIP on): a third-party VST3 plug-in in the hardened host; camera,
  microphone, Bluetooth and local network permission for the processes of `Goofi.app`.

Gaps that narrow a feature or are only work:

- Python packages with no wheel for a target (python-rtmidi, opencv, torch, cyndilib, aiortc,
  antropy and pins): build them in CI or list the absent bundles. goofi's own wheel (both
  tiers) is a release artifact and is signed with the index. HEAD has no pinned lock; the
  design needs one.
- ffmpeg: the encoder list of `goofi-record` (nvenc, amf, qsv, vaapi, libx264) and the
  encoders of the component (`h264_mf`, `h264_videotoolbox`) must agree in one commit.
- A plugin backend with a native wheel from PyPI is blocked on Windows under SAC: state it,
  or let `plugin trust` add its lock to the signed index. CUDA torch on Windows is not in the
  index (FluxRT).
- A graphics-engine Rust node: none ships and none is benchmarked.
- CI runs no situations on Windows today, so "the same as today" has no tested baseline there.
- Decide the hosted child (keep or drop) and the scope of the trust gate (workspace `.wgsl`
  files, shipped Python nodes, plugin backends).
- The firewall rule path of a Python child that listens on the LAN changes with the
  interpreter version.

Loader and nodes:
- **One case list under the policy.** One driver runs the same 91 cases on every OS on plain
  runners. The policy stages run the driver beside the three script sets, signed as the other
  programs of the stage (`win/parity-fragment.ps1`, `mac/parity-fragment.sh`): read its lines
  under both Windows stages and the hardened runtime, then remove the script cases that the
  driver makes redundant. The script cases with no driver form stay: the node as a DLL, the
  unsigned runtime, the shadow stack and Control Flow Guard cases, the confined child, the
  wrapped cargo, the device and GPU bundles, the bench. The driver does not run in the audit
  stages. When the loader moves into `goofi_build`, the situations of `goofi-tests` take its
  cases.
- **The thread-local arena, round 16** (merged). The policy run of the merge (49350949429),
  read by the lead on Windows x64 and Windows on Arm: no tag and no exit code changed but
  the two defects below; the driver runs 97 of 97 cases with no policy.
  - Two defects of that run are fixed in `5c7c947` (the policy script signed no proc macro
    of the driver's bundles; the probe's readers still spelled the SDK macro `cdylib!`). The
    next policy run (49367816051), read by the lead: 97 of 97 cases under the policy on
    Windows x64 and Arm and under the hardened runtime, each equal to the run with no
    policy; every other tag and exit code as before.
  - macOS copied the whole arena at a thread's first access. It now copies the bytes of the
    places in use. Agent report: the first call on a new thread reads 0.83 to 0.88 (Intel Mac)
    and 0.64 to 0.77 (Arm Mac) of round 15, and 0.97 to 1.22 of the form before the arena,
    inside the noise of the hosted Macs; 1 to 3 % is not excluded.
  - A free run at the end of the arena was joined whole, so one GPU image could fill it. It
    is now joined as far as the image needs (read by the lead: the Intel Mac keeps 42 GPU
    images after 170 tokio images returned, 5 of 5; 1 before). A GPU image takes 320 bytes on
    macOS and 48 on Linux, by the thread parker of `parking_lot_core` (agent, from source).
  - One no-room text on every system, also for a runtime name out of reach.
  - The call model past a full arena stays a run-time cost for such an image. The agent's
    argument that no form avoids every trade: Linux and Windows give no step between a
    thread's start and its first access but a call in the access, and a larger arena costs
    every thread its size (Linux x64: 42 KiB resident at 16 KiB, 1045 KiB at 1 MiB). Not
    shown by a build: how many shipped nodes take a place at all (the agent found none).
  - Seen once, a defect until shown otherwise: `holds.start-fails-running` on Linux x64 read
    "mapped 1, held 0" in 1 of 5 runs. Hypothesis: the case reads the count before the unmap.
  - The Arm Mac jobs of the round: `first` and `cost` ended with success (logs not read);
    `parity`, `arena` and `fill` got no runner. The parity cases pass 97 of 97 under the
    hardened runtime on the Arm Mac in the policy run above; `arena` and `fill` are measured
    on the Intel Mac only.
- **The hold rule, not tested.** The race check (ThreadSanitizer) is an agent report, Linux x64
  only. Under a Windows shadow stack on x64 (the process policy printed `0x105`, and `0x115`
  in strict mode) three hold cases pass 5 of 5 in each shadow stack stage: a thread that
  outlives the drop, 20 edits called on a second thread, 1000 refused thread starts. The
  hosted x64 runner gives a shadow stack in some runs only; the script marks a stage with
  none as not measured (seen on Windows on Arm, which has none).
  On the Intel Mac a thread start that succeeds reads 1.06 to 1.11 of the form before the
  failed-start rule, with no code change on that path (agent report; cause not found).
- **Costs of the hold rule with no cause yet.** The first load of the wgpu bundle on Linux x64
  reads 1.01 to 1.04 of the load before (control 0.99 to 1.00), with more page faults. The
  load of a small node on the Macs reads 1.02 to 1.07 (0.01 ms in the protect phase).
- **Load time on Windows x64.** On a machine of the kind that read 1.00 to 1.07 before (one
  job; the kind is inferred from its `directives` reading of 1.1 ms), the wgpu load now reads
  0.70 to 0.77 of the three-loader form, 5 of 5, and 0.80 to 0.91 on one thread. The agent
  reports no run above its control on 62 machines of the label. The one pipeline still takes
  about 1100 more page faults for a load than the three-loader form (agent report). Decided:
  the relocation record stays 24 bytes. A record of 16 bytes is about 2 % faster on Windows
  x64 and slower on both Arm runners (agent report), and one record serves every system.
- The capability class tables are one table for each system. One table with a system column
  only moves text; decide when the tables move into `goofi_build`.
- The study's host keeps `cfg` lines in its tools (bench, C dependencies, measurement helpers).
  They leave with the tools. Those on a node's path are behind `os` modules.
- The memory functions on Windows: measured with the `vcruntime140.dll` of System32. To show:
  the copy beside the program, loaded under the policy.
- Read on Linux, macOS and Windows x64 and Arm, 5 of 5: the crate cases load with no `system`
  grant and answer as today's library (under both policy stages on Windows); every C name the
  gate allows has an address or a stated reason; a bundle that reaches a bounded name loads
  with grant `none`. On Windows the checked module lookup refuses another module, another
  export, the program's own module and an ordinal, each with its reason.
- Crates that still ask `system`: socket2 and mio (sockets and the poll of the system), a
  serial port crate on macOS and Windows (a device crate; the device grant is its place),
  console colours on Windows (env_logger), libc++'s atomic wait and `sysctl` on macOS (faer,
  atomic-wait). A `network` class of C names with descriptor checks is a design of its own.
  The lists outside Linux are an agent's dry links.
- The checked `syscall` holds the call numbers of x86-64 and AArch64 Linux; AArch64 Linux was
  not run. Its speed on a lock that waits is inside the noise of the test machine (ratios of
  medians 0.99 to 1.02 where a control with 5 % more work reads 1.03 and 1.11); to measure on
  real hardware.
- One runtime library. The study built a second runtime with the C glue for MinGW objects
  (`fprintf`, the stack probe); zstd and soxr nodes answer against it on both Windows runners.
  An object carries the tag of one runtime, so goofi ships one runtime, with the glue. The glue
  needs an unstable feature of the compiler (C variadics) or glue objects built at release.
- Load time. The first load of the wgpu bundle is 28 to 115 ms by system, where today's
  library opens in 3 to 8 ms. Remaining: the 2 MiB grain for threads is measured
  at two bundle sizes only, and not on a machine with one processor; a second use of the
  image takes 1 to 3 ms on macOS, and Windows keeps the memo on a volume with a change
  journal. The shared image needs an owner in goofi (the build's `Ready`) and a `Send` form.
  A refusal costs 25 to 45 ms more than a load, for the chain (Linux, noisy).
- **zstd on Windows x64 is slower from zig than from MSVC, by a condition in zstd's source.**
  Measured against today's MSVC library on the hosted runners, all forms in one process, 5 of
  5 runs, several x64 CPU kinds: zstd from zig objects 1.07 to 1.21; from `cl.exe` objects
  linked in memory 0.97 to 1.03; from clang-cl objects 0.95 to 1.03. Arm: zstd from zig 0.99
  to 1.00. soxr from zig is faster than the MSVC library on both (0.78 to 0.95 and 0.86 to
  0.88). Values: equal in every bit on x64; on Arm zstd equal in every bit and soxr within
  rounding (largest difference 5.4e-7 of the peak).
  The cause, shown both ways on two CPU kinds: `common/bits.h` of zstd 1.6.0 counts the
  trailing zeros of a 64-bit word with the compiler's builtin only where `__LP64__` is
  defined, and with `_BitScanForward64` where `_MSC_VER` is. Windows is LLP64, so a GNU-style
  compiler for Windows (zig, clang or gcc with the MinGW headers) takes the fallback with two
  32-bit halves and a branch, in the match loop. With `__LP64__` defined for the one file
  `zstd_double_fast.c` zig reads 0.95 to 1.02. Not the cause (agent report, measured): the
  loader (the same objects in a DLL are as slow), the `-O` level (zig gives clang `-O2` for
  `-O3`), frame pointers, the LLVM version, alignment, the triple.
  Decision: one compiler for every user, the bundled zig. No rule in the front: a define of
  `__LP64__` states a false data model for all C code. Rejected: the machine's `cl.exe` where
  MSVC is installed, because a user with no Visual Studio still gets the fallback and a
  node's bits and speed would depend on the PC. The row stays open for zstd built on the
  user's PC until zstd accepts `_WIN64` on that line (a report for upstream is an owner item).
  That one-line edit, `(defined(__LP64__) || defined(_WIN64))`, measured with zig and no
  other change, 5 of 5: 0.99 to 1.04 on two x64 CPU kinds where zig without it reads 1.09 to
  1.18, and 0.96 to 0.97 on Arm (0.98 to 1.01 without it); the answers equal the library's.
  How common the pattern is (agent report, from the sources of 7 C libraries behind `-sys`
  crates): zstd alone has it on a hot path.
- The contained child: its speed on Windows; a run as a normal Linux user; the device plane and
  a chain of nodes in one child. An installer for one user must give goofi's container an entry
  in the access list of the program folder (agent inference).
- A node that is linked in memory has no file: a debugger and a profiler need a symbol map that
  goofi writes. (A backtrace names the node's functions and an unmap is counted on every OS.)
- Move the loader, the capability classes, the build step and the tag into `goofi_build`; make
  the per-format loads private; move the shipped nodes to the same path; drop the `cargo` build
  of nodes and `Tool::Cargo` from the run-time path.
- Speed rows on a real Windows PC and a real Mac. The hosted Windows runners resolve 5 %; the
  hosted Mac does not.
- One run of the real-SAC stage of the probe with a public code-signing certificate.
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
- **The icon start, not seen by a person.** The GUI-subsystem entry on Windows (a launcher
  with no console must not give its version a console window), the `.desktop` file, the Quit
  op, a dialog when the opener of the browser fails (the text is then on the standard error
  only), a look on a Linux desktop. In goofi the notice page waits through
  `goofi_supervisor::timing`.
- **A durable apply on Windows on Arm** costs about twice an apply with no flush (Windows x64:
  about 1.5 times). Low I/O priority for the apply is not used: thread background mode made
  it 7 to 10 times slower on Windows (agent report, an earlier code state). The effect of an
  apply on a running recording is not measured. If wanted: the apply as a child process.
- The update, not verified: a power loss (the flush order is proved by a trace only); a first
  start that did not finish, through a door (the matrix covers it with fault hooks).
- `open` of the first prototype app failed on the hosted Mac also without the quarantine
  mark. Not reproduced on fresh copies (5 of 5 open). Seen once in 5: an open right after a
  refused open of the quarantined copy fails ("waiting for gatekeeper approval"). The cause
  of the first failure is not proven.
- What the owner signs for macOS (an inference from Apple's documents; the hosted Mac has
  System Integrity Protection off and enforces nothing): the stub, the launcher, the app and
  every Mach-O of each version tree with a Developer ID and the hardened runtime; the disk
  image and the tree archives notarized.
- An offline install test.
- Firefox and WebKit projects in the e2e suite.
- Check the ASIO licence statement in `audio-engine.md`: an agent reports that the ASIO SDK has
  a GPLv3 option since 2025-10-15.
- Legal review: NDI, Intel OpenMP, ASIO, the software H.264 encoder, `depth_pro_2`.

## Open

Owner decisions. A recommendation is given where the study has one.

- **The system grant.** Accept that a bundle with OS code of its own runs after one consent
  that names its system libraries, with no containment. The alternative is to refuse such
  bundles and offer `goofi_sdk::device` only.
- **A bundled C compiler.** Ship zig as a signed component, or state that a dependency with C
  needs a C compiler on the machine, as today. Size (agent report, from the project's
  archives): 97 to 105 MB packed, 359 to 398 MB on disk; cut to what the front needs for its
  own OS (the program, clang's and libc++'s headers, the libc headers of that OS): 62 to 71
  MB packed, 203 to 279 MB on disk, and the study bundles build the same with the cut tree.
  Licences read in the archive: zig MIT; LLVM parts Apache 2.0 with LLVM exceptions; the
  headers glibc LGPL, Linux GPL-2.0 with the syscall note, MinGW-w64 ZPL and others, Apple
  APSL (no APSL text in the archive): a point for a lawyer. Ship no perl, cmake, NASM or make
  (recommended): those crates have alternatives. zig refuses the GNU spellings of `-march`
  and `-mcpu`: a build script that passes its own fails (agent report, not fixed).
- **The price of one C compiler.** One path and no install by the user give one bundled C
  compiler. Against each system's own compiler it is faster on some C libraries and slower
  on others. zig objects over the library of the system's compiler, hosted runners, 5 of 5,
  a control of 5 % reads 1.04 to 1.06: Linux x64 (gcc) zstd 0.96 to 1.03, soxr 1.12 to 1.15;
  Linux Arm (gcc) zstd 0.97 to 0.99, soxr 1.07 to 1.14; macOS Arm (Apple clang, one Mac)
  zstd 0.99 to 1.02, soxr 0.96 to 0.97; Windows x64 (MSVC) zstd 1.07 to 1.25, soxr 0.82 to
  0.94; Windows Arm zstd 0.98 to 1.01, soxr 0.82 to 0.88. The Rust part of the same node:
  0.95 to 1.02 (1.05 on one Arm CPU kind, where two system-linked libraries with the same
  Rust code differ as much). Causes, shown both ways: soxr on Linux is one file
  (`fft4g32.c`), where gcc's loop vectorizer wins and no flag of clang helps; zstd on Windows
  x64 is one line of zstd (see "Remaining"). The same zig objects in a library that the
  system loads are as slow, so the loader is not a cause. Alternatives: the machine's own
  compiler where one is installed (a second path; a node's speed and bits depend on the PC),
  or C objects of common libraries prebuilt by the release with each system's compiler (a
  second source of objects; not built).
  Scope: only C code inside a crate that a user's bundle brings, compiled on the user's PC. It
  runs at run time, so the differences above are run-time speed of that C code. goofi, the
  runtime library with the SDK crates, the shipped nodes and every Rust node are not touched.
  The owner does not accept a C compiler whose code is up to 1.25 times slower (2026-12-14):
  zig as the one source of C objects is rejected. No setting of zig removes the two slow
  rows: zstd on Windows x64 is a line of zstd's source that no flag reaches (the `-O` level,
  the triple, alignment and the LLVM version were measured, agent report; a define of
  `__LP64__` states a false data model), and for soxr on Linux no flag of clang gives gcc's
  loop. No one compiler is the fastest on every library and every system (MSVC loses soxr to
  zig by 6 to 18 %), so only the objects of each system's own compiler are never slower than
  that compiler. Next, to build and measure (round 17): the release makes the C objects of
  the C libraries it knows with each system's own compiler (`cl.exe`, gcc, Apple clang), signs
  them into an index, and the one front (`goofi-cc`) answers a compile call from that index;
  the loader already links `cl.exe` objects in memory (zstd 0.97 to 1.03 of the MSVC
  library). To decide with numbers: what answers a call the index does not hold.
  Round 17, paused on 2026-12-14 before it was complete (report
  `.github/study-pause/c-objects-r17-report.md`, patch `.github/cspeed-probe/objnode.patch`,
  not merged). All of this is the agent's report; the lead read no job log of it:
  - The prototype records the answers of `cl.exe`, gcc and Apple clang into an index, and
    `goofi-cc` answers a compile call from it. Seven C libraries build from the index alone
    on Linux and Windows (x64 and Arm), six on the two Macs; no compiler starts on the user's
    Windows PC. A changed define, header, source, response file or flag is a miss (5 of 5).
  - Linux and macOS: every object is the same bytes as the system compiler's build. Speed on
    Linux Arm: every row at or below 1.004. Linux x64: two of eight rows are outside 1 %
    (1.007 to 1.024) with byte-equal objects; the agent reads the place of the code as the
    cause, with no fixture. So "never slower" is not shown on every row.
  - A setting of zig for the machine's own processor does not remove the slow rows.
  - Not measured or not read: the Windows rows (runs too noisy; run 49415219128 has longer
    rows), the Intel Mac load with the fix of the Mach-O reader (run 49412561542), the Arm
    Mac rows, the hit under the enforced stand-in (the fragment never ran).
  - Open defects it found: on Windows a node with zlib or oniguruma is refused with any
    compiler (its reading: every global function of an object counts as an entry, so
    functions that nothing reaches ask the `system` class); another version of the `cc`
    crate in a lock file misses every call.
  - Its proposal for a miss, for the owner: the machine's own compiler when one is present;
    with none, a refusal that names the package; zig only on request for a named package.
- **A node's own GPU device.** Allow a second device beside the engine's, or keep run-time GPU
  code to `.wgsl` shaders.

- **The reading of "wraps nodes safely".** The design above is consent and declaration, not
  containment. If hostile patches must be contained, the cost is 3 % to 17 % of speed on the
  best measured form, or a process boundary with the hop cost above.
- **A contained tier.** Offer "run contained" for the Rust signal nodes of a patch of another
  person (a confined child, slower), or keep "stopped until trusted" only.
- **Bundles with dependencies.** Accept a signed cargo in the toolchain (about 10 MB for each
  OS, compressed). Which proc macros are in the prebuilt set. Build scripts run in memory, or
  are refused.
- **Git.** gitoxide in the program (no SSH without an `ssh` program, no sparse checkout), or a
  signed MinGit. `library.md` ("release tools") says to bundle Git: the two files must agree
  after this decision. A Python requirement from git outside goofi's index needs a `git` program:
  refuse it or require Git.
- **A public code-signing certificate before the build starts.** It is the only way to show
  the node path under the real Smart App Control.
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
- **A uv tool door (`uv tool install goofi`).** It is one more door for the same
  signed launcher, not a second way to run goofi: a wheel for each platform holds the launcher
  as a script file (`goofi-<v>.data/scripts/goofi[.exe]`, about 0.5 MB), with no entry point
  and no Python file. The first start installs the version into the home root of the script
  door, never into uv's tool environment, and the button updates as for every door. goofi's
  own pinned uv stays the one owner of the Python tier. Measured with a prototype (uv 0.11.32,
  six runners, 5 of 5):
  - `uv tool install`, `uvx`, `pip` and `pipx` each place a file equal to the launcher byte
    for byte, and the test signature stays on it. With an entry point the placed file differs
    on every system; on Windows it is uv's own starter, with no signature, and the stand-in
    policy refuses it.
  - Linux and macOS: install, first start, button update, `uv tool upgrade` while goofi
    serves, `--force`, `--reinstall`, uninstall and install again keep the newest version.
    Control: with the root inside the tool environment `--force` and `--reinstall` lose it.
  - Windows, before round 16: `uv tool upgrade` and `uv tool uninstall` while goofi runs fail
    on the locked `goofi.exe` and leave a half state that uv does not repair (upgrade: new
    environment, old file, then "Nothing to upgrade"; uninstall: no environment, the file
    stays, then "not installed" and "Executable already exists"). The goofi version is not
    touched.
  - Windows, round 16: a launcher that a package manager placed alone moves its running
    file into `<root>\run` and puts an equal copy at uv's path; it stays one process and one
    code path. On Windows x64 upgrade and uninstall while goofi serves then work 5 of 5, and
    the form before fails 5 of 5. Limit, measured: with uv's folder on another drive than the
    root the file stays held (a rename does not cross a drive).
  - Windows on Arm, round 16: with no flag that names a Python, uv refuses the Arm wheel (5
    of 5) and installs the x64 wheel. The launcher asks the system for the machine's
    processor, so that x64 launcher installs and starts the Arm version; only the launcher
    runs emulated (47 to 94 ms of processor time in 30 s of serving; the version is the
    stand-in).
  - Windows on Arm, open: the whole cycle with the x64 launcher is right in 4 of 5 rounds in
    each of two steps (run 49377053795). In the other round `uv tool uninstall`, called at
    once after a goofi command ended, cannot remove the file. The step that repeats only that
    call counts 0 of 40 for each launcher in this run and 1 of 40 for the x64 launcher in the
    run before. No cause is shown. On Windows x64, Linux (x64 and Arm) and the Intel Mac
    the cycle is 5 of 5 in that run.
  - Not measured for this path: Ctrl-C and the console of a launcher that uv placed; the
    cost of the copy at each start; the uv door on the Arm Mac in round 16 (the job of run
    49377053795 was cancelled with no runner; the Intel Mac job passed).
  - `uv.exe`, the Python that uv manages and the environment's `python.exe` carry no
    signature. The stand-in policy refuses each; only the launcher runs. Where a policy stops
    uv, this door does not exist.
  - The Linux wheel tag must come from the launcher's glibc needs: a tag that is too low
    installs and then fails at start. musl is refused. The script door and uv both use
    `~/.local/bin/goofi`; uv refuses when the other is there.
  - The launcher's part (the home root for each system, the first-start install, the
    manifest address built in) is in the round 16 patch.
  - PyPI, from the source of its documentation: 100 MB for a file and 10 GB for a project by
    default; a deleted file name cannot be used again.
  The door saves no signing and no notarization: every door carries the same launcher. It has
  no icon. Recommended: an extra door for users who have uv, not in place of the native
  doors. The owner calls the door useful (2026-12-14). It needs the PyPI name (owner) and the
  open rows above.
  Not measured: a real index, real Smart App Control, a notarized file on a Mac.

- **A paid installer with an account** (the owner's idea, 2026-12-14). The source stays free
  to build with every feature; the signed installer and its updates are the paid goods. The
  licence is perpetual and covers the versions released in a period. Decided by the owner
  (2026-12-14): downloads stay public. The lead reads that as a yes to the rule below (a
  version runs in full when its release date is not after `updates_until`); not said in
  those words.
  - A licence check needs no secret in the source. The server signs a licence record with a
    private key and the program holds the public key. To publish the check and the public key
    shows nothing about how records are made. A private repository protects no secret here:
    the secrets are keys (code signing, the update roots, the licence key), and they live in
    the release CI and on the licence server.
  - No check in a program on the user's machine holds against a build from the source, and
    the owner allows that build. A changed signed binary loses its signature. So the checks
    hold for the users who do not build, which is the group that pays.
  - The repository is `AGPL-3.0-only`. Only the holder of all copyright may ship a build under
    other terms, so contributions need a grant. Any person may build and publish a full build
    under the AGPL; the name and the signature are what such a build cannot have.
  - One public source with the check in it. A build with no licence key built in is the full
    build. The record (account, `updates_until`) comes once at login and is checked offline.
    A version runs in full when its release date is not after `updates_until`, else in the
    free tier. Every door works as designed and the update server needs no gate; the page
    says before an install that a version is outside the licence.
  - The free tier (a node count, a rate) is one rule in the manager. A trial clock needs the
    account: a clock on the machine alone can be reset.
- **Any version, from goofi itself** (the owner, 2026-12-14). A user installs any released
  version through goofi's CLI or its page. A settings dialog (the component of the load
  patch dialog) holds the account login, the licence and its expiry, the versions, and the
  install of another version. Not built. What it changes in the update design:
  - The prototype's manifest names one version and refuses an older one ("downgrade"). The
    server must publish a signed list of releases: for each version its release date, its
    trees and their hashes for each platform, the launcher it needs, and a mark for a
    withdrawn version. The release date is in the signed list, because the licence rule
    reads it.
  - Two rules that must not mix. The list itself never goes back (a number that only grows,
    and an expiry), so a server cannot replay an old list. Inside the newest list the user
    may choose any version; an update with no choice still takes only a newer one.
  - The version trees, the trial start and the way back serve a chosen version as they serve
    an update: one code path. An op for the list and an op for the install, the same for the
    page, the CLI and MCP.
  - Behind every door: a package manager places the launcher; the versions are goofi's own.
    A manager's own version flag changes the launcher only.
  - To decide: what an older version does with a patch or a home that a newer version wrote
    (pre-launch there is no rule); how many versions stay on disk; whether a withdrawn
    version can still be installed.

## Not verified

- The node path under Smart App Control itself. The control was on once on a hosted runner and
  blocked the test signer, as it must. Microsoft's rule set was read in audit mode with no
  cloud reputation; the enforced runs used the stand-in.
- A public code-signing certificate. Every run used a test signer.
- A Mac with System Integrity Protection on; notarization; x86-64 macOS.
- Speed on a real PC and on macOS. The Windows rows come from hosted runners.
- A C dependency built by zig is not always bit-equal to one built by MSVC: on Windows on Arm
  soxr agrees within rounding only (x64: every bit, in three runs).
- A discrete GPU, and a real GPU on Windows and Linux. The wgpu node ran on a CPU device there
  (Vulkan, DX12) and on the integrated GPU of a hosted Mac.
- Bluetooth with an adapter on Windows: the runners have none.
- Agent reports on the round of 2026-12-09 that the lead did not run again: the class sets of
  the 86 crates outside Linux x86-64 and with rustc 1.100.1, the survey of 30 `-sys` crates, the
  ABI comparison of MinGW and MSVC objects, every speed row of the C and GPU nodes, link times.
- The install doors with goofi itself. The probe installs a small stand-in program with the
  same launcher, trees and update ops, not the real release with its toolchain.
- An install from the winget community source, a Developer ID app, a cask from a real tap, a
  real standard account on Windows (the test token keeps High integrity).
- A run of the contained child as a normal Linux user (every run was as root).
- A real 16 KiB or 64 KiB AArch64 Linux kernel (qemu does not enforce the page size).
- Agent reports that the lead did not run again: the device API prototype, the trust gate
  prototype beyond its test suite, the speed table of the contained child, the share of sample
  crates that build with no linker (46 of 60), encoder numbers, package manager rules, licence
  statements.
- A test failure of the repository at `58533f6`:
  `running::a_cable_that_replaces_a_cable_takes_the_frame_of_the_one_it_replaced`. The cause
  was not examined.
