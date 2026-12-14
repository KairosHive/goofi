#!/bin/bash
# r17/C: the C code of a node's dependencies from an INDEX of the system compiler's objects, on
# Linux and macOS. The Windows side is probe.ps1. A study, not a gate.
#
# The probe copies .github/sac-probe/objnode, applies objnode.patch (the proposed change: the C
# front that answers a compile call from an index, the loader and runtime parts that the objects
# of gcc and cl.exe need, `objhost xbench`, five more C libraries in the C bundle) to the copy,
# builds the host and the runtime, and builds the C bundle (deps/cbundle: zstd, soxr, libdeflate,
# lz4, bzip2, oniguruma, zlib) in several forms. `objhost xbench` times the forms in one process, one
# call of each per round, the order rotated each round, against the first form: today's library.
# A control form is the same library with 5 % more work (input n+1 of n = 20): a ratio is believed
# only when the control reads 1.04 to 1.06 in the same run. lib2 is a copy of the library file
# (A/A: 1.00).
#
# Forms:
#   lib          today's form: plain cargo, the runner's own C compiler (`cc`) and linker
#   lib2         a copy of the same library file
#   lib-link2    today's form, linked a second way by the same system linker (rustc's
#                `-C link-dead-code`: no section is dropped). The C objects are the same bytes
#                (members.py); the places of the functions in the library differ. It shows how
#                much the place of the same code alone moves a row on this machine.
#   lib-pin      macOS: today's form with the oldest macOS that the index is recorded for
#   record       THE RELEASE: wrapped cargo, goofi-cc with OBJHOST_CC_RECORD: each compile call
#                goes to the runner's `cc`, and its answer goes into the index
#   obj-index    THE USER'S PC: wrapped cargo in another directory, a copy of the registry at
#                another path, goofi-cc with the index alone: no C compiler, linker or archiver
#                on PATH, a miss is refused. The objects are linked in memory.
#   obj-zig      the rule of round 11 for contrast: goofi-cc with no index, the bundled zig
#   obj-zig-cpu  obj-zig with `-mcpu=native`: a setting of zig, the processor of this machine
#   obj-mixed    the index without its soxr-sys package, a miss goes to zig: soxr from zig and
#                the other libraries from the index in one node
#   miss-*       what answers a call that the index does not hold (CFLAGS=-DGOOFI_PROBE=1 makes
#                every compile call one): refuse, system, zig (a second build)
# Environment (for a run outside CI): CS_WORK the work directory; CS_TREE a tree that has the
# patch already; CS_ZIG a zig program already unpacked; CS_HOST_CARGO a cargo argument for the
# host build (`--offline`); CS_RUNS, CS_ROUNDS.
set -u

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
w="${CS_WORK:-${RUNNER_TEMP:?RUNNER_TEMP is not set: this script runs on a CI runner}/cs}"
on="$w/objnode"
bin="$w/bin"
runs="${CS_RUNS:-5}"
# The hosted Mac is a noisy virtual machine: more rounds there, and the ratio of minimums.
case "$(uname -s)" in Darwin) rounds="${CS_ROUNDS:-21}" ;; *) rounds="${CS_ROUNDS:-11}" ;; esac
grant=environment,time,stdio
# libdeflate reads the processor's features from `/proc/self/auxv` on AArch64 Linux (`open`,
# `read`, `close`): the C bundle asks for `files` there, whichever compiler made its objects.
[ "$(uname -s)-$(uname -m)" = Linux-aarch64 ] && grant=environment,time,stdio,files

say() { printf '%s\n' "$*"; }

# clean <name>...: remove what a build left in the work directory, by name.
clean() {
    local n
    for n in "$@"; do
        [ -e "${w:?}/${n:?}" ] && chmod -R u+w "$w/$n"
        rm -rf "${w:?}/${n:?}"
    done
}

pin=()
hide=()
case "$(uname -s)" in
    Darwin)
        ext=dylib
        sha() { shasum -a 256 "$1" | cut -d' ' -f1; }
        cpu="$(sysctl -n machdep.cpu.brand_string), $(sysctl -n hw.ncpu) processors"
        # cargo's `cc` crate takes the oldest macOS from this variable, else from the SDK of the
        # machine. The release and the user's PC must make the same call: goofi sets it.
        case "$(uname -m)" in arm64) pin=(MACOSX_DEPLOYMENT_TARGET=11.0) ;; *) pin=(MACOSX_DEPLOYMENT_TARGET=10.12) ;; esac
        # The user's PC has no developer tools: a build that asks for them fails.
        hide=(DEVELOPER_DIR=/nonexistent SDKROOT=/nonexistent)
        ;;
    *)
        ext=so
        sha() { sha256sum "$1" | cut -d' ' -f1; }
        cpu="$(lscpu | sed -n 's/^Model name: *//p' | head -1), $(nproc) processors, $(lscpu | sed -n 's/^Hypervisor vendor: *//p')"
        ;;
esac
# The ziglang 0.17.1 wheels on PyPI: file, SHA-256 (read from PyPI's JSON and checked by download).
pypi=https://files.pythonhosted.org/packages
case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) whl=$pypi/59/e3/2a34676370a11c36b7cd04ffb2439c1089c0530cf4b01408c77cf7f8d9c3/ziglang-0.17.1-py3-none-manylinux_2_12_x86_64.manylinux2010_x86_64.musllinux_1_1_x86_64.whl
        zpin=ea6cc5d87b033cf0aedfbc8f9549a908cae6c50ac31f1698188fa48a74524b54 ;;
    Linux-aarch64) whl=$pypi/91/72/bb7c4f098ba3e535fa2ebefd9f26327ba63fb0672562959255cb5dd37aff/ziglang-0.17.1-py3-none-manylinux_2_17_aarch64.manylinux2014_aarch64.musllinux_1_1_aarch64.whl
        zpin=b7c5f02fccd40f89b999ee16a1f5ddced56e6182370f8affe494bcf8a28cf07e ;;
    Darwin-arm64) whl=$pypi/ea/e1/4a9a97324fcf2d292c14a2e0121ea0df86c01d0c307ea24fa35aebaccd15/ziglang-0.17.1-py3-none-macosx_13_0_arm64.whl
        zpin=09953b6af7f64168b915180a42774f520f92d86ef6331b28e33915c7e1f0bb23 ;;
    Darwin-x86_64) whl=$pypi/17/f6/f4dfc8cf0e510980fda251a8edf99823b9446f5d7a2a6a24801e55e09c28/ziglang-0.17.1-py3-none-macosx_13_0_x86_64.whl
        zpin=4e0b4b9c02b8d0d220e9948010f860b62ff11d96abb39762eca5fa2ef3f7bc97 ;;
    *) say "no zig wheel is pinned for $(uname -s)-$(uname -m)"; exit 1 ;;
esac

prep() {
    mkdir -p "$w" "$bin" "$w/sdk" "$w/pm" "$w/dl"
    say "machine: $cpu; $(uname -srm)"
    say "the runner's C compiler: $(command -v cc) :: $(cc --version 2>&1 | head -1)"
    clean objnode
    if [ -n "${CS_TREE:-}" ]; then
        cp -R "$CS_TREE" "$on"
        say "tree: a copy of $CS_TREE (it has the patch)"
    else
        cp -R "$root/.github/sac-probe/objnode" "$on"
        (cd "$on" && git apply --whitespace=nowarn "$here/objnode.patch" 2>&1 | sed 's/^/    /')
        say "patch: git apply objnode.patch exit=${PIPESTATUS[0]}"
    fi
    clean objnode/win/target objnode/objload/target objnode/bench/target
    if [ -n "${CS_ZIG:-}" ]; then
        zig="$CS_ZIG"
    else
        curl -fsSL -o "$w/dl/zig.whl" "$whl"
        got="$(sha "$w/dl/zig.whl")"
        say "zig wheel: $(wc -c <"$w/dl/zig.whl" | tr -d ' ') bytes, SHA-256 $got, pinned $zpin"
        [ "$got" = "$zpin" ] || { say 'zig wheel: the SHA-256 differs'; exit 1; }
        mkdir -p "$w/zigtree"
        unzip -q -o "$w/dl/zig.whl" -d "$w/zigtree"
        zig="$w/zigtree/ziglang/zig"
        chmod +x "$zig"
    fi
    say "zig: $("$zig" version) at $zig"
    local t=$SECONDS
    # shellcheck disable=SC2086
    CARGO_TARGET_DIR="$w/t" RUSTC_BOOTSTRAP=1 cargo build --release ${CS_HOST_CARGO:-} --manifest-path "$on/win/Cargo.toml" >"$w/build.log" 2>&1
    local code=$?
    say "host and runtime: cargo exit=$code in $((SECONDS - t)) s"
    [ "$code" = 0 ] || { tail -30 "$w/build.log"; exit 1; }
    cp "$w/t/release/objhost" "$bin/"
    cp "$w/t/release/libprobe_rt.$ext" "$bin/"
    find "$w/t" -name 'libprobe_sdk-*.rlib' -exec cp {} "$w/sdk/" \;
    [ "$ext" = dylib ] && codesign --force --sign - "$bin/libprobe_rt.dylib"
    for n in goofi-cc goofi-c++ goofi-ar; do ln -f "$bin/objhost" "$bin/$n"; done
    h="$bin/objhost"
    rt="$bin/libprobe_rt.$ext"
    sdk="$(ls "$w"/sdk/libprobe_sdk-*.rlib | head -1)"
    sysroot="$(rustc --print sysroot)"
    triple="$(rustc -vV | sed -n 's/^host: //p')"
    say "rustc: $(rustc -V); host $triple"
    CARGO_HOME="$w/home" cargo fetch --locked --manifest-path "$on/deps/cbundle/Cargo.toml" >"$w/fetch.log" 2>&1
    say "fetch cbundle: exit=$?"
    # A PATH with no C compiler, linker or archiver: the toolchain's bin and nothing else.
    nocpath="$sysroot/bin"
    # The PATH of the release machine: the runner's own C compiler is on it.
    syspath="$sysroot/bin:/usr/bin:/bin"
}

report() {
    local name="$1" code="$2" t="$3"
    say "[build $name] cargo exit=$code in $((SECONDS - t)) s; goofi-cc calls: $(cut -d' ' -f1 "$w/$name.cc.log" 2>/dev/null | sort | uniq -c | tr -s ' ' | tr '\n' ',')"
}

# wrapped <name> <cargo home> <PATH> [VAR=value...]: wrapped cargo with goofi-cc, goofi-c++ and
# goofi-ar: nothing links, the node's objects go to `$w/<name>-node`.
wrapped() {
    local name="$1" home="$2" path="$3" t=$SECONDS
    shift 3
    # CS_KEEP: a build after another in the same directory.
    [ -n "${CS_KEEP:-}" ] || clean "$name" "$name-node" "$name.cc.log"
    rm -f "$w/$name.cc.log".*.miss
    env -i PATH="$path" HOME="$HOME" CARGO_HOME="$home" RUSTC_WRAPPER="$h" OBJHOST_WRAP_RT="$rt" OBJHOST_WRAP_SDK="$sdk" OBJHOST_WRAP_PM="$w/pm" \
        CARGO_TARGET_DIR="$w/$name" OBJHOST_WRAP_NODE="$w/$name-node" OBJHOST_WRAP_LOG="$w/$name.wrap.log" \
        CC="$bin/goofi-cc" CXX="$bin/goofi-c++" AR="$bin/goofi-ar" OBJHOST_CC_LOG="$w/$name.cc.log" ${pin[@]+"${pin[@]}"} "$@" \
        "$sysroot/bin/cargo" build --release --offline --locked --features more --keep-going --manifest-path "$on/deps/cbundle/Cargo.toml" >"$w/$name.log" 2>&1
    report "$name" $? "$t"
}

# Plain cargo and the system linker: a library (`$w/$name/release/libprobe_cbundle.$ext`).
# After the name: VAR=value for the build's environment.
build_lib() {
    local name="$1" t=$SECONDS
    shift
    clean "$name" "$name.cc.log"
    env -i HOME="$HOME" PATH="$syspath" CARGO_HOME="$w/home" CARGO_TARGET_DIR="$w/$name" "$@" \
        "$sysroot/bin/cargo" build --release --offline --locked --features more --manifest-path "$on/deps/cbundle/Cargo.toml" >"$w/$name.log" 2>&1
    report "$name" $? "$t"
}

# What the front said to the person whose build was refused: the first lines, each once.
refusal() {
    grep -o 'goofi cc: .*' "$w/$1.log" | sed -e "s|$w|<work>|g" | awk -v n="${2:-3}" '!seen[$0]++ && c++ < n { print "    " $0 }'
}

# xbench <row> <input> <control input>: the forms that exist, five runs.
xbench() {
    local row="$1" in="$2" control="$3" list i out code
    list=("lib=lib:$w/lib/release/libprobe_cbundle.$ext" "control=lib:$w/lib/release/libprobe_cbundle.$ext@$control" "lib2=lib:$w/lib2.$ext")
    [ -f "$w/lib-link2/release/libprobe_cbundle.$ext" ] && list+=("lib-link2=lib:$w/lib-link2/release/libprobe_cbundle.$ext")
    [ -f "$w/lib-pin/release/libprobe_cbundle.$ext" ] && list+=("lib-pin=lib:$w/lib-pin/release/libprobe_cbundle.$ext")
    [ -f "$w/away/obj-index-node/deps.list" ] && list+=("obj-index=obj:$w/away/obj-index-node")
    [ -f "$w/obj-zig-node/deps.list" ] && list+=("obj-zig=obj:$w/obj-zig-node")
    [ -f "$w/obj-zig-cpu-node/deps.list" ] && list+=("obj-zig-cpu=obj:$w/obj-zig-cpu-node")
    [ -f "$w/away/obj-mixed-node/deps.list" ] && list+=("obj-mixed=obj:$w/away/obj-mixed-node")
    for i in $(seq 1 "$runs"); do
        out="$("$h" xbench - "$grant" "$rt" "$in" "$rounds" "${list[@]}" 2>&1)"
        code=$?
        say "[xbench $row run $i] exit=$code :: $(printf '%s' "$out" | tr '\n' ' ' | sed "s|$w|<work>|g")"
    done
}

# five <label> <command>...: five runs, each distinct answer with its count.
five() {
    local label="$1" i out code
    shift
    for i in 1 2 3 4 5; do
        out="$("$@" 2>&1)"
        code=$?
        printf 'exit=%s :: %s\n' "$code" "$(printf '%s' "$out" | tr '\n' ' ' | sed "s|$w|<work>|g")"
    done | sort | uniq -c | sed "s|^ *\([0-9]*\) |[$label] x\1 |"
}

prep
build_lib lib
cp "$w/lib/release/libprobe_cbundle.$ext" "$w/lib2.$ext"
build_lib lib-link2 RUSTFLAGS='-C link-dead-code'
for a in $(find "$w/lib-link2/release/build" -name 'lib*.a' | sort); do
    b="$(find "$w/lib/release/build" -name "$(basename "$a")" | head -1)"
    [ -n "$b" ] && say "[objects $(basename "$a")] lib-link2 against lib: $(python3 -I "$here/members.py" "$a" "$b")"
done
[ "$ext" = dylib ] && build_lib lib-pin "${pin[@]}"

say '==== the release: record with the system compiler ===='
clean index
wrapped record "$w/home" "$syspath" OBJHOST_CC_INDEX="$w/index" OBJHOST_CC_RECORD=1
[ -f "$w/record-node/deps.list" ] || { tail -30 "$w/record.log"; refusal record 10; }
ix="$w/index/$triple"
say "[index] compiler: $(tr '\n' ' ' <"$ix/compiler" 2>/dev/null)"
say "[index] $(ls "$ix/calls" 2>/dev/null | wc -l | tr -d ' ') calls, $(ls "$ix/answers" 2>/dev/null | wc -l | tr -d ' ') answers, $(ls "$ix/packages" 2>/dev/null | tr '\n' ' ')"
say "[index] $(find "$w/index" -type f | wc -l | tr -d ' ') files, $(find "$w/index" -type f -exec cat {} + | wc -c | tr -d ' ') bytes; as tar.gz $(tar -cf - -C "$w" index | gzip -9 | wc -c | tr -d ' ') bytes$(command -v xz >/dev/null && printf '; as tar.xz %s bytes' "$(tar -cf - -C "$w" index | xz -9 | wc -c | tr -d ' ')")"
# One line per package: its recorded calls and the bytes of the files they wrote.
grep '^record ' "$w/record.cc.log" | awk '{ n[$3]++; for (i = 1; i <= NF; i++) if ($i == "bytes") b[$3] += $(i - 1) } END { for (p in n) printf "[index] %s: %d calls recorded, %d bytes of output\n", p, n[p], b[p] }' | sort
say "[index] calls with no portable answer: $(grep -c '^unportable ' "$w/record.cc.log")"
grep '^unportable ' "$w/record.cc.log" | sed "s|$w|<work>|g" | head -5 | sed 's/^/    /'

say '==== the user: the index alone, in another place, with no compiler ===='
clean away
mkdir -p "$w/away"
cp -R "$w/home" "$w/away/home"
cp -R "$w/index" "$w/away/index"
chmod -R a-w "$w/away/index"
wrapped away/obj-index "$w/away/home" "$nocpath" ${hide[@]+"${hide[@]}"} OBJHOST_CC_INDEX="$w/away/index"
[ -f "$w/away/obj-index-node/deps.list" ] || { tail -30 "$w/away/obj-index.log"; refusal away/obj-index 10; }
say "[obj-index] hits by package: $(grep '^hit ' "$w/away/obj-index.cc.log" | cut -d' ' -f3 | sort | uniq -c | tr -s ' ' | tr '\n' ',')"
say "[obj-index] programs on its PATH: $(ls "$nocpath" | tr '\n' ' ')"
for t in 0 1 3 14; do
    five "obj-index: grant $grant, test $t" "$h" sys - "$grant" "$rt" "$w/away/obj-index-node" "$t"
done
five 'obj-index: BROKEN grant time,stdio' "$h" sys - time,stdio "$rt" "$w/away/obj-index-node" 0

say '==== the answers: the index objects against the library of the system compiler ===='
lib="$w/lib/release/libprobe_cbundle.$ext"
[ "$ext" = dylib ] && lib="$w/lib-pin/release/libprobe_cbundle.$ext"
five 'ccompare: test 6 (the whole soxr output), bound 0' "$h" ccompare - "$grant" "$rt" "$w/away/obj-index-node" "$lib" 6 0
five 'ccompare: test 0 (zstd: integers), bound 0' "$h" ccompare - "$grant" "$rt" "$w/away/obj-index-node" "$lib" 0 0
# The objects themselves: each member of each C archive of the library build against the members
# of the same archive of the index build, by SHA-256.
for a in $(find "$w/away/obj-index/release/build" -name 'lib*.a' | sort); do
    name="$(basename "$a")"
    for other in lib lib-pin; do
        b="$(find "$w/$other/release/build" -name "$name" 2>/dev/null | head -1)"
        [ -n "$b" ] && say "[objects $name] index build against $other: $(python3 -I "$here/members.py" "$a" "$b")"
    done
done

say '==== the key: one compile call, asked again with one thing changed ===='
# One package as cargo gives it to a build script: its directory and OUT_DIR. `ask <place>
# <define> [VAR=value...]` is one compile call of the front in that place.
key="$w/key"
clean key keyindex key.cc.log
mkdir -p "$key/release/crate/src" "$key/release/crate/include" "$key/release/out"
printf '#include "k.h"\n#include <stdint.h>\nint32_t k(int32_t x) { return x * K_MUL + MODE; }\n' >"$key/release/crate/src/k.c"
printf '#define K_MUL 3\n' >"$key/release/crate/include/k.h"
ask() {
    local place="$key/$1" define="$2"
    shift 2
    (cd "$place/crate" && env -i PATH="$nocpath" OUT_DIR="$place/out" CARGO_MANIFEST_DIR="$place/crate" CARGO_PKG_NAME=ckey CARGO_PKG_VERSION=0.1.0 \
        OBJHOST_CC_INDEX="$w/keyindex" OBJHOST_CC_LOG="$w/key.cc.log" "$@" "$bin/goofi-cc" -O2 "$define" -I include -c src/k.c -o "$place/out/k.o" 2>&1
        code=$?
        [ "$code" = 0 ] && printf 'k.o sha256 %s' "$(sha "$place/out/k.o")"
        exit "$code")
}
say "[key] record: $(ask release -DMODE=1 PATH="$syspath" OBJHOST_CC_RECORD=1) exit=$?"
# A response file: the arguments it holds are a part of the question.
printf -- '-DMODE=1\n' >"$key/release/crate/k.rsp"
say "[key] record with a response file: $(ask release @k.rsp PATH="$syspath" OBJHOST_CC_RECORD=1) exit=$?"
for v in same define header source shadow rsp; do
    mkdir -p "$key/$v"
    cp -R "$key/release/crate" "$key/$v/crate"
    mkdir -p "$key/$v/out"
done
printf '#define K_MUL 4\n' >"$key/header/crate/include/k.h"
printf '\n' >>"$key/source/crate/src/k.c"
# A quoted include looks beside the file that includes first: this file is before include/k.h.
printf '#define K_MUL 5\n' >"$key/shadow/crate/src/k.h"
printf -- '-DMODE=2\n' >"$key/rsp/crate/k.rsp"
five 'key: the same call in another directory (a hit)' ask same -DMODE=1
five 'key: BROKEN one define changed' ask define -DMODE=2
five 'key: BROKEN one byte of a header changed' ask header -DMODE=1
five 'key: BROKEN one byte of the source changed' ask source -DMODE=1
five 'key: BROKEN a new header before one that the call read' ask shadow -DMODE=1
five 'key: BROKEN a variable through which the compiler takes a search path' ask same -DMODE=1 CPATH=/tmp
five 'key: the same call with a response file (a hit)' ask same @k.rsp
five 'key: BROKEN one byte of a response file changed' ask rsp @k.rsp
say "[key] log: $(cut -d' ' -f1 "$w/key.cc.log" | sort | uniq -c | tr -s ' ' | tr '\n' ',')"

say '==== a call that the index does not hold ===='
frontzig=(OBJHOST_CC_ZIG="$zig" ZIG_GLOBAL_CACHE_DIR="$w/zc" ZIG_LOCAL_CACHE_DIR="$w/zc")
wrapped away/miss-refuse "$w/away/home" "$nocpath" ${hide[@]+"${hide[@]}"} OBJHOST_CC_INDEX="$w/away/index" CFLAGS=-DGOOFI_PROBE=1
say '[miss-refuse] what the person reads:'
refusal away/miss-refuse 3
wrapped away/miss-system "$w/away/home" "$syspath" OBJHOST_CC_INDEX="$w/away/index" OBJHOST_CC_MISS=system CFLAGS=-DGOOFI_PROBE=1
five 'miss-system: test 0' "$h" sys - "$grant" "$rt" "$w/away/miss-system-node" 0
wrapped away/miss-system-none "$w/away/home" "$nocpath" ${hide[@]+"${hide[@]}"} OBJHOST_CC_INDEX="$w/away/index" OBJHOST_CC_MISS=system CFLAGS=-DGOOFI_PROBE=1
say '[miss-system-none] a machine with no compiler, what the person reads:'
refusal away/miss-system-none 2
# zig takes a package from its first call only: the first build names the packages with a miss,
# the build after it compiles them with zig.
clean away/retry
wrapped away/miss-zig "$w/away/home" "$nocpath" ${hide[@]+"${hide[@]}"} OBJHOST_CC_INDEX="$w/away/index" OBJHOST_CC_MISS=zig OBJHOST_CC_RETRY="$w/away/retry" "${frontzig[@]}" CFLAGS=-DGOOFI_PROBE=1
say '[miss-zig] the first build, what the person reads:'
refusal away/miss-zig 1
say "[miss-zig] packages named for the bundled compiler: $(ls "$w/away/retry" 2>/dev/null | tr '\n' ' ')"
CS_KEEP=1 wrapped away/miss-zig "$w/away/home" "$nocpath" ${hide[@]+"${hide[@]}"} OBJHOST_CC_INDEX="$w/away/index" OBJHOST_CC_MISS=zig OBJHOST_CC_RETRY="$w/away/retry" "${frontzig[@]}" CFLAGS=-DGOOFI_PROBE=1
five 'miss-zig: the build after it, test 0' "$h" sys - "$grant" "$rt" "$w/away/miss-zig-node" 0
five 'miss-zig: the build after it, test 1' "$h" sys - "$grant" "$rt" "$w/away/miss-zig-node" 1
# A package that the index does not know: every call of it goes to zig, the family probes too.
cp -R "$w/index" "$w/away/index-nosoxr"
rm -f "$w/away/index-nosoxr"/*/packages/soxr-sys-*
wrapped away/obj-mixed "$w/away/home" "$nocpath" ${hide[@]+"${hide[@]}"} OBJHOST_CC_INDEX="$w/away/index-nosoxr" OBJHOST_CC_MISS=zig "${frontzig[@]}"
say "[obj-mixed] zig calls: $(grep -c '^zig ' "$w/away/obj-mixed.cc.log"); hits by package: $(grep '^hit ' "$w/away/obj-mixed.cc.log" | cut -d' ' -f3 | sort | uniq -c | tr -s ' ' | tr '\n' ',')"
for t in 0 1; do
    five "obj-mixed: test $t" "$h" sys - "$grant" "$rt" "$w/away/obj-mixed-node" "$t"
done

say '==== the rule of round 11 for contrast: the bundled zig alone ===='
wrapped obj-zig "$w/home" "$nocpath" ${hide[@]+"${hide[@]}"} OBJHOST_CC_MISS=zig "${frontzig[@]}"
for t in 0 1; do
    five "obj-zig: test $t" "$h" sys - "$grant" "$rt" "$w/obj-zig-node" "$t"
done
# A setting of zig, for the question "can zig be configured to be faster": the processor of
# this machine in place of the baseline of the target. The objects are for this machine only.
wrapped obj-zig-cpu "$w/home" "$nocpath" ${hide[@]+"${hide[@]}"} OBJHOST_CC_MISS=zig "${frontzig[@]}" CFLAGS=-mcpu=native
for t in 0 1; do
    five "obj-zig-cpu: test $t" "$h" sys - "$grant" "$rt" "$w/obj-zig-cpu-node" "$t"
done

say '==== the rows ===='
xbench 'zstd 4,20 (control 4,21)' 4,20 4,21
xbench 'soxr 5,20 (control 5,21)' 5,20 5,21
xbench 'libdeflate checksums 9,20 (control 9,21)' 9,20 9,21
xbench 'libdeflate 10,20 (control 10,21)' 10,20 10,21
xbench 'lz4 small blocks 11,20 (control 11,21)' 11,20 11,21
xbench 'oniguruma 12,20 (control 12,21)' 12,20 12,21
xbench 'zlib 13,20 (control 13,21)' 13,20 13,21
xbench 'bzip2 14,20 (control 14,21)' 14,20 14,21
say 'probe: done'
