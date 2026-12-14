# Round 17, task C: C code in a node's dependency, from objects of each system's own compiler

`S` = `/tmp/claude-0/s/819258799340/scratchpad`. Repository `kairoshive/goofi`, branch
`claude/affectionate-albattani-giwcir`. Every number below is from tool output that I read. A
line that is my reading and not a measurement has the word "reading" or "hypothesis".

## State

This report is a state at a pause that the owner asked for (2026-12-14, 23:05Z). The task is not
complete. The section "State at the pause" names the runs that were in progress, what to read
in them, and the exact next step. Runs 4 and 5 are not read in full.

| Task | State | Evidence |
|---|---|---|
| Prototype: `goofi-cc` answers a compile call from an index of system-compiler objects | done | Patch `S/r17/C/objnode.patch` (23 files, 1782 insertions, 57 deletions; applies to a fresh `git archive HEAD` of `.github/sac-probe/objnode`: "APPLY-OK-ON-HEAD"). Probe `.github/cspeed-probe/` (commits de4899f, eb4c41c, 5f8f64d, f9b1dba, 236471b). |
| (a) the key, with a fixture | done on 5 systems | 8 fixture lines, each x5, on Linux x64, Linux Arm, Windows x64 (2 jobs), Windows Arm: run 49408164795, jobs 152075881122, 152075881153, 152075881074, 152075881327, 152075881220. macOS: 6 lines x5 (run 49403835979, jobs 152060557854, 152060558133); the response-file lines on macOS: x5 in run 49408164795 (jobs 152075881371, 152075880528). |
| (b) a call that the index does not hold | done, with a recommendation | Three policies built and run on every system (same jobs). See "(b)". |
| (c) coverage | done for the set built; the survey is local and Linux x64 only | Index sizes per system: see "(c)". Survey: `S/r17/C/survey2.log` (one run). |
| (d) two C runtimes in one node | done on Windows x64 and Arm with no policy; NOT run under the policy | "obj-mixed-4 ... x5 exit=0 :: LOADED" (run 49408164795, jobs 152075881074, 152075881327, 152075881220). |
| (e) bits | done on Linux x64, Linux Arm, Windows x64, Windows Arm, macOS Arm | "ccompare ... BITS: 4410 values, 4410 with the same bits" x5 (same jobs; macOS Arm: run 49403835979 job 152060558133). Intel Mac: not measured (the node was refused in runs 1 to 3; the job of run 4 with the fix had not ended at the pause). |
| (f) what the release needs | answered; the record job is measured, signing and update are design | See "(f)". |
| Acceptance rows | part: see "Rows" | Linux Arm: every row at or below 1.004. Linux x64: 6 of 8 rows inside or faster, 2 rows outside by 0.7 to 2.4 % with objects that are the same bytes. Windows: Windows: the rows that count are inside for zstd (one job), libdeflate, lz4 and bzip2 (Arm); soxr has no row that counts; no row for oniguruma and zlib. macOS: NOT MEASURED to the rule. |
| Hit under the enforced stand-in policy | fragment delivered, NOT run | `deps/objindex-fragment.ps1` in the patch, hooked in `win/sac-fragment.ps1`. Its expected lines are labelled INFERENCE. The lead merges and runs it. |
| Clippy 0 warnings, tests five times | done for the patch of run 4 | `S/r17/C/check7.log`: objload tests "54 passed" x5; clippy exit 0, 0 warnings, 0 errors for `objload` and `win` on six targets, c-glue on two Windows targets; bundle clippy 0 warnings with no feature, `more2`, `more3`, `more`; host tests "6 passed" x5. |
| "Can we configure zig to be faster?" | answered with rows | See that section. |

Runs of the probe workflow (`C speed probe`):

- Run 1: 49399167548 (de4899f). Run 2: 49403835979 (eb4c41c). Run 3: 49408164795 (5f8f64d).
  Run 4: 49412561542 (f9b1dba). Run 5: 49415219128
  (236471b), in progress at the pause.
- Jobs of run 3: Linux x64 152075881122, Linux Arm 152075881153, Windows x64 a 152075881074,
  Windows x64 b 152075881327, Windows Arm 152075881220, macOS Arm a 152075881371, macOS Arm b
  152075881095, Intel Mac 152075880528.
- Jobs of run 4: Linux x64 152091509884, Linux Arm 152091509410, Windows x64 a 152091509793,
  Windows x64 b 152091509879, Windows Arm 152091509939, Intel Mac 152091509852 (in progress at
  the pause), macOS Arm a 152091509935 and b 152091509805 (queued at the pause).
- Logs that I read are in `S/r17/C/ci/` (`r1-*.log` to `r4-*.log`). `S/r17/C/src/rng.py` and
  `S/r17/C/src/table.py` make the tables below from a log.

## The design as built

One front, one loader, the same node source on every system. The index is data.

- **Record (the release).** The signed host is the C front by its file name (`goofi-cc`,
  `goofi-c++`, `goofi-ar`, hard links). With `OBJHOST_CC_RECORD=1` it starts the system's own
  compiler for each compile call of a build script (`cl.exe` found with `find-msvc-tools`, `cc`
  on Linux and macOS) and writes the answer into the index: exit code, stdout, stderr and the
  output bytes, addressed by content. The front has no knowledge of a C dialect or of a library.
  For `cl.exe` it adds two flags at record time: `/Zl` (no default library name in the object)
  and `/D_NO_CRT_STDIO_INLINE` (the printf family stays a call of a name that the runtime
  lends).
- **Answer (the user's PC).** With `OBJHOST_CC_INDEX` the same front makes the key of the call
  and copies the answer. No compiler starts. Measured with the Windows process audit: "C
  compilers, linkers and archivers among them: 0" for the user build (run 49408164795, job
  152075881074), and on Linux and macOS the user build runs on a PATH with no compiler.
- **Link.** rustc puts the object into the rlib as today; `objload` links it in memory. The
  capability classes, the directive gate and the reach rule apply to an index object as to an
  object made on the machine.
- **Layout.** `<index>/<triple>/calls/<key>`, `answers/<sha256>`, `packages/<name>-<version>`,
  `compiler` (the compiler's path and the flags the front added).

Environment of the front: `OBJHOST_CC_INDEX`, `OBJHOST_CC_RECORD`, `OBJHOST_CC_MISS` (`refuse`,
the default; `system`; `zig`), `OBJHOST_CC_ZIG`, `OBJHOST_CC_RETRY`, `OBJHOST_CC_LOG`.

## (a) The key

The key is the SHA-256 of these lines: a format line (`goofi-cc index 1`), the target, the
driver (C or C++), the working directory with its machine part replaced by a root name, every
argument with machine paths replaced by root names (`{out}` for `OUT_DIR`, `{crate}` for the
package directory, `{DEP_X_Y}` for a path that another build script gave, `{crates}` for the
registry), `file <extension> <sha256>` for each argument that is a file, `arguments <sha256>`
for a response file (`@file`), the output argument, the defines (a run of defines of distinct
names is sorted, because some build scripts pass them in hash order), and the values of the
variables through which a compiler takes flags or search paths (`CL`, `_CL_`, `CPATH`,
`C_INCLUDE_PATH`, `CPLUS_INCLUDE_PATH`, `OBJC_INCLUDE_PATH`, `MACOSX_DEPLOYMENT_TARGET`,
`SOURCE_DATE_EPOCH`).

Behind a key the index holds facts that the front checks before it answers:

- `file <name> <sha256>` for every file below a root that the compile read (from `-MD -MF` of gcc
  and clang, `/sourceDependencies` of `cl.exe`). A header of the crate with one other byte is a
  miss.
- `none <name>` for every place on the search path before a file that was read: a new file
  there is a miss.
- A file outside the roots must be under the compiler's own include directories (the system's
  headers and the SDK). Else the call is "unportable" at record time and is not in the index.
  Measured: 0 of 139 calls of the six libraries are unportable ("[index] calls with no portable
  answer: 0", run 49408164795, job 152075881122).

What follows for the headers of the user's machine: they are not read. The object was compiled
against the release machine's system headers (glibc's, Microsoft's, Apple's), and the answer is
that object. This is the same object that a library built by the project's CI would hold.

Fixture (`ckey`, one C file with one header; probe section "the key"). Each line x5, on Linux
x64, Linux Arm, Windows x64 (2 jobs) and Windows Arm in run 49408164795:

| Line | Answer |
|---|---|
| the same call in another directory | hit, the same object (`exit=0`, the same sha256) |
| BROKEN one define changed | miss, `exit=1`: "no call of the release has this source, these flags and these defines" |
| BROKEN one byte of a header changed | miss: "`{crate}/include/k.h` is not the file of the release's call" |
| BROKEN one byte of the source changed | miss |
| BROKEN a new header before one that the call read | miss: "`{crate}/src/k.h` is new: it is before a file of the release's call on the search path" |
| BROKEN a variable through which the compiler takes flags or a search path | miss |
| the same call with a response file | hit |
| BROKEN one byte of a response file changed | miss |

Log line (job 152075881122): "[key: BROKEN one byte of a header changed] x5 exit=1 :: goofi cc:
the index of this release does not hold this call of ckey-0.1.0 (k.c): `{crate}/include/k.h` is
not the file of the release's call". The log of the fixture: "[key] log: 10 hit, 30 miss, 2
record".

Two defects of the key that the work found, each fixed and shown both ways:

1. A response file was hashed by its name and not by its bytes: a wrong hit. Local fixture, 5
   runs each way: the old host answered the old object 5 of 5 (`exit=0`); the new host misses 5
   of 5; the same file hits 5 of 5. In CI since run 3 (the last two lines of the table).
2. Defines in hash order (libdbus-sys) and a path from another build script (libgit2-sys,
   `DEP_Z_INCLUDE`) gave a miss for the same call: local, 5 of 5 miss before, 5 of 5 hit after
   (`S/r17/C/survey-two.log`).

One hazard that is open (local, Linux x64, ONE run each way, so a finding and not a proof): the
key holds every argument, and the `cc` crate makes the arguments. The same bundle with `cc`
1.2.40 in its lock file against an index that was recorded with `cc` 1.13.0: exit 101, 19 hit,
157 miss. The difference of one call: `cc` 1.13.0 adds `-march=x86-64` and `-w`. After I
recorded the `cc` 1.2.40 calls into the same index (139 record calls; the index grew from 273 to
413 files and from 4119329 to 4600623 bytes; the answers grew from 127 to 128, because the
objects are the same bytes), both lock files hit. So a user's lock file with another `cc`
version misses every call. Two ways out, neither measured: goofi pins the `cc` crate for a
wrapped build (a cargo `[patch]` to the version of the release), or the release records with
each `cc` version in use (the cost is `calls` entries, not objects).

## (b) A call that the index does not hold

Three policies are in the front and were run on every system (run 49408164795; Linux x64 job
152075881122 for the lines quoted). The fixture is the bundle with one define more
(`CFLAGS=-DGOOFI_PROBE=1`): every call of every library misses.

| Policy | What happens | Measured |
|---|---|---|
| `refuse` (default) | The build stops. The message names the package, the file and the reason. | "[build away/miss-refuse] cargo exit=101 in 2 s; goofi-cc calls: 6 hit, 138 miss". Message: "goofi cc: the index of this release does not hold this call of soxr-sys-0.1.3 (soxr.c): no call of the release has this source, these flags and these defines" |
| `system` | The front starts the machine's own compiler for the missed call, when the machine has one. With none it refuses. | With a compiler: "cargo exit=0 in 18 s; ... 138 miss, 138 system", node "LOADED" x5 with the same answers. With none: "cargo exit=101", message "...; this machine has no C compiler of its system for x86_64-unknown-linux-gnu". Windows x64: "137 miss, 137 system", `cl.exe` 137 starts. |
| `zig` | The bundled zig compiles the WHOLE package from its first call, from the next build. | First build: "cargo exit=101 ... 6 miss, 132 zig", message "...; the next build compiles lz4-sys-1.11.1+lz4-1.10.0 with the bundled compiler". Second build: "cargo exit=0 in 11 s; ... 288 zig". |

Why zig cannot answer one missed call inside a package: a build script first asks the compiler
which flags it takes (the `cc` crate's probes) and then passes flags of that compiler family.
After probes that the index answered as gcc, zig gets `-march=x86-64` and refuses it. So zig
takes a package whole or not at all. The front keeps the package names in `OBJHOST_CC_RETRY`.

The price of zig for a missed package is the price that the owner rejected, now measured on six
libraries (see "Rows"): up to 1.29 on Linux x64 (libdeflate), 1.14 (soxr); 1.25 on Windows Arm
(libdeflate's checksums); 1.11 to 1.12 on Windows x64 (zstd).

**Recommendation.** In this order:

1. A hit from the index. No compiler, the system compiler's speed and bits.
2. On a miss, the machine's own compiler when the machine has one (`system`), with one line that
   names the package and says that it was compiled on this PC. The code is as fast as today,
   because it is today's path for that package. The bits of that package then depend on the PC,
   as today.
3. With no compiler on the machine: refusal, with a message that names the package, the version
   and the reason, and that says how the package gets into the index.
4. zig only as an explicit choice of the user for a named package, with a message that names it
   and the measured range. Not automatic.

Who loses what:

| Policy on a miss | A user with a compiler | A user with no compiler |
|---|---|---|
| refuse only | loses the package until a release has it, although the PC could compile it as today | loses the package until a release has it |
| system, else refuse (recommended) | loses nothing against today; the package is not the release's bits | loses the package until a release has it; today this user cannot build any crate with C, so nothing that works today is lost |
| zig, automatic | gets code up to 1.29 times slower with no choice (rejected by the owner) | gets a build that works, with code up to 1.29 times slower for that package |
| zig, on request (step 4) | loses nothing | can choose a slower package over no package |

The owner decides. The point against step 2 is point 5 of the brief (a second path; speed and
bits depend on the PC). It is here a part of the answer and not the design: a hit never uses
it. The point against refusal alone is the user's own C file and the crate version of last
week: both are misses by definition.

## (c) Coverage

**goofi's own bundles.** Read in the lock files: the node bundles of the repository have no
crate with a C build step. The application's lock file has alsa-sys, asio-sys, jack-sys,
libdbus-sys and midir with a C or binding build step; they belong to the goofi program, which
the release builds, and not to a node.

**The set that I built.** Seven libraries, chosen as different kinds of C code:

| Library (crate) | Kind | Why |
|---|---|---|
| zstd (zstd-sys 2.2.0) | match finder and entropy coder | given by the brief; the slow row of zig on Windows x64 |
| libsoxr (soxr-sys 0.1.3) | float DSP, loops that a vectorizer takes | given by the brief; the slow row of zig on Linux |
| libdeflate (libdeflate-sys 1.27.1) | hand-written SIMD, chosen by a check of the processor at run time | intrinsics and target attributes; two rows: checksums and compression |
| lz4 on blocks of 64 bytes (lz4-sys 1.11.1) | many small calls from Rust into C | the call boundary and the place of the code decide |
| oniguruma (onig_sys 69.9.3) | large tables and a bytecode interpreter | Unicode tables, indirect jumps |
| zlib (libz-sys 1.1.33) | table-driven C of 1995 | the C library that most crates carry |
| bzip2 (bzip2-sys 0.1.13) | block sort | branches that follow the data, cache misses; added in run 4 for a third library on Windows |

**Size of the index of that set** (six libraries, run 49408164795; "[index] N files, N bytes"):

| System | Compile calls | Files | Bytes | tar.gz | tar.xz | Record build | User build (all hits) |
|---|---|---|---|---|---|---|---|
| Linux x64, gcc 13.3.0 | 139 | 274 | 4119870 | 1350263 | 901308 | 19 s | 3 s, 144 hit |
| Linux Arm, gcc 13.3.0 | 138 | 271 | 3757360 | 1305362 | 833820 | 19 s | 3 s, 143 hit |
| Windows x64, cl.exe 14.52.37025 | 139 | 286 | 4869769 | 1556805 | not made | 21 s | 4 s, 149 hit |
| Windows Arm, cl.exe 14.52.37025 | 141 record calls | 286 | 5028630 | 1607303 | not made | 16 s | 4 s, 149 hit |
| macOS Arm, Apple clang 21.0.0 (run 2, job 152060558133) | 141 | 277 | 2789508 | 965714 | 603220 | 13 s | 2 s, 156 hit |
| Intel Mac, Apple clang 17.0.0 (run 2, job 152060557854) | 141 | 279 | 3169345 | 1113843 | 750048 | 49 s | 9 s, 156 hit |

With bzip2 (seven libraries): run 49412561542. Linux x64 (job 152091509884): 146 calls, 289
files, 4224408 bytes, tar.gz 1394952, tar.xz 935032, record 28 s, user build 3 s with 152 hits.
Linux Arm (152091509410): 145 calls, 287 files, 3849460 bytes, tar.gz 1345137, tar.xz 862672,
record 19 s, 151 hits. Windows x64 (152091509793): 146 calls, 300 files, 4999506 bytes, tar.gz
1599192, record 18 s (35 s in job 152091509879). Windows Arm (152091509939): 146 calls, 300
files, 5175944 bytes, tar.gz 1654307, record 27 s.

Per package on Windows x64 (job 152075881074): libdeflate 11 calls and 214361 bytes of output,
zlib 15 and 200697, lz4 4 and 325883, oniguruma 50 and 1087697, soxr 21 and 382898, zstd 40
and 1990370.

**The common crates.** Source of the list: the 30 most downloaded `-sys` crates with C code,
the list of round 7 (`S/r7/F/scripts/syslist.txt`). Local survey, Linux x64, gcc, ONE run
(`S/r17/C/survey2.log`): record, then a user build from the index alone in another directory.

- 16 of 30 are served whole (record `exit=0`, user build `exit=0`, every call a hit): zstd-sys
  (40 calls, 1.8 MB), libsqlite3-sys (2, 3.3 MB), aws-lc-sys (406, 19.5 MB), libz-sys (16),
  bzip2-sys (8), libgit2-sys (223, 15.7 MB), lz4-sys (5), secp256k1-sys (9), libmimalloc-sys
  (3), libfuzzer-sys (28), lzma-sys (74), libdbus-sys (92), liblzma-sys (79), libnghttp2-sys
  (27), ittapi-sys (3), backtrace-sys (9).
- Not served (14). What the log shows: openssl-sys vendored ("22 unportable", record exit 101)
  and libssh2-sys with it ("317 unportable"); curl-sys (the user build fails in openssl-sys);
  libz-ng-sys and sasl2-sys (1 unportable call each, record exit 101); rdkafka-sys ("proc macro
  `rustversion 1.0.23` ... is not in goofi's prebuilt set"); tikv-jemalloc-sys, jemalloc-sys,
  librocksdb-sys, aws-lc-fips-sys, objc-sys (the build script fails at record time);
  freetype-sys, alsa-sys (the user build fails); vswhom-sys (no compile call on Linux). The
  reasons behind those lines are my reading of the crates, not measured: perl and make for
  OpenSSL, autotools for jemalloc, cmake or bindgen for rocksdb and aws-lc-fips, the system's
  dev package for freetype and alsa.
- An index of the 16 on Linux x64 is 50930431 bytes before packing (the sum of the "index N
  bytes" cells of the 16 lines, made by a script).

Not measured: the survey on Windows, macOS and Linux Arm.

## (d) Two C runtimes in one node

Built: the index without its soxr-sys package, policy `zig`. soxr comes from zig (MinGW ABI on
Windows), the other libraries from `cl.exe` (MSVC ABI), in one node.

- Windows x64 (run 49408164795, job 152075881074): "[build away\obj-mixed-4] cargo exit=0 in 4
  s; goofi-cc calls: 59 hit, 24 zig, 4 ar"; "[obj-mixed-4: two C runtimes' objects in one node,
  test 0] x5 exit=0 :: LOADED asks `environment,time,stdio` grant `environment,time,stdio`, 79
  objects, ... :: call [0.0] -> [10600.0, 262144.0, 52942.0, 1.0, 59008.0, 27056.0]"; test 1
  (soxr from zig) x5 LOADED with the same numbers as the `cl.exe` node on x64
  (0.0010262281).
- Windows Arm (job 152075881220): the same, x5 LOADED. The soxr numbers of zig differ from those
  of `cl.exe` there (0.0010122638 against 0.0010142028).
- Speed of the mixed node: each library keeps the speed of its compiler (soxr reads as obj-zig,
  the others as obj-index; rows "obj-mixed" in the logs).

Why it works: neither object carries a C runtime. Each asks names (`malloc`, `memcpy`,
`fprintf`, `__acrt_iob_func`), and the one runtime library lends them from the one UCRT. The
`/Zl` flag keeps the MSVC default library names out of the object.

Under the enforced policy: NOT run. The fragment has the line "[objindex: cl.exe objects and
zig objects in one node, test 0]". What follows for (b): a node with one missed package is
possible with either policy; the limit is not the runtime but the build script (zig takes a
package whole).

## (e) Bits

- The objects. On Linux and macOS the index build's archive members are the same bytes as the
  members of a plain cargo build with the system compiler, for every archive: "[objects
  libzstd.a] index build against lib: 37 of 37 members are the same bytes" and the same for
  libdeflate (11 of 11), libz (15 of 15), liblz4 (4 of 4), libonig (48 of 48), libsoxr (10 of
  10): Linux x64 job 152075881122, Linux Arm job 152075881153 (zstd 36 of 36), macOS Arm run 2
  job 152060558133, Intel Mac run 2 job 152060557854 (against `lib-pin`, the same deployment
  target).
- On Windows the code sections are compared (a COFF object holds a time stamp). Members with the
  same code bytes: deflate 11 of 11, soxr 10 of 10, lz4 3 of 4, onig 40 of 48, z 13 of 15, zstd
  33 of 36 on x64 (job 152075881074); on Arm lz4 4 of 4, onig 44 of 48, z 13 of 15, zstd 33 of
  36 (job 152075881220); bz2 6 of 7 on x64 and 7 of 7 on Arm (run 4). The cause is not shown.
  The index objects are compiled with two flags more (`/Zl`, `/D_NO_CRT_STDIO_INLINE`); my
  reading was that the members that differ use the printf family, but lz4 and bz2 differ on
  x64 and not on Arm, which that reading does not explain. So on Windows the index objects are
  `cl.exe` objects, and not in every member the code of today's library.
- The answers. `objhost ccompare` with bound 0, node of index objects against the library of
  the system compiler: "input 6: obj against lib: BITS: 4410 values, 4410 with the same bits,
  largest difference 0 ulp" (the whole soxr output) and "input 0 ... BITS: 6 values, 6 with the
  same bits" (zstd), each x5, on Linux x64, Linux Arm, Windows x64 (2 jobs), Windows Arm (run
  49408164795) and macOS Arm (run 49403835979 job 152060558133).

## (f) What the release needs

- **The record job.** One job per target on a runner with that system's compiler: cargo with
  the host as `RUSTC_WRAPPER` and `goofi-cc` as `CC`, `OBJHOST_CC_RECORD=1`, over a bundle that
  names the packages. Measured for six libraries: 16 to 49 s of build (table in "(c)"), 3 to 5
  MB of index, 0.6 to 1.6 MB packed. For the 16 common crates on Linux x64: 2 to 44 s each
  (survey, one run).
- **The compiler is a part of the release's identity.** The index names it (`compiler` file:
  "C:\Program Files\Microsoft Visual Studio\18\Enterprise\VC\Tools\MSVC\14.52.37025\bin\HostX64
  \x64\cl.exe :: /Zl /D_NO_CRT_STDIO_INLINE"). A runner image with a new compiler gives other
  objects for the next release, as it does today for every library that CI builds. Linux: the
  objects are made against the runner's glibc headers; the oldest glibc that the release
  supports must be the record machine's (design, not measured).
- **Signing.** The index is data, and the loader's gate checks every object as it checks an
  object made on the machine. The release's manifest covers the index as it covers the runtime
  library: one hash per target archive in the signed manifest (design; the update prototype
  owns the manifest, I did not touch it). An index that is not the release's is then a miss or
  a refusal, never a load without the gate.
- **Update with a version.** The index is a component of the release with the release's
  version (`index/<triple>/`), replaced whole with it. An index outside the release cycle (a
  new crate version between two releases) is the same archive under its own version in the
  manifest (design, not built).
- **What a bundle author does.** Nothing for a package that the index holds. For a new package:
  a line in the release's record bundle (the crate, its version, its features), then the record
  job. The key depends on the features, the defines and the `cc` crate version (see the hazard
  in "(a)"), so the record bundle must name what users' bundles name.
- **Not solved by the index:** a crate that needs perl, cmake, NASM or autotools at build time
  (they run on the user's PC before any compile call); a crate whose build script reads the
  system's dev packages.

## Rows

The bench: `objhost xbench` holds every form in one process, one call of each per round, the
order rotated each round, 11 rounds, 5 runs. `lib` is today's form: the library that plain
cargo builds with the system compiler and that the system loads. `control` is `lib` with 5 %
more work. `lib2` is a copy of `lib` (the A/A row). `lib-link2` is `lib` linked again with
`-C link-dead-code`: its C members are the same bytes (measured: "lib-link2 against lib: 37 of
37 members are the same bytes"), and only the place of the code in the library differs.
`obj-index` is the node of index objects, linked in memory. `obj-zig` is the rule of round 11
(zig alone). `obj-zig-cpu` is zig with `-mcpu=native`. Each cell is the range over 5 runs of
the ratio of medians to `lib`. Verdict, for the first object form of the table: "in" = the
control reads 1.04 to 1.06, the A/A row is inside 1 % and the form is inside 1 %; "faster" = no
run above 1.01 and a run below 0.99; "OUT" = a run above 1.01; "control fails" and "A/A fails" =
the row does not count; "no row" = no node with that library loads. On Windows the bench of
runs 1 to 4 has 11 rounds; on macOS 21.

Summary of the verdicts (the tables follow):

- **Linux Arm** (Neoverse-N2): every row of `obj-index` is at or below 1.004 in run 4 (eight
  rows) and in run 3 (seven rows). No row is slower.
- **Linux x64**: on the AMD EPYC 7763 (run 4) six rows are at or below 1.003 and two are
  outside: libdeflate 1.007 to 1.012 and zlib 1.007 to 1.013. On the Xeon 6975P-C (runs 1 to 3)
  five rows are inside or faster and two are outside: libdeflate 1.018 to 1.022 and oniguruma
  1.023 to 1.024. oniguruma reads 0.962 to 0.969 on the AMD. The objects are the same bytes as
  the library's in every run.
- **Windows x64**: the node of seven libraries is refused (see the defect below), so the rows
  are from the node of four and of five. The hosted runners are noisy: in run 4 job a every
  control fails. Rows that count: zstd 0.994 to 1.002 (run 4 b), checksums 0.998 to 1.003 (run 3
  b) and 0.991 to 1.000 (run 4 b), lz4 1.004 to 1.008 and 0.995 to 1.005; libdeflate is OUT in
  run 4 b (1.014 to 1.021) and inside by minimums in run 3 b (0.997 to 1.001). soxr: the
  control fails in every job. bzip2: the control fails in both jobs. No row for oniguruma and
  zlib.
- **Windows Arm**: rows that count: checksums 1.000 to 1.001, libdeflate 0.999 to 1.002, lz4
  0.997 to 1.000 (run 3); libdeflate 0.985 to 1.002, lz4 0.991 to 0.994, bzip2 1.001 to 1.006
  (run 4). zstd and soxr: the control fails.
- **macOS Arm**: NOT MEASURED to the rule. In the four jobs that I read (run 1 job
  152043904021, run 2 jobs 152060558133 and 152060557919, run 3 job 152075881371) the control or
  the A/A row fails for nearly every row. One job (152060558133) has two rows that count: zlib
  inside (0.997 to 0.999) and oniguruma OUT (1.002 to 1.022 with an A/A row of 0.999 to 1.007).
- **Intel Mac**: NOT MEASURED. The node of index objects was refused by the loader in run 1
  (job 152043904303), run 2 (152060557854) and run 3 (152075880528). The job with the fix (run
  4, 152091509852) was in progress at the pause. Its rows were noisy in runs 1 and 2 (spread 13
  to 300 %).

So the acceptance "inside the A/A spread, 5 of 5, for zstd, soxr and three more, on six
systems" holds on Linux Arm, holds on Linux x64 for six of eight rows, is not shown on Windows
for soxr and for a third more library on x64, and is not measured on macOS.

**Linux x64, run 4 (49412561542, job 152091509884), AMD EPYC 7763, gcc 13.3.0, the final patch.** Log `S/r17/C/ci/r4-linux-x64.log`; each row is `grep '\[xbench <row> ' <log>` (5 lines).

| row | control | lib2 | lib-link2 | obj-index | obj-zig | obj-zig-cpu | verdict |
|---|---|---|---|---|---|---|---|
| zstd | 1.046 to 1.049 | 0.994 to 1.000 | 0.988 to 0.993 | 0.977 to 0.981 | 0.957 to 0.967 | 0.982 to 0.991 | faster |
| soxr | 1.046 to 1.049 | 0.997 to 1.007 | 0.998 to 1.004 | 0.997 to 1.003 | 1.117 to 1.121 | 1.011 to 1.016 | in |
| libdeflate checksums | 1.046 to 1.049 | 0.999 to 1.002 | 0.969 to 0.972 | 0.968 to 0.983 | 0.968 to 0.974 | 0.969 to 0.980 | faster |
| libdeflate | 1.046 to 1.050 | 0.998 to 1.007 | 0.998 to 1.003 | 1.007 to 1.012 | 1.239 to 1.245 | 1.219 to 1.228 | OUT |
| lz4 small blocks | 1.048 to 1.049 | 0.999 to 1.001 | 0.960 to 1.041 | 0.985 to 0.991 | 0.937 to 1.015 | 0.944 to 1.022 | faster |
| oniguruma | 1.048 to 1.053 | 0.999 to 1.004 | 1.028 to 1.041 | 0.962 to 0.969 | 0.921 to 0.937 | 0.909 to 0.925 | faster |
| zlib | 1.050 to 1.051 | 0.998 to 1.000 | 0.992 to 0.995 | 1.007 to 1.013 | 0.989 to 0.993 | 0.989 to 0.992 | OUT |
| bzip2 | 1.048 to 1.051 | 0.999 to 1.002 | 1.001 to 1.004 | 0.997 to 1.001 | 1.028 to 1.031 | 1.027 to 1.029 | in |

**Linux x64, run 3 (49408164795, job 152075881122), Intel Xeon 6975P-C, gcc 13.3.0, six libraries.** Log `S/r17/C/ci/r3-linux-x64.log`; each row is `grep '\[xbench <row> ' <log>` (5 lines).

| row | control | lib2 | lib-link2 | obj-index | obj-zig | obj-zig-cpu | verdict |
|---|---|---|---|---|---|---|---|
| zstd | 1.040 to 1.050 | 0.993 to 1.000 | 0.995 to 1.006 | 0.997 to 1.004 | 1.010 to 1.024 | 0.978 to 0.990 | in |
| soxr | 1.044 to 1.051 | 0.998 to 1.005 | 0.993 to 0.998 | 0.997 to 1.004 | 1.134 to 1.140 | 1.022 to 1.028 | in |
| libdeflate checksums | 1.040 to 1.057 | 0.992 to 1.009 | 0.992 to 1.011 | 0.990 to 1.006 | 0.993 to 1.008 | 0.988 to 1.007 | in |
| libdeflate | 1.044 to 1.050 | 0.999 to 1.004 | 1.004 to 1.006 | 1.018 to 1.022 | 1.287 to 1.291 | 1.307 to 1.313 | OUT |
| lz4 small blocks | 1.047 to 1.051 | 0.997 to 1.000 | 0.988 to 1.005 | 0.984 to 0.987 | 0.966 to 0.974 | 0.956 to 0.963 | faster |
| oniguruma | 1.049 to 1.050 | 0.999 to 1.003 | 1.033 to 1.035 | 1.023 to 1.024 | 0.924 to 0.933 | 0.929 to 0.935 | OUT |
| zlib | 1.049 to 1.051 | 0.998 to 1.001 | 1.018 to 1.021 | 1.002 to 1.007 | 0.984 to 0.985 | 0.996 to 0.998 | in |

**Linux Arm, run 4 (job 152091509410), Neoverse-N2, gcc 13.3.0, the final patch.** Log `S/r17/C/ci/r4-linux-arm.log`; each row is `grep '\[xbench <row> ' <log>` (5 lines).

| row | control | lib2 | lib-link2 | obj-index | obj-zig | obj-zig-cpu | verdict |
|---|---|---|---|---|---|---|---|
| zstd | 1.042 to 1.050 | 0.994 to 1.000 | 0.996 to 1.003 | 0.994 to 1.003 | 0.984 to 0.989 | 0.932 to 0.942 | in |
| soxr | 1.046 to 1.049 | 0.998 to 1.002 | 0.997 to 1.002 | 0.996 to 1.000 | 1.131 to 1.137 | 1.149 to 1.156 | in |
| libdeflate checksums | 1.049 to 1.052 | 0.998 to 1.003 | 0.997 to 1.000 | 0.999 to 1.004 | 0.992 to 0.999 | 0.993 to 0.995 | in |
| libdeflate | 1.045 to 1.049 | 0.999 to 1.003 | 0.997 to 1.003 | 0.995 to 1.001 | 1.080 to 1.086 | 1.068 to 1.073 | in |
| lz4 small blocks | 1.046 to 1.047 | 0.997 to 0.999 | 0.989 to 1.030 | 0.990 to 0.995 | 0.985 to 1.021 | 0.989 to 1.023 | in |
| oniguruma | 1.049 to 1.051 | 0.999 to 1.000 | 1.006 to 1.009 | 0.987 to 0.989 | 0.942 to 0.949 | 0.958 to 0.960 | faster |
| zlib | 1.049 to 1.049 | 0.998 to 0.999 | 0.996 to 0.997 | 0.998 to 0.999 | 0.992 to 0.994 | 1.039 to 1.041 | in |
| bzip2 | 1.049 to 1.051 | 0.998 to 1.001 | 0.996 to 0.999 | 0.997 to 1.002 | 0.988 to 0.990 | 0.994 to 0.997 | in |

**Linux Arm, run 3 (job 152075881153), Neoverse-N2, six libraries.** Log `S/r17/C/ci/r3-linux-arm.log`; each row is `grep '\[xbench <row> ' <log>` (5 lines).

| row | control | lib2 | lib-link2 | obj-index | obj-zig | obj-zig-cpu | verdict |
|---|---|---|---|---|---|---|---|
| zstd | 1.044 to 1.049 | 0.995 to 1.002 | 0.999 to 1.004 | 0.996 to 1.004 | 0.989 to 0.992 | 0.935 to 0.942 | in |
| soxr | 1.047 to 1.049 | 0.999 to 1.002 | 0.999 to 1.001 | 0.998 to 1.000 | 1.132 to 1.135 | 1.152 to 1.156 | in |
| libdeflate checksums | 1.048 to 1.051 | 1.000 to 1.002 | 0.998 to 1.003 | 0.998 to 1.001 | 0.989 to 0.994 | 0.989 to 0.998 | in |
| libdeflate | 1.047 to 1.048 | 1.000 to 1.004 | 1.013 to 1.014 | 1.002 to 1.006 | 1.079 to 1.082 | 1.068 to 1.072 | in |
| lz4 small blocks | 1.046 to 1.048 | 0.998 to 0.999 | 0.977 to 1.011 | 0.986 to 0.987 | 0.986 to 1.018 | 0.983 to 1.016 | faster |
| oniguruma | 1.047 to 1.051 | 0.995 to 1.000 | 0.996 to 1.005 | 0.975 to 0.981 | 0.937 to 0.948 | 0.943 to 0.948 | faster |
| zlib | 1.048 to 1.048 | 0.998 to 0.998 | 1.001 to 1.004 | 1.001 to 1.002 | 0.992 to 0.992 | 1.045 to 1.047 | in |

**Windows x64, run 3 (job 152075881327, part b), AMD EPYC 9V74, cl.exe 14.52.37025, node of four libraries.** Log `S/r17/C/ci/r3-win-b.log`; each row is `grep '\[xbench <row> ' <log>` (5 lines).

| row | control | lib2 | lib-link2 | obj-index-4 | obj-zig-4 | obj-zig-cpu-4 | verdict |
|---|---|---|---|---|---|---|---|
| zstd | 1.046 to 1.065 | 0.998 to 1.017 | 1.016 to 1.025 | 1.000 to 1.005 | 1.110 to 1.119 | 1.011 to 1.028 | control fails |
| soxr | 0.970 to 1.103 | 0.938 to 1.045 | 0.898 to 1.078 | 0.917 to 0.969 | 0.802 to 0.938 | 0.714 to 0.832 | control fails |
| libdeflate checksums | 1.046 to 1.048 | 0.995 to 1.001 | 0.996 to 1.005 | 0.998 to 1.003 | 0.610 to 0.612 | 0.609 to 0.611 | in |
| libdeflate | 1.033 to 1.047 | 0.984 to 1.000 | 0.948 to 0.962 | 0.985 to 1.001 | 0.927 to 0.935 | 0.982 to 0.992 | control fails |
| lz4 small blocks | 1.047 to 1.049 | 0.998 to 1.002 | 1.006 to 1.011 | 1.004 to 1.008 | 0.970 to 0.975 | 0.970 to 0.975 | in |
| oniguruma | 1.047 to 1.050 | 0.994 to 0.999 | 1.039 to 1.044 | none | none | none | no row |
| zlib | 1.049 to 1.051 | 1.000 to 1.001 | 1.007 to 1.010 | none | none | none | no row |

**The same job, the ratio of minimums in place of the ratio of medians.** Log `S/r17/C/ci/r3-win-b.log`; each row is `grep '\[xbench <row> ' <log>` (5 lines).

| row | control | lib2 | lib-link2 | obj-index-4 | obj-zig-4 | obj-zig-cpu-4 | verdict |
|---|---|---|---|---|---|---|---|
| zstd | 1.046 to 1.050 | 0.996 to 1.008 | 1.017 to 1.024 | 1.002 to 1.007 | 1.110 to 1.122 | 1.011 to 1.024 | in |
| soxr | 1.046 to 1.068 | 0.996 to 1.021 | 0.966 to 0.994 | 0.976 to 0.991 | 0.820 to 0.859 | 0.742 to 0.794 | control fails |
| libdeflate checksums | 1.045 to 1.051 | 0.995 to 1.000 | 0.995 to 1.003 | 0.997 to 1.002 | 0.609 to 0.612 | 0.607 to 0.611 | in |
| libdeflate | 1.045 to 1.049 | 0.996 to 1.000 | 0.944 to 0.957 | 0.997 to 1.001 | 0.933 to 0.938 | 0.993 to 0.994 | in |
| lz4 small blocks | 1.044 to 1.048 | 0.997 to 1.001 | 1.004 to 1.011 | 1.005 to 1.005 | 0.970 to 0.976 | 0.969 to 0.975 | in |
| oniguruma | 1.047 to 1.050 | 0.997 to 1.001 | 1.034 to 1.042 | none | none | none | no row |
| zlib | 1.048 to 1.051 | 0.998 to 1.002 | 1.008 to 1.009 | none | none | none | no row |

**Windows x64, run 4 (job 152091509879, part b), AMD EPYC 7763, the final patch.** Log `S/r17/C/ci/r4-win-b.log`; each row is `grep '\[xbench <row> ' <log>` (5 lines).

| row | control | lib2 | lib-link2 | obj-index-4 | obj-zig-4 | obj-zig-cpu-4 | verdict |
|---|---|---|---|---|---|---|---|
| zstd | 1.043 to 1.052 | 0.994 to 1.002 | 1.000 to 1.011 | 0.994 to 1.002 | 1.085 to 1.095 | 1.033 to 1.042 | in |
| soxr | 0.958 to 1.114 | 0.926 to 1.098 | 0.881 to 0.972 | 0.864 to 1.037 | 0.866 to 1.012 | 0.800 to 0.972 | control fails |
| libdeflate checksums | 1.042 to 1.050 | 0.993 to 1.001 | 0.994 to 1.003 | 0.991 to 1.000 | 0.604 to 0.610 | 0.603 to 0.612 | in |
| libdeflate | 1.047 to 1.058 | 0.996 to 1.005 | 0.999 to 1.005 | 1.014 to 1.021 | 0.987 to 0.994 | 1.049 to 1.071 | OUT |
| lz4 small blocks | 1.047 to 1.053 | 0.999 to 1.010 | 1.000 to 1.010 | 0.995 to 1.005 | 0.950 to 0.958 | 0.960 to 0.964 | in |
| oniguruma | 1.044 to 1.051 | 1.014 to 1.028 | 1.040 to 1.066 | none | none | none | no row |
| zlib | 1.050 to 1.055 | 0.997 to 1.003 | 1.004 to 1.014 | none | none | none | no row |
| bzip2 | 1.042 to 1.079 | 1.001 to 1.010 | 0.996 to 1.013 | none | none | none | no row |

**Windows x64, run 4 (job 152091509793, part a), AMD EPYC 9V45: every control fails.** Log `S/r17/C/ci/r4-win-a.log`; each row is `grep '\[xbench <row> ' <log>` (5 lines).

| row | control | lib2 | lib-link2 | obj-index-4 | obj-zig-4 | obj-zig-cpu-4 | verdict |
|---|---|---|---|---|---|---|---|
| zstd | 1.036 to 1.061 | 0.996 to 1.000 | 0.993 to 1.002 | 0.995 to 1.006 | 1.162 to 1.176 | 1.009 to 1.032 | control fails |
| soxr | 1.036 to 1.112 | 0.944 to 1.059 | 0.937 to 1.156 | 0.975 to 1.090 | 0.791 to 0.853 | 1.000 to 1.216 | control fails |
| libdeflate checksums | 1.033 to 1.056 | 0.988 to 1.006 | 0.991 to 1.009 | 0.990 to 1.005 | 0.982 to 1.013 | 0.981 to 1.003 | control fails |
| libdeflate | 1.035 to 1.054 | 0.990 to 1.014 | 0.976 to 1.000 | 0.991 to 1.044 | 0.977 to 0.988 | 1.013 to 1.048 | control fails |
| lz4 small blocks | 1.038 to 1.058 | 0.991 to 1.009 | 1.012 to 1.029 | 0.995 to 1.012 | 0.945 to 0.967 | 0.951 to 0.975 | control fails |
| oniguruma | 1.041 to 1.052 | 0.998 to 1.006 | 1.002 to 1.015 | none | none | none | no row |
| zlib | 1.042 to 1.054 | 0.985 to 1.006 | 0.986 to 1.015 | none | none | none | no row |
| bzip2 | 1.037 to 1.062 | 0.981 to 0.999 | 0.991 to 1.005 | none | none | none | no row |

**Windows Arm, run 3 (job 152075881220), Cobalt 200, cl.exe 14.52.37025, node of four libraries.** Log `S/r17/C/ci/r3-win-arm.log`; each row is `grep '\[xbench <row> ' <log>` (5 lines).

| row | control | lib2 | lib-link2 | obj-index-4 | obj-zig-4 | obj-zig-cpu-4 | verdict |
|---|---|---|---|---|---|---|---|
| zstd | 1.033 to 1.052 | 0.995 to 1.009 | 1.005 to 1.023 | 0.992 to 1.012 | 0.997 to 1.014 | 1.003 to 1.011 | control fails |
| soxr | 1.032 to 1.059 | 0.980 to 0.996 | 0.987 to 1.006 | 0.994 to 1.017 | 0.809 to 0.831 | 0.802 to 0.826 | control fails |
| libdeflate checksums | 1.048 to 1.050 | 1.000 to 1.001 | 1.000 to 1.002 | 1.000 to 1.001 | 1.247 to 1.249 | 1.248 to 1.249 | in |
| libdeflate | 1.049 to 1.050 | 0.999 to 1.003 | 1.003 to 1.006 | 0.999 to 1.002 | 0.980 to 0.983 | 0.979 to 0.981 | in |
| lz4 small blocks | 1.042 to 1.050 | 0.998 to 1.002 | 1.009 to 1.013 | 0.997 to 1.000 | 0.974 to 0.978 | 0.973 to 0.978 | in |
| oniguruma | 1.048 to 1.054 | 1.002 to 1.009 | 1.049 to 1.062 | none | none | none | no row |
| zlib | 1.048 to 1.051 | 0.999 to 1.002 | 0.995 to 0.997 | none | none | none | no row |

**Windows Arm, run 4 (job 152091509939), Cobalt 100, the final patch.** Log `S/r17/C/ci/r4-win-arm.log`; each row is `grep '\[xbench <row> ' <log>` (5 lines).

| row | control | lib2 | lib-link2 | obj-index-4 | obj-zig-4 | obj-zig-cpu-4 | verdict |
|---|---|---|---|---|---|---|---|
| zstd | 1.040 to 1.064 | 0.999 to 1.010 | 1.005 to 1.014 | 0.992 to 1.009 | 0.988 to 1.002 | 0.992 to 1.005 | control fails |
| soxr | 1.044 to 1.072 | 0.997 to 1.022 | 0.981 to 1.021 | 1.004 to 1.022 | 0.848 to 0.878 | 0.854 to 0.872 | control fails |
| libdeflate checksums | 1.018 to 1.084 | 0.960 to 1.018 | 0.984 to 1.017 | 0.969 to 1.005 | 0.965 to 1.015 | 0.965 to 1.010 | control fails |
| libdeflate | 1.046 to 1.053 | 0.997 to 1.002 | 0.996 to 1.003 | 0.985 to 1.002 | 1.028 to 1.034 | 1.025 to 1.033 | faster |
| lz4 small blocks | 1.047 to 1.049 | 0.997 to 1.000 | 1.020 to 1.026 | 0.991 to 0.994 | 0.980 to 0.985 | 0.980 to 0.985 | in |
| oniguruma | 1.049 to 1.051 | 0.997 to 1.001 | 1.040 to 1.047 | none | none | none | no row |
| zlib | 1.048 to 1.059 | 0.998 to 1.010 | 1.001 to 1.008 | none | none | none | no row |
| bzip2 | 1.048 to 1.052 | 1.001 to 1.004 | 0.998 to 1.000 | none | none | none | no row |

**bzip2 on Windows, run 4, node of five libraries** (`obj-index-5`, `obj-zig-5`):

- x64 a, job 152091509793: `| bzip2 | 1.037 to 1.062 | 0.981 to 0.999 | 0.991 to 1.005 | 0.991 to 1.001 | 0.999 to 1.020 | control fails |`
- x64 b, job 152091509879: `| bzip2 | 1.042 to 1.079 | 1.001 to 1.010 | 0.996 to 1.013 | 1.003 to 1.015 | 1.022 to 1.041 | control fails |`
- Arm, job 152091509939: `| bzip2 | 1.048 to 1.052 | 1.001 to 1.004 | 0.998 to 1.000 | 1.001 to 1.006 | 1.003 to 1.012 | in |`

  (columns: control, lib2, lib-link2, obj-index-5, obj-zig-5, verdict)

**macOS Arm, run 2 (49403835979, job 152060558133), Apple M1 (Virtual), Apple clang 21.0.0, six libraries, 21 rounds.** Log `S/r17/C/ci/r2-mac-arm-a.log`; each row is `grep '\[xbench <row> ' <log>` (5 lines).

| row | control | lib2 | lib-link2 | obj-index | obj-zig | verdict |
|---|---|---|---|---|---|---|
| zstd | 1.025 to 1.053 | 0.979 to 1.047 | 0.987 to 1.012 | 0.979 to 1.003 | 0.986 to 1.022 | control fails |
| soxr | 1.037 to 1.078 | 0.965 to 1.023 | 0.955 to 1.051 | 0.981 to 1.005 | 0.949 to 0.986 | control fails |
| libdeflate checksums | 1.033 to 1.074 | 0.981 to 1.041 | 0.984 to 1.027 | 0.958 to 1.022 | 0.952 to 1.006 | control fails |
| libdeflate | 1.041 to 1.054 | 0.996 to 1.017 | 1.017 to 1.038 | 0.993 to 1.006 | 0.966 to 0.985 | A/A fails |
| lz4 small blocks | 1.040 to 1.056 | 0.993 to 1.012 | 0.959 to 1.005 | 0.975 to 1.008 | 0.982 to 0.998 | A/A fails |
| oniguruma | 1.047 to 1.058 | 0.999 to 1.007 | 1.005 to 1.013 | 1.002 to 1.022 | 0.981 to 0.996 | OUT |
| zlib | 1.047 to 1.054 | 0.995 to 1.000 | 0.997 to 1.002 | 0.997 to 0.999 | 1.000 to 1.005 | in |


## "Can we configure zig to be faster?"

No setting that I measured removes the slow rows, and the one that helps a row harms another.
Measured on the hosted runners, 5 of 5, ratio to the library of the system's compiler, the
control and the A/A row inside the rule (tables in "Rows"):

- zig as it is: Linux x64 soxr 1.117 to 1.121 and libdeflate 1.239 to 1.245 (AMD EPYC 7763, run
  4), soxr 1.134 to 1.140 and libdeflate 1.287 to 1.291 (Xeon 6975P-C, run 3); Linux Arm soxr
  1.131 to 1.137 and libdeflate 1.080 to 1.086 (run 4); Windows x64 zstd 1.085 to 1.095 (run 4
  job b; 1.110 to 1.122 by minimums in run 3 job b); Windows Arm libdeflate's checksums 1.247
  to 1.249 (run 3, Cobalt 200).
- zig with `-mcpu=native` (the processor of the machine in place of the baseline of the
  target): Linux x64 soxr 1.011 to 1.016 (run 4) and 1.022 to 1.028 (run 3): better, and still
  outside 1 %. libdeflate 1.219 to 1.228 (run 4) and 1.307 to 1.313 (run 3): no gain. Linux Arm
  soxr 1.149 to 1.156: worse than 1.131 to 1.137. Linux Arm zlib 1.039 to 1.041 where zig as it
  is reads 0.992 to 0.994: a new slow row. Windows Arm checksums 1.248 to 1.249: no change.
  Windows x64 zstd 1.033 to 1.042 (run 4 job b): better, still outside.
- The setting also changes what the objects are: they run on that processor kind only, and the
  answers change (soxr test 1 on Linux x64: 0.001010349 in place of 0.0010142028, job
  152075881122). The base was not given the same setting, so the gain on soxr is in part the
  gain that gcc would also take.
- Local screening on one shared machine (Linux x64, not evidence for the rule;
  `S/r17/C/zigvar1.log`): soxr with `-O2` 1.144 to 1.148, with `-funroll-loops` 1.143 to 1.154,
  with `-mcpu=x86_64_v3` 1.009 to 1.025; libdeflate 1.27 to 1.33 with every variant.

zig is also the faster compiler on some rows (Windows x64 checksums 0.604 to 0.610, soxr on
Windows 0.80 to 0.89 in noisy rows, oniguruma on Linux 0.92 to 0.95). So the answer to the
owner's question is no: a flag moves single rows in both directions and does not give "never
slower than the system's compiler". Only that compiler's own objects do, which is the index.

## Findings about the loader and the runtime (each changes a file of another owner)

The patch changes files that I did not create, and three shared rules. Each is a decision for
the lead; I did not commit under `.github/sac-probe/**`.

1. **`objload/src/plan.rs`: a direct call of an absent weak hook** (`Value::Null`). gcc objects
   of zstd call a weak function that no object defines; the loader refused. Test
   `a_direct_call_of_an_absent_hook_links`.
2. **`objload/src/macho.rs`: a difference whose minuend has no symbol.** Apple clang 17 on
   x86_64 makes tables of distances for a `switch` (`l_switch.table.*.rel`: `.long L_.str -
   table`). The minuend is a string literal with no symbol: `X86_64_RELOC_UNSIGNED` with no
   extern bit after a `SUBTRACTOR`. The loader refused: "REFUSED: a difference whose minuend is
   a section" (run 49399167548 job 152043904303 and run 49403835979 job 152060557854, x5 each).
   zig's newer clang gives the strings symbols, so zig objects loaded there. Fix: one match arm
   that reads the field as the address of the minuend. Fixture object
   `objload/tests/directives/reltable-macho-x64.o.hex` and test
   `a_difference_whose_minuend_has_no_symbol`: with the old arm 5 of 5 runs FAILED with that
   message, with the fix 5 of 5 pass (local). On the Intel runner: NOT verified. The job with the
   fix (run 49412561542, job 152091509852) was in progress at the pause.
3. **`objload/src/directives.rs`: three directive forms of `cl.exe` objects are accepted**:
   `/alternatename:` (already), `/EXPORT:name` (oniguruma marks its API; a node has no export
   table, so the word asks for nothing), and exactly `/DEFAULTLIB:"uuid.lib"` (Arm64 `cl.exe`
   adds it; `uuid.lib` holds only GUID data). Test `a_drectve_of_words_that_ask_for_nothing`.
   This widens the directive gate: a shared rule.
4. **`objload/src/caps.rs`: names with a class.** Windows, pure: `__security_cookie`,
   `__security_check_cookie`, `__GSHandlerCheck`, `__report_rangecheckfailure`,
   `__isa_available`, `__security_push_cookie`, `__security_pop_cookie`,
   `IsProcessorFeaturePresent`, `qsort_s`. Linux: `__read_chk` as `read` (libdeflate reads
   `/proc/self/auxv` on AArch64, so that node asks `files`). `win/rt/src/os/windows.rs` lends
   the seven cookie and `__isa_available` names. This widens the capability table: a shared
   rule.
5. **The loader does not relax GOT loads**, and the place of a C function differs from its
   place in a library. Instruction counts of the C functions are equal in both forms
   (callgrind, local, one run). See "Why two rows are outside on Linux".

## A defect of the node path on Windows that the patch does NOT fix

On Windows a node with zlib or oniguruma objects is refused, from `cl.exe` and from zig:

- "[obj-index: grant environment,time,stdio, test 0] x5 exit=0 :: REFUSED: the node asks for
  system (_lseeki64, _vsnprintf_s, _wopen, and 8 more) and the grant holds
  `environment,time,stdio`. why system: gzoffset -> `_lseeki64`" (run 49408164795, jobs
  152075881074, 152075881327, 152075881220).
- zig objects: "REFUSED: the node asks for system (_lseeki64, _wopen, close, and 5 more) ... why
  system: gzrewind -> `_lseeki64`".
- All names, from the new command `objhost asks` (job 152075881074): `close`, `_wopen`, `open`,
  `wcstombs`, `_lseeki64`, `strerror`, `read`, `write` (zlib's gz file functions);
  `_vsnprintf_s`, `sprintf_s`, `strcat_s` (oniguruma's message functions).

Cause (my reading of `reach::entry` and of the logs, not a fixture): a COFF object has no
hidden visibility, so every global C function of an object is an entry of the node, and its
names count although no Rust code reaches it. On Linux and macOS libz-sys passes
`-fvisibility=hidden` and the same functions are dropped. Today's linker drops them on Windows
also. The names are honest file functions, so a wider capability table is the wrong fix. The
entry rule is the lead's (round 7, task H); I did not change it. What it costs today: the two
most common C libraries of the survey set do not load in a node on Windows without the `system`
grant, with any compiler.

In the probe, the Windows rows therefore come from nodes with fewer libraries (`more2`: zstd,
soxr, libdeflate, lz4; `more3`: with bzip2), built from the same index.

## Why two rows are outside on Linux (hypothesis, with supporting evidence)

On Linux x64 with the Xeon 6975P-C the rows of libdeflate (1.018 to 1.022) and oniguruma (1.023
to 1.024) are outside 1 %, and lz4 is faster (0.984 to 0.987), in runs 1, 2 and 3 alike. In run
4 the runner was an AMD EPYC 7763 and the bundle had one library more: oniguruma reads 0.962 to
0.969, zstd 0.977 to 0.981, and libdeflate (1.007 to 1.012) and zlib (1.007 to 1.013) are
outside. The objects are the same bytes as the library's in every run. `lib-link2`, the same
library with the same C bytes at other places, moves rows by as much: oniguruma 1.033 to 1.035
and zlib 1.018 to 1.021 (run 3), the checksums 0.969 to 0.972 and lz4 0.960 to 1.041 (run 4)
on Linux x64; oniguruma 1.040 to 1.066 and libdeflate 0.948 to 0.962 on Windows x64. So a
difference of this size, with either sign, is inside what the place of the same code does on
these machines. It is not the compiler. That the place is the cause of the obj-index rows is a
hypothesis: I have no fixture that moves the objects to the library's places and reads 1.00.
One known difference of the loader's form: it does not relax GOT loads (112 to 121 pointer
slots in the Linux x64 node).

## Events on the shared machine and in CI

- **`/dev/null` was a regular file** on the shared machine between about 21:40Z and 22:34Z
  (birth of the file 22:06:06Z, 4 ms after the log of my survey's libssh2-sys record build,
  which runs the vendored OpenSSL build as root). I found it when a cargo build read text from
  it. I restored the device with `mknod -m 666 /dev/null.r17c c 1 3` and one rename. This is a
  change outside my paths. I did not find the component that removes it: plain gcc (9 command
  forms), `goofi-cc` in record and hit mode under `strace`, and the whole libssh2-sys record
  build again under `strace` (35652 lines, no unlink or rename of `/dev/null`) left the device
  in place. Other agents' results in that window may have read a regular file as `/dev/null`.
- **A denied command.** A safety check refused `rm -rf` with shell variables as targets. I did
  not remove those paths another way; I used new directory names.
- **The browser gate of `ci.yml` failed on two of my pushes**, with a different test each time:
  eb4c41c, job 152060757547, `tests/machine.spec.ts:667`, "1 failed, 78 passed"; 5f8f64d, job
  152075900605, `tests/viewer.spec.ts:41`, "1 failed, 78 passed". It passed on de4899f (job
  152043909740). Between de4899f and 5f8f64d no file changed that the browser job builds or
  runs (`git diff --stat`: `.github/cspeed-probe/**`, `.github/sac-probe/update/**`,
  `.github/workflows/doors-probe.yml`, `roadmap/distribution.md`). I did not find the cause. It
  is a defect that is open; I do not call it a flake.
- The macOS gate of `ci.yml` was cancelled or queued for each of my pushes (the concurrency
  group cancels it when another agent pushes): not read.
- I installed nothing. cargo downloaded `cc` 1.2.40, `shlex` 1.3.0 and `bzip2-sys` 0.1.13 into
  my scratch registry copies.
- Memory: the store was empty; nothing from memory is in this report.

## State at the pause (2026-12-14, 23:05Z)

The owner asked for a pause. I started no run and no experiment after the message. The checkout
is clean and pushed (HEAD 236471b = origin). My processes are stopped by pid (two waiting loops,
4391 and 4533). `/dev/shm/r17-c` is removed. `/dev/null` is a character device (checked last
at 23:05Z).

**Runs in progress at the pause, and what to read in them.**

| Run | Job | State at 23:05Z | What to read |
|---|---|---|---|
| 4 (49412561542) | Intel Mac 152091509852 | in progress since 22:53:28Z | The Mach-O fix on the runner: `grep 'obj-index: grant'` must read "x5 exit=0 :: LOADED" where runs 1 to 3 read "REFUSED: a difference whose minuend is a section". Then `ccompare` (BITS) and the rows. |
| 4 | macOS Arm 152091509805 (b), 152091509935 (a) | queued since 22:48:07Z | Rows with bzip2; these runners failed the control rule in runs 1 to 3. |
| 3 (49408164795) | macOS Arm b 152075881095 | in progress since 22:57:44Z | Rows only (the patch of run 3). |
| 5 (49415219128, commit 236471b) | Windows x64 a 152100867306, b 152100867455, Arm 152100866981 | in progress since 23:03Z | The one change of run 5: on Windows the rows of zstd (`4,60`), soxr (`5,160`) and the checksums (`9,60`) do 3, 8 and 3 times the work, and every row has 21 rounds. Read whether the control now reads 1.04 to 1.06 and where `obj-index-4` and `obj-index-5` (bzip2) are. Also the first check that the changed `probe.ps1` parses (no PowerShell parser on this machine). |
| 5 | Linux x64 152100867375, Linux Arm 152100867320 | in progress | A repeat of run 4 (no change for Linux). |
| 5 | macOS 152100867337 (b), 152100867400 (a), Intel 152100867361 | queued or in progress | As run 4. Two-hour limit for run 5: 01:03Z. |
| `ci.yml` 49415218966 (236471b) | rust 152100873932, browser 152100873131, Windows 152100873739, macOS 152100873948 | in progress or queued | The gates of my last push. The browser gate failed on my pushes eb4c41c and 5f8f64d (see "Events"). `ci.yml` for f9b1dba (49412561540) was "pending" when I last read it. |

**The exact next step for the agent that continues.**

1. Fetch the logs: `gh api repos/kairoshive/goofi/actions/jobs/<job>/logs > S/r17/C/ci/r5-<name>.log`.
2. Tables: `python3 S/r17/C/src/table.py [--min] <log> control lib2 lib-link2 obj-index-4
   obj-zig-4 obj-zig-cpu-4` for Windows (`obj-index-5 obj-zig-5` for the bzip2 row; `obj-index
   obj-zig obj-zig-cpu` for Linux and macOS). `S/r17/C/src/rng.py <log>` gives every form.
3. Put the Windows tables of run 5 and the Intel Mac lines of run 4 into "Rows" and into the
   State table of this report, and change the "NOT verified" lines below that they answer.
4. The work tree of the patch is gone with `/dev/shm`. To make it again: `git archive HEAD
   .github/sac-probe/objnode | tar -x -C <dir>`, then `git apply S/r17/C/objnode.patch` in
   `<dir>/.github/sac-probe/objnode`. The check: `bash S/lead-r8/check-merged.sh <tree> <target
   dir>`. `cfront.rs` in the patch is the source of truth (`S/r17/C/src/gen_cfront.py` wrote it).
   The fixture source of the Mach-O test is `S/r17/C/src/extra/reltable-d.s`.
5. Not started, in order of value: (i) the names of the COFF members whose code differs from
   plain `cl.exe` (a line in `members.py`), to find the cause; (ii) a fixture for the place
   hypothesis; (iii) the `cc` crate version hazard five times each way and a pin; (iv) the
   survey on Windows and macOS.

**The patch for the policy script.** `deps/objindex-fragment.ps1` (133 lines) with three hooks
in `win/sac-fragment.ps1` is complete as text and was NEVER run: no policy run and no PowerShell
parser here. It records the bundle with default features (zstd and soxr) with `cl.exe`, builds
from the index on a PATH of Windows alone, loads the node five times, and has BROKEN lines (a
grant without `environment`, one define more) and the mixed node (soxr from the signed zig).
Its expected lines are labelled INFERENCE. The expected name counts in the comments of
`deps/objbind-fragment.ps1` and `mac/mac-fragment.sh` are NOT updated for the names that the
patch adds to the capability table. The patch (`S/r17/C/objnode.patch` = the file in
`.github/cspeed-probe/`, compared with `cmp`) is the one that runs 4 and 5 measure.

## Open points

1. Rows outside 1 % on Linux x64 with objects of the same bytes (libdeflate, oniguruma, zlib).
   The place hypothesis has no fixture.
2. Windows: zstd counted in one job, soxr in none (the control fails). Run 5 is the attempt.
3. Windows: no row for oniguruma and zlib; the node is refused by the entry rule of COFF
   objects. The fix belongs to the lead's rule.
4. Windows: some index objects differ in code from plain `cl.exe` objects; the cause is not
   shown.
5. The `cc` crate version in a user's lock file decides every hit.
6. macOS: no row counts by the rule on the hosted Macs, and the Intel Mac never loaded the
   node before the fix.
7. The decision for (b) is the owner's.
8. The three shared rules that the patch changes (directive gate, capability table, Mach-O
   relocation reader) are the lead's to accept.

## What I did not verify

- The Mach-O fix on the Intel Mac runner (job 152091509852 not ended). Local fixture only.
- Run 5, all jobs. `probe.ps1` of commit 236471b has never run.
- Any row on the Intel Mac for index objects; bits on the Intel Mac.
- macOS rows to the rule (control or A/A fail in every job that I read except single rows).
- The policy fragment (never run) and (d) under the policy.
- The survey on any system but Linux x64; it is one run.
- The `cc` version hazard: one run each way, local.
- The cause of the COFF code differences; the cause of the Linux rows outside 1 %.
- Signing and update of the index: design only.
- callgrind instruction counts: local, one run, Linux x64.
- The macOS gate of `ci.yml` for every push of mine; `ci.yml` for f9b1dba and 236471b.

## What is proven, what is an agent's reading, what is not measured

| Statement | Class | Evidence |
|---|---|---|
| The index answers every compile call of the seven libraries with no compiler on the machine | proven on Linux x64, Linux Arm, Windows x64, Windows Arm (seven libraries, run 4); macOS Arm and Intel Mac (six libraries, run 2) | "goofi-cc calls: 9 ar, 152 hit" (job 152091509884); "C compilers, linkers and archivers among them: 0" (job 152075881074) |
| The key misses on one changed define, header byte, source byte, new header, flag variable, response-file byte | proven, x5 each, six systems | "[key: BROKEN ...] x5 exit=1" (jobs of run 3 and 4) |
| Index objects are the system compiler's objects in every byte on Linux and macOS | proven | "N of N members are the same bytes" for 7 archives (jobs 152091509884, 152091509410); 6 archives on macOS (run 2) |
| The node of index objects answers in the same bits as the system-compiler library | proven on Linux x64 and Arm, Windows x64 and Arm, macOS Arm | "ccompare ... BITS" x5 |
| Index objects are never slower than the system compiler's library | NOT proven: 2 of 8 rows are outside 1 % on Linux x64 (by 0.7 to 2.4 %), and they are other rows on another CPU kind | tables in "Rows" |
| The rows outside 1 % come from the place of the code and not from the code | reading, with support: the same bytes; `lib-link2` reads 0.95 to 1.07 on such rows; the sign of the oniguruma row differs between two CPU kinds | no fixture |
| zig has no setting that removes its slow rows | proven for `-mcpu=native` on Linux x64 and Arm (5 of 5, two runs); other flags: local screening only | "obj-zig-cpu" rows |
| cl.exe objects and zig objects load and run in one node | proven on Windows x64 and Arm with no policy | "obj-mixed-4 ... x5 exit=0 :: LOADED" |
| The same under the enforced policy; a hit under the policy | not measured | fragment not run |
| A zlib or oniguruma node on Windows is refused for names of functions that no code reaches | the refusal is proven (x5, three jobs, two runs); the cause (entry rule) is my reading | "REFUSED: the node asks for system" |
| The differing COFF members come from `/D_NO_CRT_STDIO_INLINE` | reading; one fact against it: lz4 and bz2 differ on x64 and not on Arm | no fixture |
| Apple clang 17 x86_64 relative tables are the cause of the Intel Mac refusal | local fixture 5 of 5 each way; on the runner not measured | `check7.log`, job 152091509852 pending |
| A user's lock file with another `cc` version misses every call | one run each way, local | 19 hit, 157 miss |
| 16 of 30 common `-sys` crates are served whole | one run, Linux x64, local | `survey2.log` |
| What removed `/dev/null` | not found | three traces left it in place |

## Proposed text for `roadmap/distribution.md`

The owner has not decided (b); the text below states the candidate as measured and keeps the
decision in "Open". Lines are at most 100 columns.

For "Open", in place of the last sentences of "The price of one C compiler" (from "Next, to
build and measure (round 17)"):

```
  Built and measured (round 17): an index of C objects from each system's own compiler. The
  release runs each build script's compile calls through the one front (`goofi-cc`) in a record
  mode with `cl.exe`, gcc or Apple clang, and keeps each answer under a key: the target, every
  argument with machine paths replaced by root names, the bytes of the source, of each header
  the compile read and of a response file, the defines, and the variables through which a
  compiler takes flags. On the user's PC the same front answers the call from the index; no
  compiler starts. Hosted runners, 5 of 5: seven C libraries (zstd, soxr, libdeflate, lz4,
  bzip2, oniguruma, zlib; 145 or 146 calls, 3.8 to 5.2 MB of index for one target, 1.3 to 1.7
  MB packed, 18 to 35 s to record) build from the index alone on Linux x64 and Arm and Windows
  x64 and Arm, and six of them on macOS Arm and the Intel Mac. A changed define, header byte,
  source byte, response-file byte, flag variable or a new header before a read one is a miss
  (fixture, each 5 of 5). On Linux and macOS every object is the system compiler's object in
  every byte, and the node answers in the same bits as the library on Linux, Windows and macOS
  Arm.
  Speed of index objects over the system compiler's library, a control of 5 % reads 1.04 to
  1.06: Linux Arm 0.99 to 1.00 on the eight rows; Linux x64 0.96 to 1.00 on six rows and 1.01
  on two (libdeflate, zlib) on one CPU kind, and 1.02 for libdeflate and oniguruma on another.
  The same library linked with its code at other places reads 0.95 to 1.07 on such rows, so
  the two rows are not the compiler; that the place is the cause is not shown by a fixture.
  Windows: the rows that count read 0.99 to 1.01 (zstd on x64 in one job, libdeflate and lz4 on
  both processors, bzip2 on Arm) and one x64 job reads 1.01 to 1.02 for libdeflate; soxr has no
  row that counts yet. macOS: not measured to the rule (the hosted Macs fail the control).
  zig with `-mcpu=native` does not remove its slow rows (Linux x64 soxr 1.01 to 1.03 and
  libdeflate 1.22 to 1.31; Linux Arm soxr 1.15 to 1.16), and it makes objects for one
  processor.
- **A compile call that the index does not hold** (a newer crate version, a rare crate, the
  user's own C file, a lock file with another `cc` crate version). Built and run on every
  system: refusal with a message that names the package and the file; the machine's own
  compiler when it has one; the bundled zig for the whole package from the next build (zig
  cannot take one call of a package: the build script passes the flags of the compiler family
  that answered its probes). Proposed order: index, then the machine's compiler when present,
  then refusal; zig only when the user asks for it for a named package. The owner decides.
```

For "Remaining":

```
- **C objects from the release's index** (round 17, a patch for the objnode tree; not merged).
  - The policy part is written and was never run: a hit, and `cl.exe` objects with zig objects
    in one node, under the enforced stand-in on Windows x64 and Arm.
  - On Windows a node with zlib or oniguruma is refused from any compiler: every global
    function of a COFF object is an entry, so the file functions of zlib that no code reaches
    ask `system`. The entry rule needs the set of names that Rust code reaches.
  - The patch reads three more directive words of `cl.exe` objects, gives a class to nine
    Windows names and one Linux name, and reads one more Mach-O relocation form (a table of
    distances to string literals, Apple clang 17 on x86_64; local fixture, the Intel runner
    not read). Each is a change of a shared rule to accept or refuse.
  - Rows outside 1 % with objects of the same bytes on Linux x64: show the cause with a
    fixture (the place of the code; the loader does not relax GOT loads).
  - Windows: some index objects differ in code from plain `cl.exe` objects (the front adds
    `/Zl` and `/D_NO_CRT_STDIO_INLINE`); the cause for each member is not shown. soxr and zstd
    rows need a run in which the control holds.
  - The key holds every argument, and the `cc` crate makes them: a lock file with another `cc`
    version misses every call (one local run). Pin `cc` for a wrapped build or record with each
    version.
  - The release side: a record job per target, the index in the signed manifest with a
    version, the list of packages to record. 16 of the 30 most used `-sys` crates are served
    whole on Linux x64 (one local run, 50.9 MB before packing); the others need perl, cmake,
    autotools or a system dev package at build time, which the index does not replace.
  - macOS rows need a quiet Mac.
```

For "Decisions", when the owner accepts the candidate, the sentence "The compiler is the
bundled zig (`zig cc`) on every OS, always" of "C code in a dependency" is no longer true and
is replaced by the first paragraph above. I did not write that replacement as a decision,
because it is not one yet.

