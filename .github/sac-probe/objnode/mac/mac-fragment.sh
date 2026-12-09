# The object-loader probe on macOS: a node as NATIVE code that is never a file macOS loads.
#
# goofi's own rustc compiles a node file to relocatable Mach-O objects (`--emit=obj`: no linker
# runs, no dylib is made), and the signed host links them in memory against ONE signed runtime
# dylib (std and the SDK as a Rust dylib). The code goes into `MAP_JIT` memory: written with
# `pthread_jit_write_protect_np(0)` on Apple silicon, then made executable for the thread again.
# The unwind data is each FDE of `__eh_frame`, given to `__register_frame` one at a time.
#
# Where the files go in the repository:
#     .github/sac-probe/objnode/objload/        the loader crate (ELF, COFF and Mach-O backends)
#     .github/sac-probe/objnode/win/            the workspace: sdk, rt, host (`objhost`), node/
#     .github/sac-probe/objnode/mac/            this fragment
#
# Use: at the end of mac.sh, after `five`, `say`, `entitlements`, `$here` and `$out` exist:
#     source "$here/objnode/mac/mac-fragment.sh"
#
# How to read the output. Each line is `[label] xN :: <one answer> exit=N`; the answer has no
# address in it, so five equal runs are one line with x5.
#   EXPECTED on a Mac that applies the hardened runtime:
#     [objnode linker: ...]        x5 :: linked N object(s): ... :: version 7; a[...] -> [...];
#                                  a[1.0] -> Err("panic: boom at call 2"); ... :: unloaded exit=0
#     [objnode hardened: ...]      x5 :: FAILED: the link in memory: mmap(MAP_JIT) ... exit=1
#                                  (the BROKEN variant: no allow-jit entitlement)
#     [objnode jit: ...]           x5 :: linked ... :: unloaded exit=0
#     [objnode uem: ...]           x5 :: linked ... :: unloaded exit=0
#     [objnode forced*: ...]       the same as the variant without `forced`
#     ... the runtime library: ... different Team IDs   library validation refused the ad hoc
#                                  runtime dylib; the `jit-dlv` variant tells this apart. A release
#                                  signs host and runtime with one Developer ID, which passes.
#   On a runner with System Integrity Protection off the hardened runtime is not applied, and
#   every variant may answer like `linker`: then the `forced` lines are the ones to read.
#   Other answers name the step:
#     [objnode jit: BROKEN object of another build ...] x5 :: FAILED: the link in memory: the object
#                                  was compiled for the runtime build `probe_rt_tag_v0`; this runtime
#                                  is `probe_rt_tag_<32 hex>` exit=1
#     [objnode jit: grant none, the control that uses C] x5 :: REFUSED: the node asks for C (...) and
#                                  the grant holds `none` exit=0
#     [objnode jit: grant C, the control that uses C] x5 :: LOADED asks `C` grant `C`: call [0] -> [N]
#                                  exit=0 (files: the entries of the directory; network 1.0; processes
#                                  3.0; environment 1.0; threads 5050.0; time 1.0; stdio 1.0)
#     [objnode jit: grant all, the control that uses hooks|global|exit] x5 :: REFUSED: the node asks
#                                  for C, which no grant holds (...) exit=0
#     "FAILED: the link in memory: the node asks for unknown, which no grant holds (NAME) ..."  an
#                                  import no class of objload/src/caps.rs names: review, then add it
#     exit=134 after "a[1.0]"      a panic was not caught: the unwind registration did not work

objsrc="$here/objnode/win"
objdir="$out/objnode"
mkdir -p "$objdir"

say '==== objnode: a node as native objects, linked in MAP_JIT memory by the signed host ===='
CARGO_TARGET_DIR="$objdir/t" cargo build --release --manifest-path "$objsrc/Cargo.toml" >"$objdir/build.log" 2>&1
say "objnode: cargo build of host, sdk and runtime: exit=$?"
tail -3 "$objdir/build.log"
objrel="$objdir/t/release"
objrt="$objrel/libprobe_rt.dylib"
# The SDK rlib wherever this cargo keeps it: a newer cargo has no `release/deps` directory.
mkdir -p "$objdir/sdk"
find "$objdir/t" -name 'libprobe_sdk-*.rlib' -exec cp {} "$objdir/sdk/" \;
objsdk="$(ls "$objdir"/sdk/libprobe_sdk-*.rlib | head -1)"
say "objnode: the SDK rlib: ${objsdk:-NOT FOUND under $objdir/t}"
codesign --force --sign - "$objrt"
say "objnode: runtime dylib: $(codesign -dv "$objrt" 2>&1 | grep -E '^(Signature|TeamIdentifier)' | tr '\n' ' ')"

# ONE rustc call with no developer tools in reach: a wrapper to objects, one per codegen unit.
# `--emit-dwarf-unwind=always` gives most functions an FDE (Apple's default is compact unwind
# alone, which `__register_frame` cannot take); the loader counts the functions still without.
objsysroot="$(rustc --print sysroot)"
# The build tag: a wrapper names `probe_rt_tag_BUILD`, and the build step writes there the tag of
# the runtime (`objhost tag`) and makes the wrapper's relative `#[path]` absolute.
objtag="$("$objrel/objhost" tag "$objrt")"
say "objnode: the runtime's build tag: $objtag"
objtagged() { sed -e "s/probe_rt_tag_BUILD/$objtag/" -e "s|#\[path = \"\([^/]\)|#[path = \"$(cd "$(dirname "$1")" && pwd)/\1|" "$1" > "$2"; }
objbuild() {
    local wrapper="$1" name="$2" dir="$3"
    shift 3
    rm -rf "$dir"
    mkdir -p "$dir"
    if grep -q probe_rt_tag_BUILD "$wrapper"; then
        objtagged "$wrapper" "$dir.wrap.rs"
        wrapper="$dir.wrap.rs"
    fi
    env -i HOME="$HOME" PATH="$objsysroot/bin" DEVELOPER_DIR=/nonexistent SDKROOT=/nonexistent RUSTC_BOOTSTRAP=1 \
        "$objsysroot/bin/rustc" --edition 2021 --crate-name "$name" --crate-type cdylib --emit=obj \
        -C opt-level=3 -C codegen-units=16 -C panic=unwind -C debuginfo=0 -C llvm-args=--emit-dwarf-unwind=always "$@" \
        --extern "probe_sdk=$objsdk" -L "dependency=$objdir/sdk" --out-dir "$dir" "$wrapper" || return
    printf '%s object files, %s other files\n' "$(ls "$dir"/*.o | wc -l | tr -d ' ')" "$(ls "$dir" | grep -cv '\.o$')"
}

# The broken variant beside the objects: the same node as a dylib made on this machine.
objtagged "$objsrc/node/probe_wrap.rs" "$objdir/probe-dylib.wrap.rs"
rustc --edition 2021 --crate-name probe --crate-type cdylib -C opt-level=3 -C "link-arg=$objrt" -C "link-arg=-Wl,-rpath,$objrel" \
    --extern "probe_sdk=$objsdk" -L "dependency=$objdir/sdk" -o "$objdir/probe-node.dylib" "$objdir/probe-dylib.wrap.rs"
say "objnode: the node as a dylib: exit=$?"

five 'objnode: one rustc call, no linker: the probe node to objects' objbuild "$objsrc/node/probe_wrap.rs" probe "$objdir/probe"
five 'objnode: one rustc call: an object for another build of the runtime' objbuild "$objsrc/node/probestale_wrap.rs" probestale "$objdir/probestale"
five 'objnode: one rustc call: a node with its own thread_local' objbuild "$objsrc/node/probetls_wrap.rs" probetls "$objdir/probetls"
five 'objnode: one rustc call: own thread_local, emulated TLS' objbuild "$objsrc/node/probetls_wrap.rs" probetls "$objdir/probetls-emu" -Z tls-model=emulated
five 'objnode: one rustc call: a node with writable statics' objbuild "$objsrc/node/probestatic_wrap.rs" probestatic "$objdir/probestatic"

# name, then the entitlements; `options` names the code-signing flags. `linker` keeps the
# signature the linker made: no hardened runtime.
objvariant() {
    local name="$1"
    shift
    cp "$objrel/objhost" "$objdir/objhost-$name"
    if [ "$name" != linker ]; then
        entitlements "objnode-$name" "$@"
        codesign --force --sign - --options "${options:-runtime}" --entitlements "$out/objnode-$name.plist" "$objdir/objhost-$name" ||
            say "codesign refused the options ${options:-runtime}"
    fi
    say "---- objnode variant $name (${options:-runtime}): $* ----"
    codesign -dv "$objdir/objhost-$name" 2>&1 | grep -E 'flags|Signature'
}
objvariant linker
objvariant hardened
objvariant jit allow-jit
objvariant uem allow-unsigned-executable-memory
objvariant jit-dlv allow-jit disable-library-validation
options=runtime,enforcement,kill,hard objvariant forced
options=runtime,enforcement,kill,hard objvariant forced-jit allow-jit
options=runtime,enforcement,kill,hard objvariant forced-uem allow-unsigned-executable-memory

for name in linker hardened jit uem jit-dlv forced forced-jit forced-uem; do
    h="$objdir/objhost-$name"
    five "objnode $name: links the objects in MAP_JIT memory and calls the node" "$h" obj "$objrt" "$objdir/probe"
    five "objnode $name: BROKEN the node as a dylib built on this machine" "$h" dll "$objdir/probe-node.dylib" probe_version
done
h="$objdir/objhost-jit"
five 'objnode jit: BROKEN no unwind registration (a panic cannot be caught)' "$h" obj-no-unwind "$objrt" "$objdir/probe"
five 'objnode jit: BROKEN object of another build of the runtime (refused by its tag)' "$h" obj "$objrt" "$objdir/probestale"
five 'objnode jit: own thread_local, native TLS (r4/S: linked; before r4 a REFUSAL)' "$h" obj "$objrt" "$objdir/probetls"
five 'objnode jit: own thread_local, emulated TLS' "$h" obj "$objrt" "$objdir/probetls-emu"
# The capability gate (objload::caps): one control node for each class. Without its grant the
# node is refused before any memory is mapped; with it the node runs. No grant holds `hooks`,
# `global` or `exit`: those three are refused under `all` too.
for objuse in files:files network:network processes:processes environment:environment threads:threads,environment,stdio time:time stdio:stdio hooks:all global:all exit:all; do
    objclass="${objuse%%:*}"
    five "objnode: one rustc call: the control that uses $objclass" objbuild "$objsrc/node/uses_wrap.rs" uses "$objdir/uses-$objclass" --cfg "uses_$objclass"
    five "objnode jit: grant none, the control that uses $objclass" "$h" grant none "$objrt" "$objdir/uses-$objclass"
    five "objnode jit: grant ${objuse#*:}, the control that uses $objclass" "$h" grant "${objuse#*:}" "$objrt" "$objdir/uses-$objclass"
done
# ---- r4/S begin: a node's own thread_local in the native model; a panic through compact-only frames ----
# ProbeTlsNative has a const, a lazy and a destructor thread_local!; the host makes two instances,
# and an input of 1 runs `touch` on a new thread. Each `__thread_vars` descriptor gets the loader's
# thunk (dyld's fast path: the key's slot in the thread's TSD, then the offset) and a pthread key
# of the image's own; a thread's block is made at its first access. EXPECTED, the same in both
# models, x5 exit=0 (the line before it, ProbeTls in the native model, answers as the emulated one):
#   ... :: version 7; a[0.0, 0.5, 1.0, 2.0] -> [1001.0, 4.0]; a[1.0] -> [1001.0, 4.0, 7.0];
#   a[0.0, 0.5, 1.0, 2.0] -> [1002.0, 5.0]; a[2.0] -> [1002.0, 7.0]; a[3.0] -> [1002.0, 7.0];
#   a[3.0] -> [1002.0, 7.0]; b[0.0, 3.0] -> [1003.0, 6.0]; b[1.0] -> [1001.0, 4.0, 14.0] :: unloaded
# `[1001.0, 4.0, 7.0]`: the new thread starts at the initial values and its destructor ran at its
# exit (+7). exit=138 or 139 at `a[0.0, ...]`: the thunk or the descriptors are wrong.
objbuild_compact() {
    # objbuild without `--emit-dwarf-unwind=always`: Apple's default, compact unwind alone where it
    # says everything. The loader writes an FDE from each such encoding (arm64 frame and
    # frameless modes) and refuses an image with a function it cannot cover.
    local wrapper="$1" name="$2" dir="$3"
    shift 3
    rm -rf "$dir"
    mkdir -p "$dir"
    if grep -q probe_rt_tag_BUILD "$wrapper"; then
        objtagged "$wrapper" "$dir.wrap.rs"
        wrapper="$dir.wrap.rs"
    fi
    env -i HOME="$HOME" PATH="$objsysroot/bin" DEVELOPER_DIR=/nonexistent SDKROOT=/nonexistent RUSTC_BOOTSTRAP=1 \
        "$objsysroot/bin/rustc" --edition 2021 --crate-name "$name" --crate-type cdylib --emit=obj \
        -C opt-level=3 -C codegen-units=16 -C panic=unwind -C debuginfo=0 "$@" \
        --extern "probe_sdk=$objsdk" -L "dependency=$objdir/sdk" --out-dir "$dir" "$wrapper" || return
    printf '%s object files, %s other files\n' "$(ls "$dir"/*.o | wc -l | tr -d ' ')" "$(ls "$dir" | grep -cv '\.o$')"
}
five 'objnode: one rustc call: own thread_local, native model, three forms' objbuild "$objsrc/node/probetlsnative_wrap.rs" probetlsnative "$objdir/probetlsnative"
five 'objnode jit: own thread_local, native model: two instances, a new thread, destructors' "$h" obj "$objrt" "$objdir/probetlsnative"
five 'objnode: one rustc call: own thread_local, three forms, emulated TLS' objbuild "$objsrc/node/probetlsnative_wrap.rs" probetlsnative "$objdir/probetlsnative-emu" -Z tls-model=emulated
five 'objnode jit: own thread_local, emulated model: two instances, a new thread, destructors' "$h" obj "$objrt" "$objdir/probetlsnative-emu"
# ProbeCompact: `relay` keeps a frame record and saves nothing else, so on arm64 it has compact
# unwind (0x04000000) and no FDE; the panic in `boom` crosses it. The dry link (r4/S scheck) gives
# 1 synthetic FDE on arm64 and 0 on x86-64, whose compiler writes FDEs for all of this node.
# EXPECTED, x5 exit=0:
#   linked 5 object(s): ... :: version 7; a[0.0, 0.5, 1.0, 2.0] -> [1.0];
#   a[1.0] -> Err("panic: boom through a compact-only frame"); a[0.0, 0.5, 1.0, 2.0] -> [1.0];
#   a[2.0] -> Err(...); a[3.0] -> Err(...); a[3.0] -> Err(...); b[0.0, 3.0] -> [1.0];
#   b[1.0] -> Err("panic: boom through a compact-only frame") :: unloaded
# The BROKEN variant: no unwind registration, so the first panic ends the process (exit=134).
# "FAILED: ... N function(s) have no unwind information this loader can register": the refusal
# that replaces a silent abort (a mode with no DWARF form, a personality, or x86-64).
five 'objnode: one rustc call: a panic through compact-only frames (no --emit-dwarf-unwind)' objbuild_compact "$objsrc/node/probecompact_wrap.rs" probecompact "$objdir/probecompact"
five 'objnode jit: a panic through compact-only frames is caught' "$h" obj "$objrt" "$objdir/probecompact"
five 'objnode jit: BROKEN compact-only frames, no unwind registration' "$h" obj-no-unwind "$objrt" "$objdir/probecompact"
# ---- r4/S end ----
# ---- r5/Z begin: a node with ONE local pure-Rust dependency (an rlib, no linker) ----
# A bundle may name dependencies outside the runtime dylib. The bundled rustc compiles such a
# crate to an rlib (rustc writes the archive itself: no linker, no `ar`, no Mach-O image), the node
# is compiled against it, and the host reads the objects out of the rlib (objload::archive) and
# links them in MAP_JIT memory with the node's. `zdep` (objnode/deps/zdep) holds unsafe code,
# statics, a lock, a thread-local and panics of its own. EXPECTED, each x5:
#   [objdep: one rustc call: zdep to an rlib, <model>] x5 :: 1 rlib, 0 other files exit=0
#   [objdep jit: node objects + zdep rlib, <model>] x5 :: linked N object(s): ... :: version 7;
#       a[0.0, 0.5, 1.0, 2.0] -> [3.5, 4.0]; a[1.0] -> Err("panic: zdep: negative input -1");
#       a[0.0, 0.5, 1.0, 2.0] -> [3.5, 4.0]; a[2.0] -> [1.0]; a[3.0] -> [-1.0, 1.0, 2.0, 1.0, 1.0];
#       a[3.0] -> [3.0, 2.0, 3.0, 2.0, 2.0]; b[0.0, 3.0] -> [3.0, 4.0];
#       b[1.0] -> Err("panic: zdep: negative input -1") :: unloaded exit=0
#   [objdep jit: BROKEN the node objects without the rlib] x5 :: FAILED: the link in memory: the node
#       asks for unknown, which no grant holds (zdep::..., ...) exit=1
#   [objdep jit: BROKEN the rlib twice] x5 :: FAILED: the link in memory: the symbol `...` is
#       defined twice (objects N and M) exit=1
#   [objdep <variant>: BROKEN zdep and the node linked by ld into a dylib] x5: the same answer as
#       the line "BROKEN the node as a dylib built on this machine" of that variant above (refused
#       by library validation where the hardened runtime is applied; loaded where it is not).
objdepsrc="$here/objnode/deps"
objdeprlib() {
    local dir="$1"
    shift
    rm -rf "$dir"
    mkdir -p "$dir"
    env -i HOME="$HOME" PATH="$objsysroot/bin" DEVELOPER_DIR=/nonexistent SDKROOT=/nonexistent RUSTC_BOOTSTRAP=1 \
        "$objsysroot/bin/rustc" --edition 2021 --crate-name zdep --crate-type rlib --emit=link \
        -C opt-level=3 -C codegen-units=16 -C panic=unwind -C debuginfo=0 -C embed-bitcode=no -C extra-filename=-local \
        -C llvm-args=--emit-dwarf-unwind=always "$@" --out-dir "$dir" "$objdepsrc/zdep/src/lib.rs" || return
    printf '%s rlib, %s other files\n' "$(ls "$dir"/*.rlib | wc -l | tr -d ' ')" "$(ls "$dir" | grep -cv '\.rlib$')"
}
# The broken variant: zdep and a caller linked by the machine's linker into a dylib.
rustc --edition 2021 --crate-name zdep --crate-type rlib -C opt-level=3 -C extra-filename=-rel --out-dir "$objdir/zdep-rel" "$objdepsrc/zdep/src/lib.rs"
rustc --edition 2021 --crate-name victim_dep --crate-type cdylib -C opt-level=3 --extern "zdep=$objdir/zdep-rel/libzdep-rel.rlib" \
    -o "$objdir/dep-node.dylib" "$objdepsrc/local/victim_dep.rs"
say "objdep: zdep and a caller as a dylib: exit=$?"
for objtls in native emulated; do
    objtlsflag=()
    [ "$objtls" = emulated ] && objtlsflag=(-Z tls-model=emulated)
    r="$objdir/zdep-$objtls"
    d="$objdir/local-$objtls"
    five "objdep: one rustc call: zdep to an rlib, $objtls TLS" objdeprlib "$r" ${objtlsflag[@]+"${objtlsflag[@]}"}
    five "objdep: one rustc call: the node against the rlib, $objtls TLS" objbuild "$objdepsrc/local/local_wrap.rs" local "$d" \
        --extern "zdep=$r/libzdep-local.rlib" -L "dependency=$r" ${objtlsflag[@]+"${objtlsflag[@]}"}
    rm -rf "$d-norlib" "$d-twice"
    cp -R "$d" "$d-norlib"
    cp "$r/libzdep-local.rlib" "$d/"
    cp -R "$d" "$d-twice"
    cp "$r/libzdep-local.rlib" "$d-twice/libzdep-again.rlib"
    five "objdep jit: node objects + zdep rlib, $objtls TLS" "$h" obj "$objrt" "$d"
    five "objdep forced-jit: node objects + zdep rlib, $objtls TLS" "$objdir/objhost-forced-jit" obj "$objrt" "$d"
    five "objdep jit: BROKEN the node objects without the rlib, $objtls TLS" "$h" obj "$objrt" "$d-norlib"
    five "objdep jit: BROKEN the rlib twice, $objtls TLS" "$h" obj "$objrt" "$d-twice"
    five "objdep jit: grant none, the node with zdep, $objtls TLS" "$h" grant none "$objrt" "$d"
done
for name in linker jit forced-jit; do
    five "objdep $name: BROKEN zdep and the node linked by ld into a dylib" "$objdir/objhost-$name" dll "$objdir/dep-node.dylib" victim_answer
done
# ---- r5/Z end ----
# ---- r6/B begin: a bundle with dependencies, built by cargo with objhost as RUSTC_WRAPPER ----
# cargo drives the build; objhost (the `jit` variant: hardened runtime, allow-jit) is its
# RUSTC_WRAPPER (objnode/win/host/src/wrap.rs). Library crates become rlibs; a build script becomes
# objects, and at the path cargo runs, a hard link (else a copy) of objhost, which finds
# `goofi-script` in its own directory and runs the script's `main` in MAP_JIT memory; serde_derive
# is the prebuilt, signed dylib of proc-macros.lock; the node crate becomes objects and a list of its
# rlibs. The user's runs have no developer tools in reach (PATH = the toolchain's bin, no Xcode,
# DEVELOPER_DIR and SDKROOT point nowhere): a link would fail with "linker `cc` not found".
# EXPECTED, each x5:
#   [objbuild: wrapped cargo, the bundle] :: cargo exit=0; launchers: hard link 7; Mach-O programs and
#       libraries made: objhost by link 14, by copy 0, prebuilt proc macro 1, other 0 exit=0
#   [objbuild jit: the node of the bundle] :: linked N objects :: version 7;
#       a[0.0, 0.5, 1.0, 2.0] -> [7.0, 0.0, 4.0, 39.0, 1.0]; a[1.0] -> Err("panic: a bad document: ...");
#       ... b[0.0, 3.0] -> [6.0, 0.0, 2.0, 31.0, 1.0]; ... :: unloaded exit=0
#   [objbuild: BROKEN plain cargo, no developer tools in reach] :: cargo exit=101; ... error: linker `cc` not found exit=101
#   [objbuild: plain cargo with the developer tools (the control)] :: cargo exit=0; ... other 16 exit=0
#   [objbuild: launcher <link|copy|symlink>] :: cargo exit=0; launchers: <form> 1; codesign of what
#       cargo runs: valid on disk ... (the flags of objhost-jit: runtime); quarantine: none;
#       script output: cargo:rerun-if-changed=no_atomic.rs ...; node: ... a[0.0, 0.5, 1.0, 2.0] -> [4.0] ... exit=0
#   On a runner with System Integrity Protection off the hardened runtime is not applied: the
#   `codesign` lines say what a Mac with it on would check (the copy carries the same signature).
objbsrc="$here/objnode/deps"
objb="$objdir/build"
objbhost="$objdir/objhost-jit"
mkdir -p "$objb"
for b in buildbundle scriptbundle; do
    CARGO_HOME="$objb/home" cargo fetch --locked --manifest-path "$objbsrc/$b/Cargo.toml" >"$objb/fetch-$b.log" 2>&1
    say "objbuild: cargo fetch --locked, $b (the registry download): exit=$?"
done
# The release machine: serde_derive compiled for real through the wrapper, which writes the lock.
env CARGO_HOME="$objb/home" CARGO_TARGET_DIR="$objb/t-record" RUSTC_WRAPPER="$objbhost" OBJHOST_WRAP_RECORD=1 \
    OBJHOST_WRAP_PM="$objb/pm" OBJHOST_WRAP_RT="$objrt" OBJHOST_WRAP_SDK="$objsdk" OBJHOST_WRAP_NODE="$objb/t-record-node" \
    cargo build --release --offline --locked --manifest-path "$objbsrc/buildbundle/Cargo.toml" >"$objb/record.log" 2>&1
objbcode=$?
say "objbuild: the prebuilt proc macros, compiled through the wrapper: exit=$objbcode :: $(cat "$objb/pm/proc-macros.lock" 2>/dev/null | tr '\n' ';')"
[ "$objbcode" -eq 0 ] || { say "objbuild: the end of the log of that build:"; tail -25 "$objb/record.log"; }
for f in "$objb"/pm/*.dylib; do codesign --force --sign - "$f"; done
# objbmacho <dir>: the Mach-O programs and libraries under dir, by what they are.
objbmacho() {
    local link=0 copy=0 pm=0 other=0 f
    while IFS= read -r f; do
        case "$(od -An -tx1 -N4 "$f" 2>/dev/null | tr -d ' ')$(od -An -tx1 -j12 -N1 "$f" 2>/dev/null | tr -d ' ')" in
            cffaedfe02 | cffaedfe06 | cffaedfe08) ;;
            *) continue ;;
        esac
        if [ "$f" -ef "$objbhost" ]; then link=$((link + 1))
        elif cmp -s "$f" "$objbhost"; then copy=$((copy + 1))
        elif cmp -s "$f" "$objb/pm/libserde_derive-1.0.230.dylib"; then pm=$((pm + 1))
        else other=$((other + 1)); fi
    done < <(find "$1" -type f)
    printf 'Mach-O programs and libraries made: objhost by link %s, by copy %s, prebuilt proc macro %s, other %s' "$link" "$copy" "$pm" "$other"
}
# objbcargo <bundle> <target> <wrap|plain|bare> [launcher]: one cargo build; one line.
objbcargo() {
    local bundle="$1" target="$2" how="$3" launcher="${4:-link}" envs code
    rm -rf "$target" "$target-node" "$target.wrap.log"
    envs=(CARGO_HOME="$objb/home" CARGO_TARGET_DIR="$target")
    case "$how" in
        wrap) envs+=(HOME="$HOME" PATH="$objsysroot/bin" DEVELOPER_DIR=/nonexistent SDKROOT=/nonexistent RUSTC_WRAPPER="$objbhost"
            OBJHOST_WRAP_PM="$objb/pm" OBJHOST_WRAP_RT="$objrt" OBJHOST_WRAP_SDK="$objsdk" OBJHOST_WRAP_NODE="$target-node"
            OBJHOST_WRAP_LAUNCHER="$launcher" OBJHOST_WRAP_LOG="$target.wrap.log") ;;
        bare) envs+=(HOME="$HOME" PATH="$objsysroot/bin" DEVELOPER_DIR=/nonexistent SDKROOT=/nonexistent) ;;
        plain) envs+=(HOME="$HOME" PATH="$PATH") ;;
    esac
    env -i "${envs[@]}" "$objsysroot/bin/cargo" build --release --offline --locked --manifest-path "$objbsrc/$bundle/Cargo.toml" >"$target.log" 2>&1
    code=$?
    printf 'cargo exit=%s; launchers: %s; %s' "$code" "$(grep -o 'launcher .*' "$target.wrap.log" 2>/dev/null | sed 's/launcher //' | sort | uniq -c | awk '{c=$1; $1=""; printf "%s %s,", substr($0,2), c}')" "$(objbmacho "$target")"
    grep -m1 -E 'refused|error' "$target.log" | sed 's/^/; first error: /'
    return "$code"
}
five 'objbuild: wrapped cargo, the bundle' objbcargo buildbundle "$objb/wrap" wrap
grep -q 'Finished' "$objb/wrap.log" || { say "objbuild: the end of the log of the last wrapped build:"; tail -25 "$objb/wrap.log"; tail -15 "$objb/wrap.wrap.log" 2>/dev/null; }
five 'objbuild jit: the node of the bundle' "$objbhost" obj "$objrt" "$objb/wrap-node"
five 'objbuild: BROKEN plain cargo, no developer tools in reach' objbcargo buildbundle "$objb/bare" bare
# The control's rustc is rustup's proxy. proc-macro2 and quote ship a `rust-toolchain.toml` that
# names the component rust-src, and cargo starts rustc in the package directory: the proxy
# installs the component there, and two proxies at once collide. Runs 33, 37, 39, 40 and 41 lost
# one of five control runs to it ("component download failed for rust-src: could not rename",
# "failed to install component: 'rust-src', detected conflict"); a serial `rustc -V` outside a
# package (run 41) did not help. The control installs the component once first; it must then
# show x5. goofi's own rustc is no proxy and reads no such file.
say "objbuild: the control's toolchain, rust-src installed once: $(env -i HOME="$HOME" PATH="$PATH" rustup component add rust-src 2>&1 | tail -1)"
five 'objbuild: plain cargo with the developer tools (the control)' objbcargo buildbundle "$objb/plain" plain
grep -q 'Finished' "$objb/plain.log" || { say "objbuild: the end of the log of the last plain build:"; tail -25 "$objb/plain.log"; }
# objblaunch <form>: the bundle with one build script, and what cargo ran: its signature, its
# quarantine attribute, the script's output, the node.
objblaunch() {
    local t="$objb/launch-$1" f
    objbcargo scriptbundle "$t" wrap "$1"
    f="$(find "$t/release/build" \( -name 'build-script-build' -o -name 'build_script_build-*' \) ! -name '*.d' 2>/dev/null | sort | head -1)"
    printf '; codesign of what cargo runs: %s' "$(codesign --verify --strict "$f" 2>&1 | tr '\n' ' ')$(codesign -dv "$f" 2>&1 | grep -E '^(CodeDirectory|Signature)' | sed 's/hashes=.*//' | tr '\n' ' ')"
    printf '; quarantine: %s' "$(xattr -p com.apple.quarantine "$f" 2>/dev/null || echo none)"
    printf '; spctl: %s' "$(spctl --assess --type execute "$f" 2>&1 | tr '\n' ' ')"
    printf '; script output: %s' "$(find "$t/release/build" -name output -type f 2>/dev/null | head -1 | xargs cat 2>/dev/null | tr '\n' ' ')"
    printf '; node: %s\n' "$("$objbhost" obj "$objrt" "$t-node" 2>&1 | sed 's/^linked \([0-9]*\) object.*pinned[^:]*::/linked \1 objects ::/')"
}
for form in link copy symlink; do
    five "objbuild: launcher $form" objblaunch "$form"
done
# ---- r6/B end ----
# ---- r6/C begin: a node that brings its own device code, under the system grant ----
# A bundle may call the system's own libraries through its dependencies: serialport (IOKit,
# CoreFoundation), midir (CoreMIDI), objc2-core-bluetooth (libobjc, CoreBluetooth), socket2 and
# nix (libSystem), libloading (dlopen). Today such a bundle is a dylib made on the machine, which
# library validation refuses in the hardened host. Here the node is ONE rustc call (objects), its
# dependencies are rlibs, and the signed host links them in MAP_JIT memory. The user grants the
# class `system` with the list of libraries the bundle names: every system name is bound from
# those alone (full paths on the system volume, checked again by dladdr), and a `dlopen` of the
# bundle goes to goofi's checked version, which opens a library of the system volume alone.
# Tests by input: 0 serial ports, 2 a UDP and a TCP round trip, 3 MIDI inputs, 4 a CoreBluetooth
# central manager, 5 getpid and uname, 6 libSystem opened by the dependency itself.
# EXPECTED, each x5:
#   [objsys: cargo build of the device bundle] :: exit=0
#   [objsys: one rustc call: the device node against its rlibs] x5 :: N object files, 0 other files exit=0
#   [objsys jit: objects + rlibs, grant system, test T] x5 :: LOADED asks `files,network,
#       environment,system` grant `...,system`, N objects, ... :: call [T.0] -> R exit=0
#     with R: test 0 [N] (serial ports, often [0.0]); test 2 [3.0, 1.0, 1.0]; test 3 [N] (MIDI
#     inputs, often [0.0]); test 4 [N] (CBManagerState, usually [0.0]); test 5 [1.0, 6.0, 613.0];
#     test 6 [1.0]. Test 4 may end with exit=134 and no reply in BOTH forms: TCC ends a process
#     that touches Bluetooth without a usage description. Then the two forms still agree.
#   [objsys linker: today's form, the dylib, test T] x5 :: LIBRARY :: call [T.0] -> R exit=0
#       (R equal to the objects line, word for word)
#   [objsys jit: BROKEN today's form, the dylib, in the hardened host] x5 :: FAILED: the system did
#       not load ...: ... different Team IDs exit=1 (library validation), or the `linker` answer
#       where the hardened runtime is not applied
#   [objsys jit: BROKEN grant without system] x5 :: REFUSED: the node asks for system (NAME, ...,
#       and N more) and the grant holds `files,network,processes,threads,environment,time,stdio` exit=0
#   [objsys jit: BROKEN a library outside the system volume] x5 :: REFUSED: the grant's libraries:
#       `.../sys-control.dylib`: not a library of the system volume ... exit=0
#   [objsys jit: BROKEN the grant names libSystem alone] x5 :: REFUSED: ... `NAME` is in none of the
#       libraries the grant names exit=0 (a name of CoreMIDI, IOKit or CoreFoundation)
#   [objsys jit: BROKEN the dependency opens a library of the user (checked dlopen)] x5 :: LOADED ...
#       :: call [7.0] -> Err("panic: ...goofi: the system grant opens only a library of the system...") exit=0
#   [objsys linker: the same in today's form] x5 :: LIBRARY :: call [7.0] -> [1.0] exit=0
#   Other answers name the step: "in none of the libraries the grant names" for a name of a library
#   this list leaves out (add the library to `objsyslibs`, it is a library of the system); "asks for
#   unknown" (a Rust name of no class: review it in caps.rs).
objsysdir="$objdir/sys"
objsyssrc="$here/objnode/deps/sys"
objsystriple="$(rustc -vV | sed -n 's/^host: //p')"
rm -rf "$objsysdir/rlibs" "$objsysdir/pm"
mkdir -p "$objsysdir/rlibs" "$objsysdir/pm"
CARGO_TARGET_DIR="$objsysdir/t" RUSTFLAGS="-C llvm-args=--emit-dwarf-unwind=always" cargo build --release --target "$objsystriple" \
    --manifest-path "$objsyssrc/Cargo.toml" --message-format=json >"$objsysdir/cargo.json" 2>"$objsysdir/build.err"
say "objsys: cargo build of the device bundle: exit=$?"
tail -3 "$objsysdir/build.err"
python3 - "$objsysdir" "$objsystriple" <<'PY'
import json, shutil, sys
d, triple = sys.argv[1], sys.argv[2]
direct = {"serialport": None, "socket2": None, "midir": None, "nix@0.30": None, "sysdep": None}
ext = []
for line in open(f"{d}/cargo.json"):
    if not line.startswith("{"):
        continue
    m = json.loads(line)
    if m.get("reason") != "compiler-artifact":
        continue
    for f in m["filenames"]:
        # The host's proc macros and the target's rlibs, wherever this cargo keeps them.
        if "proc-macro" in m["target"]["kind"] and f.endswith(".dylib"):
            shutil.copy(f, f"{d}/pm/")
        if "lib" in m["target"]["kind"] and f.endswith(".rlib") and f"/{triple}/" in f:
            shutil.copy(f, f"{d}/rlibs/")
            for k in direct:
                name, _, ver = k.partition("@")
                if m["target"]["name"] == name and (not ver or f"@{ver}" in m["package_id"]):
                    ext += ["--extern", f"{name}={d}/rlibs/{f.rsplit('/', 1)[1]}"]
open(f"{d}/externs.txt", "w").write("\n".join(ext) + "\n")
PY
objsysext=()
while read -r objline; do [ -n "$objline" ] && objsysext+=("$objline"); done <"$objsysdir/externs.txt"
if [ "${#objsysext[@]}" -eq 0 ]; then
    say "objsys: no rlib of the device bundle was found; the device lines are skipped. $(cargo -V); compiler-artifact messages: $(grep -c '"reason":"compiler-artifact"' "$objsysdir/cargo.json"); the start of cargo's output:"
    head -12 "$objsysdir/build.err"
    grep -o '"filenames":\[[^]]*\]' "$objsysdir/cargo.json" | head -3
else
say "objsys: $(ls "$objsysdir"/rlibs/*.rlib | wc -l | tr -d ' ') rlibs, externs: ${objsysext[*]}"
sed -e "s/probe_rt_tag_BUILD/$objtag/" -e "s|#\[path = \"Sys.rs\"\]|#[path = \"$objsyssrc/Sys.rs\"]|" "$objsyssrc/sys_wrap.rs" >"$objsysdir/sys_wrap.rs"
sed -e "s|#\[path = \"Sys.rs\"\]|#[path = \"$objsyssrc/Sys.rs\"]|" "$objsyssrc/sys_cdylib.rs" >"$objsysdir/sys_cdylib.rs"
rustc --edition 2021 --crate-name sys_control --crate-type cdylib -C opt-level=3 -C codegen-units=16 -C panic=unwind \
    --extern "probe_sdk=$objsdk" -L "dependency=$objdir/sdk" "${objsysext[@]}" -L "dependency=$objsysdir/rlibs" \
    -L "dependency=$objsysdir/pm" -o "$objsysdir/sys-control.dylib" "$objsysdir/sys_cdylib.rs"
say "objsys: the control, the device node as a dylib (rustc and ld of this machine): exit=$?"
five 'objsys: one rustc call: the device node against its rlibs' objbuild "$objsysdir/sys_wrap.rs" sys "$objsysdir/node" \
    "${objsysext[@]}" -L "dependency=$objsysdir/rlibs" -L "dependency=$objsysdir/pm"
cp "$objsysdir"/rlibs/*.rlib "$objsysdir/node/"
objsyslibs=/usr/lib/libSystem.B.dylib,/usr/lib/libobjc.A.dylib,/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation,/System/Library/Frameworks/IOKit.framework/IOKit,/System/Library/Frameworks/CoreMIDI.framework/CoreMIDI,/System/Library/Frameworks/CoreBluetooth.framework/CoreBluetooth
objsysgrant=files,network,processes,threads,environment,time,stdio,system
for objsystest in 0:serial 2:sockets 3:midi 4:bluetooth 5:nix 6:dlopen; do
    t="${objsystest%%:*}"
    five "objsys jit: objects + rlibs, grant system, test $t (${objsystest#*:})" "$h" sys "$objsyslibs" "$objsysgrant" "$objrt" "$objsysdir/node" "$t"
    five "objsys linker: today's form, the dylib, test $t (${objsystest#*:})" "$objdir/objhost-linker" cdylib "$objsysdir/sys-control.dylib" "$t"
done
five 'objsys forced-jit: objects + rlibs, grant system, test 0 (serial)' "$objdir/objhost-forced-jit" sys "$objsyslibs" "$objsysgrant" "$objrt" "$objsysdir/node" 0
five 'objsys jit: BROKEN today'"'"'s form, the dylib, in the hardened host' "$h" cdylib "$objsysdir/sys-control.dylib" 0
five 'objsys jit: BROKEN grant without system' "$h" sys "$objsyslibs" files,network,processes,threads,environment,time,stdio "$objrt" "$objsysdir/node" 0
five 'objsys jit: BROKEN a library outside the system volume' "$h" sys "/usr/lib/libSystem.B.dylib,$objsysdir/sys-control.dylib" "$objsysgrant" "$objrt" "$objsysdir/node" 0
five 'objsys jit: BROKEN the grant names libSystem alone' "$h" sys /usr/lib/libSystem.B.dylib "$objsysgrant" "$objrt" "$objsysdir/node" 0
export OBJSYS_LIB="$objsysdir/sys-control.dylib"
five 'objsys jit: BROKEN the dependency opens a library of the user (checked dlopen)' "$h" sys "$objsyslibs" "$objsysgrant" "$objrt" "$objsysdir/node" 7
five 'objsys linker: the same in today'"'"'s form' "$objdir/objhost-linker" cdylib "$objsysdir/sys-control.dylib" 7
unset OBJSYS_LIB
fi
# ---- r6/C end ----
# ---- r7/G begin: a node that brings its own GPU device (wgpu, Metal), under the system grant ----
# The bundle objnode/deps/gpu: wgpu 30.0.0 (goofi's version) with the Metal backend and the WGSL
# front end, pollster, and `gpudep` (libloading). The node makes an instance, asks for an adapter
# (the hosted Apple silicon runner has a paravirtual GPU), makes a device and runs work on it.
# wgpu reaches Metal through objc2-metal: `MTLCopyAllDevices` of the Metal framework and messages
# (objc_msgSend); it declares no Objective-C class in a section (none of classlist, catlist,
# protolist in its objects: measured on a cross build). Today's form is a dylib made on the
# machine, which library validation refuses in the hardened host.
# Tests by input: 0 a compute shader over 1024 floats: [1571328.0, 0.0, 2.0, T, F] (backend 2 =
# Metal; T the device type, F 1 when only a fallback adapter answered); 1 a triangle into a 64x64
# texture: [255.0, 51.0, 153.0, 255.0, 0.0, 0.0, 0.0, 255.0, 2.0]; 4 the dependency opens the
# library OBJGPU_LIB names and looks up MTLCreateSystemDefaultDevice: [1.0].
# EXPECTED, each x5:
#   [objgpu: cargo build of the GPU bundle] :: exit=0 in N s
#   [objgpu: one rustc call: the GPU node against its rlibs] x5 :: 16 object files, 0 other files exit=0
#   [objgpu jit: objects + rlibs, grant system, test T] x5 :: LOADED asks `files,environment,time,
#       stdio,system` grant `...,system`, N objects, ... :: call [T.0] -> R exit=0
#   [objgpu linker: today's form, the dylib, test T] x5 :: LIBRARY :: call [T.0] -> R exit=0
#       (R equal to the objects line, word for word). If the runner has no Metal device, BOTH
#       forms answer Err("panic: wgpu: no adapter: ...") and still agree: that is the line to read.
#   [objgpu jit: the Metal framework by name through the dependency] x5 :: LOADED ... :: call [4.0] -> [1.0] exit=0
#   [objgpu jit: BROKEN today's form, the dylib, in the hardened host] x5 :: FAILED: the system did
#       not load ...: ... different Team IDs exit=1, or the `linker` answer where the hardened
#       runtime is not applied
#   [objgpu jit: BROKEN grant without system] x5 :: REFUSED: the node asks for system (NAME, ...,
#       and N more) and the grant holds `files,network,processes,threads,environment,time,stdio` exit=0
#   [objgpu jit: BROKEN the grant leaves out the Metal framework] x5 :: REFUSED: ... `MTLCopyAllDevices`
#       is in none of the libraries the grant names (...); dyld finds it in `.../Metal.framework/Versions/A/Metal`,
#       which the grant does not name and no library of the grant re-exports exit=0 (r8/J: before
#       r8/J this line LOADED: dlsym on QuartzCore's handle found Metal, a dependent of QuartzCore)
#   [objgpu jit: BROKEN a library of the user by path (checked dlopen)] x5 :: LOADED ... :: call [4.0]
#       -> Err("panic: libloading: ... goofi: the system grant opens only a library of the system
#       that the grant names: ... not a library of the system volume ...") exit=0
#   [objgpu linker: the same in today's form] x5 :: LIBRARY :: call [4.0] -> [1.0] exit=0 (the
#       user's dylib links Metal, so dlsym through its handle finds the function)
#   Other answers name the step: "in none of the libraries the grant names" for a name of a library
#   this list leaves out (add it to `objgpulibs`: it is a library of the system); "asks for
#   unknown" (a Rust name of no class: review it in caps.rs).
objgpudir="$objdir/gpu"
objgpusrc="$here/objnode/deps/gpu"
objgputriple="$(rustc -vV | sed -n 's/^host: //p')"
rm -rf "$objgpudir/rlibs"
mkdir -p "$objgpudir/rlibs" "$objgpudir/pm"
objgpustart=$(date +%s)
CARGO_TARGET_DIR="$objgpudir/t" RUSTFLAGS="-C llvm-args=--emit-dwarf-unwind=always" cargo build --release --locked --target "$objgputriple" \
    --manifest-path "$objgpusrc/Cargo.toml" --message-format=json >"$objgpudir/cargo.json" 2>"$objgpudir/build.err"
say "objgpu: cargo build of the GPU bundle: exit=$? in $(($(date +%s) - objgpustart)) s"
tail -3 "$objgpudir/build.err"
python3 - "$objgpudir" "$objgputriple" <<'PY'
import json, shutil, sys
d, triple = sys.argv[1], sys.argv[2]
ext = []
for line in open(f"{d}/cargo.json"):
    if not line.startswith("{"):
        continue
    m = json.loads(line)
    if m.get("reason") != "compiler-artifact":
        continue
    for f in m["filenames"]:
        if "proc-macro" in m["target"]["kind"] and f.endswith(".dylib"):
            shutil.copy(f, f"{d}/pm/")
        if "lib" in m["target"]["kind"] and f.endswith(".rlib") and f"/{triple}/" in f:
            shutil.copy(f, f"{d}/rlibs/")
            if m["target"]["name"] in ("wgpu", "pollster", "gpudep"):
                ext += ["--extern", f"{m['target']['name']}={d}/rlibs/{f.rsplit('/', 1)[1]}"]
open(f"{d}/externs.txt", "w").write("\n".join(ext) + "\n")
PY
objgpuext=()
while read -r objline; do [ -n "$objline" ] && objgpuext+=("$objline"); done <"$objgpudir/externs.txt"
if [ "${#objgpuext[@]}" -eq 0 ]; then
    say "objgpu: no rlib of the GPU bundle was found; the GPU lines are skipped. $(cargo -V); the start of cargo's output:"
    head -12 "$objgpudir/build.err"
else
say "objgpu: $(ls "$objgpudir"/rlibs/*.rlib | wc -l | tr -d ' ') rlibs, $(ls "$objgpudir"/pm | wc -l | tr -d ' ') proc macros, externs: ${objgpuext[*]}"
sed -e "s|#\[path = \"Gpu.rs\"\]|#[path = \"$objgpusrc/Gpu.rs\"]|" "$objgpusrc/gpu_cdylib.rs" >"$objgpudir/gpu_cdylib.rs"
rustc --edition 2021 --crate-name gpu_control --crate-type cdylib -C opt-level=3 -C codegen-units=16 -C panic=unwind \
    --extern "probe_sdk=$objsdk" -L "dependency=$objdir/sdk" "${objgpuext[@]}" -L "dependency=$objgpudir/rlibs" \
    -L "dependency=$objgpudir/pm" -o "$objgpudir/gpu-control.dylib" "$objgpudir/gpu_cdylib.rs"
say "objgpu: the control, the GPU node as a dylib (rustc and ld of this machine): exit=$?"
five 'objgpu: one rustc call: the GPU node against its rlibs' objbuild "$objgpusrc/gpu_wrap.rs" gpu "$objgpudir/node" \
    "${objgpuext[@]}" -L "dependency=$objgpudir/rlibs" -L "dependency=$objgpudir/pm"
cp "$objgpudir"/rlibs/*.rlib "$objgpudir/node/"
objgpulibs=/usr/lib/libSystem.B.dylib,/usr/lib/libobjc.A.dylib,/System/Library/Frameworks/Metal.framework/Metal,/System/Library/Frameworks/Foundation.framework/Foundation,/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation,/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics,/System/Library/Frameworks/QuartzCore.framework/QuartzCore
objgpunometal=/usr/lib/libSystem.B.dylib,/usr/lib/libobjc.A.dylib,/System/Library/Frameworks/Foundation.framework/Foundation,/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation,/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics,/System/Library/Frameworks/QuartzCore.framework/QuartzCore
objgpugrant=files,network,processes,threads,environment,time,stdio,system
for objgputest in 0:compute 1:triangle; do
    t="${objgputest%%:*}"
    five "objgpu jit: objects + rlibs, grant system, test $t (${objgputest#*:})" "$h" sys "$objgpulibs" "$objgpugrant" "$objrt" "$objgpudir/node" "$t"
    five "objgpu linker: today's form, the dylib, test $t (${objgputest#*:})" "$objdir/objhost-linker" cdylib "$objgpudir/gpu-control.dylib" "$t"
done
export OBJGPU_LIB=/System/Library/Frameworks/Metal.framework/Metal
five 'objgpu jit: the Metal framework by name through the dependency' "$h" sys "$objgpulibs" "$objgpugrant" "$objrt" "$objgpudir/node" 4
five 'objgpu forced-jit: objects + rlibs, grant system, test 0 (compute)' "$objdir/objhost-forced-jit" sys "$objgpulibs" "$objgpugrant" "$objrt" "$objgpudir/node" 0
five 'objgpu jit: BROKEN today'"'"'s form, the dylib, in the hardened host' "$h" cdylib "$objgpudir/gpu-control.dylib" 0
five 'objgpu jit: BROKEN grant without system' "$h" sys "$objgpulibs" files,network,processes,threads,environment,time,stdio "$objrt" "$objgpudir/node" 0
five 'objgpu jit: BROKEN the grant leaves out the Metal framework' "$h" sys "$objgpunometal" "$objgpugrant" "$objrt" "$objgpudir/node" 0
export OBJGPU_LIB="$objgpudir/gpu-control.dylib"
five 'objgpu jit: BROKEN a library of the user by path (checked dlopen)' "$h" sys "$objgpulibs" "$objgpugrant" "$objrt" "$objgpudir/node" 4
five 'objgpu linker: the same in today'"'"'s form' "$objdir/objhost-linker" cdylib "$objgpudir/gpu-control.dylib" 4
unset OBJGPU_LIB
fi
rm -rf "$objgpudir/t"
# ---- r7/G end ----
# ---- r8/M begin: what one load of the GPU node costs, and a second load in one process ----
# objhost loadtime prints `LOADTIME <ms> :: <phase> <ms>, ...` (read, directives, parse, symbols,
# mark, classify, place, map, relocate, protect, entry); libtime is today's form (dlopen and
# dlsym, in the linker host: the hardened hosts refuse a dylib of the user). loadtwice loads twice
# in one process through the memo (objload::cache::Memo): its key holds each file's change time,
# which no program of the user can set. Test 4 without OBJGPU_LIB answers at once.
# EXPECTED (INFERENCE: not run on macOS), each x5:
#   [objgpu r8/M jit: first load, the phases] x5 :: LOADTIME N ms :: libraries N, read N,
#       directives N, parse N, symbols N, mark N, place N, classify N, map N, relocate N, protect N,
#       entry N :: asks `files,environment,...,system`, N objects :: call [4.0] ->
#       Err("panic: OBJGPU_LIB: environment variable not found") exit=0
#   [objgpu r8/M linker: today's form, open and entry (libtime)] x5 :: LOADTIME N ms :: open N,
#       entry N :: call [4.0] -> Err("panic: OBJGPU_LIB: ...") exit=0
#   [objgpu r8/M jit: two loads in one process] x5 :: the first LOADTIME line with all the phases
#       and `memo kept`, the second `LOADTIME N ms (cpu N ms) :: libraries N, key N, entry N ::
#       memo used`
#       (Linux x86-64: 0.4 to 0.8 ms), one reply twice exit=0
#   [objgpu r8/M jit: BROKEN one byte of the node edited, size and modification time kept] x5 ::
#       the first line `memo kept` with OBJGPU_LIB, the second with all the phases, `memo kept`,
#       and Err("panic: OBJGPU_LIX: ...") exit=0
#   [objgpu r8/M jit: BROKEN a memo hit with a grant without environment] x5 :: the first line,
#       then REFUSED: the node asks for environment (...) ... :: memo not used exit=0
# Time: about 6 s of waiting (SETTLE) for each edited run; the part stays under a minute.
if [ -d "$objgpudir/node" ] && [ -f "$objgpudir/gpu-control.dylib" ]; then
    unset OBJGPU_LIB
    objlt="$objdir/objhost-jit"
    five 'objgpu r8/M jit: first load, the phases' "$objlt" loadtime "$objgpulibs" "$objgpugrant" "$objrt" "$objgpudir/node" 4
    five 'objgpu r8/M linker: today'"'"'s form, open and entry (libtime)' "$objdir/objhost-linker" libtime "$objgpudir/gpu-control.dylib" 4
    five 'objgpu r8/M jit: two loads in one process' "$objlt" loadtwice "$objgpulibs" "$objgpugrant" "$objrt" "$objgpudir/node" 4 - -
    objltnode=$(grep -l OBJGPU_LIB "$objgpudir"/node/*.o | head -1)
    objltedit() {
        rm -rf "$objgpudir/edit" && mkdir -p "$objgpudir/edit"
        for f in "$objgpudir"/node/*; do ln -s "$f" "$objgpudir/edit/"; done
        rm "$objgpudir/edit/$(basename "$objltnode")" && cp -p "$objltnode" "$objgpudir/edit/" && sleep 2.2
        "$objlt" loadtwice "$objgpulibs" "$objgpugrant" "$objrt" "$objgpudir/edit" 4 - "$objgpudir/edit/$(basename "$objltnode"):OBJGPU_LIB:OBJGPU_LIX"
    }
    five 'objgpu r8/M jit: BROKEN one byte of the node edited, size and modification time kept' objltedit
    five 'objgpu r8/M jit: BROKEN a memo hit with a grant without environment' "$objlt" loadtwice "$objgpulibs" "$objgpugrant" "$objrt" "$objgpudir/node" 4 - grant=files,network,processes,threads,time,stdio,system
    rm -rf "$objgpudir/edit"
fi
# ---- r8/M end ----
# ---- r7/H begin: the loader keeps only what the node reaches ----
# The loader links each atom (a symbol's piece of a section, `MH_SUBSECTIONS_VIA_SYMBOLS`) that
# the node's entries reach, as `ld -dead_strip` does for today's dylib, and no other: an atom that
# no kept atom names gets no memory, and the capability gate classifies only the names that kept
# atoms ask for. An FDE follows its function; a `#[used]` static (`N_NO_DEAD_STRIP`) is kept. The
# bundle is objnode/deps/reach: one node and plain crates, each case a `--cfg reach_<case>`.
# EXPECTED, each x5:
#   [objreach: cargo build of the reach bundle (4 crates)] :: exit=0
#   [objreach: one rustc call, case C] x5 :: N object files, 0 other files exit=0
#   [objreach jit: objects + rlibs, case C, grant: the asked classes] x5 :: LOADED asks `A` grant
#       `A`, ... :: call [1.0] -> R exit=0, with (A, R): none (none, [2.0]); parking_lot
#       (time,stdio, [2.0]); rand (stdio, [2.0]); tokio (threads,environment,stdio, [2.0]);
#       nix_raise (system, [2.0]). With f8f978c (the pthread names in the base list) beside this
#       round; without it parking_lot and tokio also ask system (pthread_mutex_*, pthread_cond_*).
#       The set is that of rustc 1.100.1, the runner's: there the parking_lot node holds std's
#       abort path (`Stderr::write`, `process::abort`); rustc 1.97 gives `time` alone.
#   [objreach linker: today's form, the dylib, case C] x5 :: LIBRARY :: call [1.0] -> R exit=0
#       (R equal to the objects line)
#   [objreach jit: BROKEN nix_raise, grant without system] x5 :: REFUSED: the node asks for system
#       (raise) and the grant holds `none` exit=0
#       r8/L, INFERENCE (`capscan --grant` of objects cross-built with rustc 1.100.1 and the DWARF
#       flag): the refusal goes on ". why system: probe_node -> reach::probe_node::TABLE [a table
#       of 3 pointers] -> probe_sdk::call::<Reach> -> nix::sys::signal::raise -> `raise`"
# ---- r8/L begin: the refusal says why ----
#   [objreach jit: BROKEN parking_lot, grant without stdio (r8/L: the refusal says why)] x5 ::
#       REFUSED: the node asks for stdio (<std::sys::stdio::unix::Stderr as
#       core::io::write::Write>::write) and the grant holds `time`. why stdio: probe_node ->
#       reach::probe_node::TABLE [a table of 3 pointers] -> probe_sdk::call::<Reach> -> <Reach as
#       Node>::process (reach) -> <RawMutex>::lock_slow (parking_lot) -> <Storage<ThreadData,
#       ()>>::get_or_init_slow::<__rust_std_internal_init_fn> (std) -> <Stderr as Write>::write_fmt
#       (std) -> core::io::write::default_write_fmt::<Stderr> -> an anonymous constant [a table of
#       4 pointers] -> <Adapter<Stderr> as Write>::write_char (core) -> <Stderr as Write>::write_all
#       (std) -> `<Stderr as Write>::write` exit=0
#     INFERENCE, as above. Mach-O passes the vtable of `Adapter<Stderr>` to `write_char` where
#     ELF and COFF pass to `write_str`: the vtable keeps both, and the chain takes the first.
# ---- r8/L end ----
# Before r7/H every case asked `threads,environment,time,stdio,system` (the sections of all the
# rlibs); a line that asks more than its A names a kept atom to review (`capscan --imports`).
objreachdir="$objdir/reach"
objreachsrc="$here/objnode/deps/reach"
objreachtriple="$(rustc -vV | sed -n 's/^host: //p')"
rm -rf "$objreachdir/rlibs" "$objreachdir/cargo.json" "$objreachdir/build.err"
mkdir -p "$objreachdir/rlibs" "$objreachdir/pm"
objreachstart=$(date +%s)
CARGO_TARGET_DIR="$objreachdir/t" RUSTFLAGS="-C llvm-args=--emit-dwarf-unwind=always" cargo build --release --target "$objreachtriple" \
    --manifest-path "$objreachsrc/Cargo.toml" -p parking_lot -p rand -p tokio -p nix --message-format=json >"$objreachdir/cargo.json" 2>"$objreachdir/build.err" || objreachfail=$?
say "objreach: cargo build of the reach bundle (4 crates): exit=${objreachfail:-0} in $(($(date +%s) - objreachstart)) s"
tail -3 "$objreachdir/build.err"
python3 - "$objreachdir" "$objreachtriple" <<'PY'
import json, shutil, sys
d, triple = sys.argv[1], sys.argv[2]
direct = {"parking_lot": None, "rand": None, "tokio": None, "nix@0.30": None}
ext = []
for line in open(f"{d}/cargo.json"):
    if not line.startswith("{"):
        continue
    m = json.loads(line)
    if m.get("reason") != "compiler-artifact":
        continue
    for f in m["filenames"]:
        if "proc-macro" in m["target"]["kind"] and f.endswith(".dylib"):
            shutil.copy(f, f"{d}/pm/")
        if "lib" in m["target"]["kind"] and f.endswith(".rlib") and f"/{triple}/" in f:
            shutil.copy(f, f"{d}/rlibs/")
            for k in direct:
                name, _, ver = k.partition("@")
                if m["target"]["name"] == name and (not ver or f"@{ver}" in m["package_id"]):
                    ext += ["--extern", f"{name}={d}/rlibs/{f.rsplit('/', 1)[1]}"]
open(f"{d}/externs.txt", "w").write("\n".join(ext) + "\n")
PY
objreachext=()
while read -r objline; do [ -n "$objline" ] && objreachext+=("$objline"); done <"$objreachdir/externs.txt"
if [ "${#objreachext[@]}" -eq 0 ]; then
    say "objreach: no rlib of the reach bundle was found; the reach lines are skipped. $(cargo -V); the start of cargo's output:"
    head -12 "$objreachdir/build.err"
else
objreachgrant() { case "$1" in none) echo none ;; parking_lot) echo time,stdio ;; rand) echo stdio ;; tokio) echo threads,environment,stdio ;; nix_raise) echo system ;; esac; }
for objreachcase in none parking_lot rand tokio nix_raise; do
    rustc --edition 2021 --crate-name reach_control --crate-type cdylib -C opt-level=3 -C codegen-units=16 -C panic=unwind --cfg "reach_$objreachcase" \
        --extern "probe_sdk=$objsdk" -L "dependency=$objdir/sdk" "${objreachext[@]}" -L "dependency=$objreachdir/rlibs" \
        -L "dependency=$objreachdir/pm" -o "$objreachdir/reach-$objreachcase.dylib" "$objreachsrc/reach_cdylib.rs"
    say "objreach: the control, case $objreachcase as a dylib: exit=$?"
    five "objreach: one rustc call, case $objreachcase" objbuild "$objreachsrc/reach_wrap.rs" reach "$objreachdir/node-$objreachcase" \
        --cfg "reach_$objreachcase" "${objreachext[@]}" -L "dependency=$objreachdir/rlibs" -L "dependency=$objreachdir/pm"
    cp "$objreachdir"/rlibs/*.rlib "$objreachdir/node-$objreachcase/"
    five "objreach jit: objects + rlibs, case $objreachcase, grant: the asked classes" "$h" sys /usr/lib/libSystem.B.dylib "$(objreachgrant "$objreachcase")" "$objrt" "$objreachdir/node-$objreachcase" 1
    five "objreach linker: today's form, the dylib, case $objreachcase" "$objdir/objhost-linker" cdylib "$objreachdir/reach-$objreachcase.dylib" 1
done
five 'objreach jit: BROKEN nix_raise, grant without system' "$h" sys /usr/lib/libSystem.B.dylib none "$objrt" "$objreachdir/node-nix_raise" 1
# ---- r8/L begin ----
five 'objreach jit: BROKEN parking_lot, grant without stdio (r8/L: the refusal says why)' "$h" sys /usr/lib/libSystem.B.dylib time "$objrt" "$objreachdir/node-parking_lot" 1
# ---- r8/L end ----
fi
# ---- r7/H end ----
# ---- r8/K begin: crates a node author names, with no system grant ----
# The bundle is objnode/deps/crates: one node (Crates.rs) and the crates goofi's users are likely
# to name, each case a `--cfg crates_<case>` that calls its crate once. These cases are the ones
# whose set on macOS r8/K decides: `pthread_cond_timedwait_relative_np` (parking_lot_core 0.10) is
# a pthread wait as `pthread_cond_timedwait` is, `sysconf` (num_cpus) reads a number, `isatty`
# (env_logger) is stdio. The checked `syscall` and module lookup of `objload::bounded` are Linux
# and Windows only; on macOS no crate of the 86 asks for them.
# EXPECTED, each x5. INFERENCE: not run on a Mac. The sets are those of the cross build with rustc
# 1.100.1 (the runner's) and the patched `capscan`; another compiler can give another set (run 36).
#   [objcrates: cargo build of the crates bundle (7 crates)] :: exit=0
#   [objcrates: one rustc call, case C] x5 :: N object files, 0 other files exit=0
#   [objcrates jit: objects + rlibs, case C, grant: the asked classes] x5 :: LOADED asks `A` grant
#       `A`, ... :: call [1.0] -> R exit=0, with (C, A, R): parking_lot (stdio, [2.0]); dashmap
#       (time,stdio, [2.0, 1.0]); num_cpus (none, [2.0]); env_logger (environment,time,stdio,
#       [2.0]); getrandom (none, [2.0]); uuid (none, [37.0]); socket2 (files,system, [2.0]).
#       The base loader (59f32e5) asks stdio,system for parking_lot 0.13, system for num_cpus and
#       environment,time,stdio,system for env_logger.
#   [objcrates linker: today's form, the dylib, case C] x5 :: LIBRARY :: call [1.0] -> R exit=0
#       (R equal to the objects line)
#   [objcrates jit: BROKEN socket2, grant without system] x5 :: REFUSED: the node asks for system
#       (fcntl, setsockopt, socket) and the grant holds `files` exit=0
objcratesdir="$objdir/crates"
objcratessrc="$here/objnode/deps/crates"
objcratestriple="$(rustc -vV | sed -n 's/^host: //p')"
rm -rf "$objcratesdir/rlibs" "$objcratesdir/cargo.json" "$objcratesdir/build.err"
mkdir -p "$objcratesdir/rlibs" "$objcratesdir/pm"
objcratesstart=$(date +%s)
CARGO_TARGET_DIR="$objcratesdir/t" RUSTFLAGS="-C llvm-args=--emit-dwarf-unwind=always" cargo build --release --target "$objcratestriple" \
    --manifest-path "$objcratessrc/Cargo.toml" -p parking_lot@0.13.0 -p dashmap -p num_cpus -p env_logger -p getrandom@0.4.4 -p uuid -p socket2 \
    --message-format=json >"$objcratesdir/cargo.json" 2>"$objcratesdir/build.err" || objcratesfail=$?
say "objcrates: cargo build of the crates bundle (7 crates): exit=${objcratesfail:-0} in $(($(date +%s) - objcratesstart)) s"
tail -3 "$objcratesdir/build.err"
python3 - "$objcratesdir" "$objcratestriple" <<'PY'
import json, shutil, sys
d, triple = sys.argv[1], sys.argv[2]
# The direct dependencies, as cargo spells them in a package id (`...#getrandom@0.4.4`).
# `log` is here for the env_logger case, which calls `log::info!` (run 44: without it that case
# did not compile).
direct = ["parking_lot@0.13.0", "dashmap@", "num_cpus@", "env_logger@", "log@", "getrandom@0.4.4", "uuid@", "socket2@"]
ext = []
for line in open(f"{d}/cargo.json"):
    if not line.startswith("{"):
        continue
    m = json.loads(line)
    if m.get("reason") != "compiler-artifact":
        continue
    for f in m["filenames"]:
        if "proc-macro" in m["target"]["kind"] and f.endswith(".dylib"):
            shutil.copy(f, f"{d}/pm/")
        if "lib" in m["target"]["kind"] and f.endswith(".rlib") and f"/{triple}/" in f:
            shutil.copy(f, f"{d}/rlibs/")
            if any(f"#{k}" in m["package_id"] for k in direct):
                ext += ["--extern", f"{m['target']['name']}={d}/rlibs/{f.rsplit('/', 1)[1]}"]
open(f"{d}/externs.txt", "w").write("\n".join(ext) + "\n")
PY
objcratesext=()
while read -r objline; do [ -n "$objline" ] && objcratesext+=("$objline"); done <"$objcratesdir/externs.txt"
if [ "${#objcratesext[@]}" -eq 0 ]; then
    say "objcrates: no rlib of the crates bundle was found; the crates lines are skipped. $(cargo -V); the start of cargo's output:"
    head -12 "$objcratesdir/build.err"
else
objcratesgrant() { case "$1" in parking_lot) echo stdio ;; dashmap) echo time,stdio ;; env_logger) echo environment,time,stdio ;; socket2) echo files,system ;; *) echo none ;; esac; }
for objcratescase in parking_lot dashmap num_cpus env_logger getrandom uuid socket2; do
    rustc --edition 2021 --crate-name crates_control --crate-type cdylib -C opt-level=3 -C codegen-units=16 -C panic=unwind --cfg "crates_$objcratescase" \
        --extern "probe_sdk=$objsdk" -L "dependency=$objdir/sdk" "${objcratesext[@]}" -L "dependency=$objcratesdir/rlibs" \
        -L "dependency=$objcratesdir/pm" -o "$objcratesdir/crates-$objcratescase.dylib" "$objcratessrc/crates_cdylib.rs"
    say "objcrates: the control, case $objcratescase as a dylib: exit=$?"
    five "objcrates: one rustc call, case $objcratescase" objbuild "$objcratessrc/crates_wrap.rs" crates "$objcratesdir/node-$objcratescase" \
        --cfg "crates_$objcratescase" "${objcratesext[@]}" -L "dependency=$objcratesdir/rlibs" -L "dependency=$objcratesdir/pm"
    cp "$objcratesdir"/rlibs/*.rlib "$objcratesdir/node-$objcratescase/"
    five "objcrates jit: objects + rlibs, case $objcratescase, grant: the asked classes" "$h" sys /usr/lib/libSystem.B.dylib "$(objcratesgrant "$objcratescase")" "$objrt" "$objcratesdir/node-$objcratescase" 1
    five "objcrates linker: today's form, the dylib, case $objcratescase" "$objdir/objhost-linker" cdylib "$objcratesdir/crates-$objcratescase.dylib" 1
done
five 'objcrates jit: BROKEN socket2, grant without system' "$h" sys /usr/lib/libSystem.B.dylib files "$objrt" "$objcratesdir/node-socket2" 1
fi
rm -rf "$objcratesdir/t"
# ---- r8/K end ----
# ---- r7/F begin: dependencies with C code: the host as the C front (goofi-cc) and a bundled zig ----
# A bundle whose dependencies compile C (zstd-sys, soxr-sys: objnode/deps/cbundle) on a Mac with no
# developer tools in reach. CC is `goofi-cc`, a hard link of objhost-jit: by that name the host is
# the C front (objnode/win/host/src/cfront.rs): it refuses a step that links and starts zig
# 0.17.1 (`zig cc`, clang with its own macOS headers; downloaded at a pinned SHA-256) only to
# compile. AR is `zig ar`. rustc puts the C objects into the -sys rlibs; the node links in MAP_JIT
# memory under the real gate. The C names the node asks are on the base list: no system grant.
# EXPECTED (Linux x86-64 gives the same call answers, MEASURED; the Mac lines are INFERENCE; a
# cross build of this bundle for aarch64-apple-darwin on Linux links dry with objcheck, MEASURED):
#   objc: the wheel: N bytes, SHA-256 09953b6a... (arm64) or 4e0b4b9c... (x86_64), pinned the same
#   [objc: wrapped cargo, zstd-sys and soxr-sys with goofi-cc] cargo exit=0; goofi-cc calls: 64 zig;
#       launchers: hard link 3; ... exit=0
#   [objc jit: grant environment,time,stdio, test 0] x5 :: LOADED asks `environment,time,stdio` ...
#       :: call [0.0] -> [10600.0, 262144.0, 52942.0, 1.0, 59008.0, 27056.0] exit=0
#   [objc jit: grant environment,time,stdio, test 1] x5 :: ... call [1.0] -> [4410.0, 0.0010142028,
#       -0.007123451, -0.070996314, 62980.0, 43667.0] exit=0   (soxr floats: the same is INFERENCE)
#   [objc jit: grant environment,time,stdio, test 3] x5 :: ... Err("panic: zstd: decompress failed") exit=0
#   [objc jit: BROKEN grant time,stdio] x5 :: REFUSED: the node asks for environment (getenv) ... exit=0
#   [objc jit: BROKEN the node without zstd-sys's archive] x5 :: REFUSED: ... (ZSTD_...) ... exit=0
#   [objc: BROKEN goofi-cc asked to link] x5 :: goofi cc: refused: a step that links ... exit=1
objc="$objdir/objc"
case "$(uname -m)" in
    arm64) objcwhl=https://files.pythonhosted.org/packages/ea/e1/4a9a97324fcf2d292c14a2e0121ea0df86c01d0c307ea24fa35aebaccd15/ziglang-0.17.1-py3-none-macosx_13_0_arm64.whl
        objcsha=09953b6af7f64168b915180a42774f520f92d86ef6331b28e33915c7e1f0bb23 ;;
    *) objcwhl=https://files.pythonhosted.org/packages/17/f6/f4dfc8cf0e510980fda251a8edf99823b9446f5d7a2a6a24801e55e09c28/ziglang-0.17.1-py3-none-macosx_13_0_x86_64.whl
        objcsha=4e0b4b9c02b8d0d220e9948010f860b62ff11d96abb39762eca5fa2ef3f7bc97 ;;
esac
mkdir -p "$objc"
curl -fsSL -o "$objc/zig.whl" "$objcwhl"
objcgot="$(shasum -a 256 "$objc/zig.whl" 2>/dev/null | cut -d' ' -f1)"
say "objc: the wheel: $(wc -c <"$objc/zig.whl" 2>/dev/null | tr -d ' ') bytes, SHA-256 ${objcgot:-none}, pinned $objcsha"
if [ "$objcgot" = "$objcsha" ] && unzip -q -o "$objc/zig.whl" -d "$objc/zigtree"; then
    objczig="$objc/zigtree/ziglang/zig"
    chmod +x "$objczig"
    ln -f "$objbhost" "$objc/goofi-cc"
    ln -f "$objbhost" "$objc/goofi-c++"
    CARGO_HOME="$objb/home" cargo fetch --locked --manifest-path "$objbsrc/cbundle/Cargo.toml" >"$objc/fetch.log" 2>&1
    say "objc: cargo fetch --locked, cbundle (the registry download): exit=$?"
    # objccargo <target>: one wrapped cargo build of the C bundle, no developer tools in reach.
    objccargo() {
        local target="$1" code
        rm -rf "$target" "$target-node" "$target-zc" "$target.cc.log"
        env -i HOME="$HOME" PATH="$objsysroot/bin" DEVELOPER_DIR=/nonexistent SDKROOT=/nonexistent \
            CARGO_HOME="$objb/home" CARGO_TARGET_DIR="$target" RUSTC_WRAPPER="$objbhost" \
            OBJHOST_WRAP_PM="$objb/pm" OBJHOST_WRAP_RT="$objrt" OBJHOST_WRAP_SDK="$objsdk" OBJHOST_WRAP_NODE="$target-node" \
            OBJHOST_WRAP_LOG="$target.wrap.log" CC="$objc/goofi-cc" CXX="$objc/goofi-c++" AR="$objczig ar" \
            OBJHOST_CC_ZIG="$objczig" OBJHOST_CC_LOG="$target.cc.log" ZIG_GLOBAL_CACHE_DIR="$target-zc" ZIG_LOCAL_CACHE_DIR="$target-zc" \
            "$objsysroot/bin/cargo" build --release --offline --locked --manifest-path "$objbsrc/cbundle/Cargo.toml" >"$target.log" 2>&1
        code=$?
        printf 'cargo exit=%s; goofi-cc calls: %s; launchers: %s' "$code" "$(cut -d' ' -f1 "$target.cc.log" 2>/dev/null | sort | uniq -c | tr -s ' ' | tr '\n' ',')" \
            "$(grep -o 'launcher .*' "$target.wrap.log" 2>/dev/null | sed 's/launcher //' | sort | uniq -c | tr -s ' ' | tr '\n' ',')"
        grep -m1 -E 'refused|error' "$target.log" | sed 's/^/; first error: /'
        return "$code"
    }
    say "[objc: wrapped cargo, zstd-sys and soxr-sys with goofi-cc] $(objccargo "$objc/cb") exit=$?"
    for objct in 0 1 3; do
        five "objc jit: grant environment,time,stdio, test $objct" "$objbhost" sys - environment,time,stdio "$objrt" "$objc/cb-node" "$objct"
    done
    five 'objc jit: BROKEN grant time,stdio' "$objbhost" sys - time,stdio "$objrt" "$objc/cb-node" 0
    mkdir -p "$objc/cb-node-nozstd"
    cp "$objc"/cb-node/*.o "$objc/cb-node-nozstd/"
    grep -v zstd_sys "$objc/cb-node/deps.list" >"$objc/cb-node-nozstd/deps.list"
    five "objc jit: BROKEN the node without zstd-sys's archive" "$objbhost" sys - environment,time,stdio "$objrt" "$objc/cb-node-nozstd" 0
    five 'objc: BROKEN goofi-cc asked to link' env OBJHOST_CC_ZIG="$objczig" "$objc/goofi-cc" -o "$objc/linked" "$objbsrc/ckernel/ckernel.c"
else
    say 'objc: no zig (the download failed or its SHA-256 differs); this part is skipped'
fi
# ---- r7/F end ----
# ---- r8/J begin: what binds is what the grant names; every allowed name has an address; C controls ----
# One rule on the three systems: a system name binds from a library the grant names, or from a
# library that one of them re-exports (Mach-O `LC_REEXPORT_DYLIB`, read from the load commands of
# the images in dyld's list: a library of the shared cache has no file), and from nothing else.
# Before r8/J a name bound from any file of the system volume that dlsym found through a granted
# handle, and dlsym searches a library's dependents too (QuartzCore loads Metal).
# The grants were derived from the import names of the objects (a cross build for
# aarch64-apple-darwin with rustc 1.100.1, MacOSX15.5.sdk stubs): the GPU node names 48 system
# names; Metal alone exports `MTLCopyAllDevices`, and no other library of `objgpulibs` re-exports
# Metal. The device node names 66 (libSystem with its re-exports, CoreFoundation, IOKit, CoreMIDI).
# `objhost names` asks the machine for every C name the loader allows without the system grant:
# each has an address, or is on the loader's list of names no compiler emits here, with the reason.
# `objhost ccompare` gives the C bundle's numbers as objects (zig 0.17.1, clang 22) against the same
# bundle as a dylib that the runner's clang compiles (today's form). Without -ffast-math both
# follow IEEE 754 in source order; a compiler may still contract a*b+c into one FMA (clang does by
# default on AArch64). BITS: every value has the same bits. ROUNDING: at most 1e-5 of the peak.
# EXPECTED (all INFERENCE; Linux gives the same rule, MEASURED):
#   [objbind jit: binds, the GPU grant] x5 :: `MTLCopyAllDevices` binds from
#       `/System/Library/Frameworks/Metal.framework/Versions/A/Metal`, a library the grant names (...)
#       :: `_NSConcreteStackBlock` binds from `/usr/lib/system/libsystem_blocks.dylib`, which
#       `/usr/lib/libSystem.B.dylib` re-exports :: `CFRelease` binds from `.../CoreFoundation`, ...
#       :: `objc_msgSend` binds from `/usr/lib/libobjc.A.dylib`, a library the grant names (...) exit=0
#   [objbind jit: BROKEN binds, the GPU grant without Metal] x5 :: REFUSED: `MTLCopyAllDevices` is in
#       none of the libraries the grant names (...); dyld finds it in `.../Metal.framework/Versions/A/Metal`,
#       which the grant does not name and no library of the grant re-exports exit=0
#   [objbind jit: BROKEN binds, libSystem alone, a name of CoreFoundation] x5 :: REFUSED: `CFRelease`
#       is in none of the libraries the grant names (/usr/lib/libSystem.B.dylib) exit=0
#   [objbind jit: every allowed name binds or is stated] x5 :: EVERY ALLOWED NAME BINDS OR IS STATED ::
#       Macos Aarch64: 340 C names the loader allows without the system grant; 202 have an address
#       here; 138 have none and no compiler emits them for this target: ... STALE ... 0: ; MISSING ... 0:  exit=0
#       (the counts are a prediction from libSystem.tbd; a name under STALE or MISSING is a finding:
#       STALE, remove it from `caps::absent`; MISSING, a hole: the runtime lends it or the list drops it)
#   [objbind jit: BROKEN a name nothing defines] x5 :: FAILED: HOLE :: ... MISSING (no address, no
#       reason) 1: goofi_no_such_name exit=1
#   [objbind: plain cargo, the C bundle with the runner's clang (today's form)] cargo exit=0 ... exit=0
#   [objbind jit-dlv: ccompare, test 6 (the whole soxr output)] x5 :: input 6: obj against lib: BITS
#       or ROUNDING: 4410 values, ... exit=0
#   (test 1 is not compared: two of its values are a hash of the output's bytes, and rounding
#   changes a hash whole; test 6 compares every value)
#   [objbind jit-dlv: ccompare, test 0 (zstd: integers)] x5 :: input 0: obj against lib: BITS: 6 values ... exit=0
#   [objbind jit-dlv: BROKEN ccompare, test 6, bound 0] x5 :: BITS (the forms agree in every bit), or
#       DIFFERENT where they do not (the bound of 0 refuses any difference)
objjfw=/System/Library/Frameworks
objjlibs="/usr/lib/libSystem.B.dylib,/usr/lib/libobjc.A.dylib,$objjfw/Metal.framework/Metal,$objjfw/Foundation.framework/Foundation,$objjfw/CoreFoundation.framework/CoreFoundation,$objjfw/CoreGraphics.framework/CoreGraphics,$objjfw/QuartzCore.framework/QuartzCore"
objjnometal="/usr/lib/libSystem.B.dylib,/usr/lib/libobjc.A.dylib,$objjfw/Foundation.framework/Foundation,$objjfw/CoreFoundation.framework/CoreFoundation,$objjfw/CoreGraphics.framework/CoreGraphics,$objjfw/QuartzCore.framework/QuartzCore"
if [ -x "$objdir/objhost-jit" ]; then
    hj="$objdir/objhost-jit"
    five 'objbind jit: binds, the GPU grant' "$hj" binds "$objjlibs" MTLCopyAllDevices,_NSConcreteStackBlock,CFRelease,objc_msgSend
    five 'objbind jit: BROKEN binds, the GPU grant without Metal' "$hj" binds "$objjnometal" MTLCopyAllDevices
    five 'objbind jit: BROKEN binds, libSystem alone, a name of CoreFoundation' "$hj" binds /usr/lib/libSystem.B.dylib CFRelease
    five 'objbind jit: every allowed name binds or is stated' "$hj" names "$objrt"
    five 'objbind jit: BROKEN a name nothing defines' "$hj" names "$objrt" also goofi_no_such_name
else
    say 'objbind: no objhost-jit; the bind lines are skipped'
fi
if [ -d "$objc/cb-node" ] && [ -x "$objdir/objhost-jit-dlv" ]; then
    rm -rf "$objc/clang-t"
    env -i HOME="$HOME" PATH="$objsysroot/bin:/usr/bin:/bin" CARGO_HOME="$objb/home" CARGO_TARGET_DIR="$objc/clang-t" \
        "$objsysroot/bin/cargo" build --release --offline --locked --manifest-path "$objbsrc/cbundle/Cargo.toml" >"$objc/clang.log" 2>&1
    say "[objbind: plain cargo, the C bundle with the runner's clang (today's form)] cargo exit=$? $(grep -m1 -E 'error' "$objc/clang.log")"
    objjlib="$objc/clang-t/release/libprobe_cbundle.dylib"
    if [ -f "$objjlib" ]; then
        hd="$objdir/objhost-jit-dlv"
        five 'objbind jit-dlv: ccompare, test 6 (the whole soxr output)' "$hd" ccompare - environment,time,stdio "$objrt" "$objc/cb-node" "$objjlib" 6
        five 'objbind jit-dlv: ccompare, test 0 (zstd: integers)' "$hd" ccompare - environment,time,stdio "$objrt" "$objc/cb-node" "$objjlib" 0
        five 'objbind jit-dlv: BROKEN ccompare, test 6, bound 0' "$hd" ccompare - environment,time,stdio "$objrt" "$objc/cb-node" "$objjlib" 6 0
    else
        say 'objbind: no dylib of the C bundle; the compare lines are skipped. The end of the log:'
        tail -5 "$objc/clang.log"
    fi
    rm -rf "$objc/clang-t"
else
    say 'objbind: no C bundle node or no objhost-jit-dlv; the compare lines are skipped'
fi
# ---- r8/J end ----
# Writable data beside read-only data. Run 16: a 4 KiB layout on the 16 KiB pages of Apple
# silicon made the writable zone read-only, and the first write ended the process (exit 138).
five 'objnode jit: a node with writable statics' "$h" obj "$objrt" "$objdir/probestatic"
five 'objnode forced-jit: a node with writable statics' "$objdir/objhost-forced-jit" obj "$objrt" "$objdir/probestatic"
five 'objnode forced-jit: own thread_local, emulated TLS' "$objdir/objhost-forced-jit" obj "$objrt" "$objdir/probetls-emu"

# ---- r5/Y begin: the confined child tier ----
# The same signed host as a child that calls `sandbox_init` with a deny-default profile (system
# libraries, sysctl reads, `dynamic-code-generation` for MAP_JIT, signals to itself) after it has
# opened the runtime dylib. The parent sends the objects through a shared region (shm_open, the
# name removed at once, the descriptor inherited) and rings a socket pair. Reach.rs is the control:
# it reads a file the parent wrote in the home directory, connects to a TCP port the parent listens
# on, and starts `sh -c 'exit 3'`; each answer is the result, or minus the errno.
# EXPECTED x5 exit=0:
#   [... reach control, child open] x5 :: reach open :: open: no confinement :: [file, network, process] -> [18.0, 1.0, 3.0] :: child exit 0 exit=0
#       (the BROKEN variant: no confinement, all three succeed)
#   [... reach control, child box]  x5 :: reach box :: sandbox_init: deny default; ... :: [file, network, process] -> [-1.0, -1.0, -1.0] :: child exit 0 exit=0
#       (EPERM for each; another negative errno is a refusal too)
#   [... a panic] x5 :: ... -> Err("panic: boom at call 1") ...; [... a thread] x5 :: ... -> [500501.0] ...
# Other answers: "FAILED in the child: sandbox_init: <reason>": the profile was not compiled;
# "FAILED in the child: the link in memory: mmap(MAP_JIT) ...": the profile refused dynamic code;
# exit=134 or 139 with no answer: the child died inside the profile (a call the profile refuses
# that std or the loader needed; run it once with `log stream --predicate 'sender == "Sandbox"'`).
five 'objnode r5/Y: one rustc call: the reach control' objbuild "$objsrc/node/reach_wrap.rs" reach "$objdir/reach"
for objlevel in open box; do
    five "objnode r5/Y: reach control, child $objlevel" "$h" reach "$objlevel" "$objrt" "$objdir/reach"
done
five 'objnode r5/Y: probe node in the sandbox, a panic' "$h" reach box "$objrt" "$objdir/probe" 1
five 'objnode r5/Y: probe node in the sandbox, a thread' "$h" reach box "$objrt" "$objdir/probe" 2
# The hop: one empty request and its reply, a socket pair as the bell. Each run prints its own
# numbers (five lines x1). Linux x86-64 (r5/Y, a VM): spin 0.7 to 1.4 us back to back.
for objmode in block spin:50000; do
    for objlevel in open box; do
        five "objnode r5/Y: hop sock $objmode $objlevel, back to back" "$h" hop sock "$objmode" "$objlevel" --rounds 9 --calls 20000
    done
    five "objnode r5/Y: hop sock $objmode box, one request every 1333 us" "$h" hop sock "$objmode" box --rounds 9 --calls 750 --pace-us 1333
done
# ---- r5/Y end ----

# ==== BEGIN node speed bench (round 4, agent R) ====
# One goofi node as today's library (a dylib cargo builds with goofi's own profile) against the
# same node file as objects linked in MAP_JIT memory against goofi_rt.dylib, through the node's
# real C entry, first replies compared bit for bit, interleaved, 9 rounds. Read the lines by the
# header of `bench_run` in objnode/bench/bench.sh: R = obj over lib, above 1.00 is a loss; NOISY
# means a spread over 10 % or a ratio of minimums 3 % away from the ratio of medians (a hosted
# runner is a shared virtual machine: such a row says nothing either way). The BROKEN row must
# show R clearly above 1. `jit` is the release form (hardened runtime, allow-jit); `linker` has no
# hardened runtime. On this runner the hardened runtime is not applied (run 10), so the two must
# agree; a difference between them is noise or a fault, not a cost of the entitlement.
source "$here/objnode/bench/bench.sh"
say '==== objnode bench: node speed, today'"'"'s dylib against objects in MAP_JIT memory ===='
bench_prepare "$objdir/bench"
codesign --force --sign - "$objdir/bench/libgoofi_rt.dylib"
for f in "$objdir"/bench/lib/*.dylib; do codesign --force --sign - "$f"; done
cp "$objdir/bench/objhost-bench" "$objdir/bench/objhost-bench-linker"
cp "$objdir/bench/objhost-bench" "$objdir/bench/objhost-bench-jit"
entitlements objnode-bench-jit allow-jit
codesign --force --sign - --options runtime --entitlements "$out/objnode-bench-jit.plist" "$objdir/bench/objhost-bench-jit" || say 'codesign refused the bench host'
sysctl -n machdep.cpu.brand_string hw.ncpu 2>&1 | tr '\n' ' '
echo
benchstart=$(date +%s)
for name in jit linker; do bench_run "$objdir/bench" "$objdir/bench/objhost-bench-$name"; done
say "objnode bench: the rows took $(($(date +%s) - benchstart)) s"
# ==== END node speed bench (round 4, agent R) ====

# ---- r13/W begin: the parity driver, the case list of the loader probe, beside the cases above ----
source "$here/objnode/mac/parity-fragment.sh"
# ---- r13/W end ----
