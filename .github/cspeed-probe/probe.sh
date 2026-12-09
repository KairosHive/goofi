#!/bin/bash
# r11/W: the C code of a node's dependencies on Linux and macOS: ONE rule, the bundled zig.
# The Windows side is probe.ps1. A study, not a gate.
#
# The probe copies .github/sac-probe/objnode, applies objnode.patch (the proposed change: the C
# front with one rule) and probe.patch (probe tooling: `objhost xbench`, inputs 7 and 8 of the C
# bundle) to the copy, builds the host and the runtime, and builds the C bundle (deps/cbundle:
# zstd-sys and soxr-sys) in several forms. `objhost xbench` times the forms in one process, one
# call of each per round, the order rotated each round, against the first form: today's library.
# Every line is a ratio of medians (and of minimums) to that library. A control form is the same
# library with 5 % more work (input n+1 of n = 20): a ratio is believed only when the control
# reads 1.03 to 1.07 in the same run. lib2 is a copy of the library file (A/A: 1.00).
#
# Forms:
#   lib          today's form: plain cargo, the runner's own C compiler (`cc`) and linker
#   lib2         a copy of the same library file
#   obj-zig      THE RULE: wrapped cargo, goofi-cc (the bundled zig), linked in memory; the build
#                has no C compiler, linker or archiver on PATH
#   lib-zig      plain cargo with CC=goofi-cc: zig's objects in a library the system linker makes
#                (the compiler without the loader)
#   obj-zig-*    the rule with one difference in CFLAGS (see FORMS below): a differential
# Environment (for a run outside CI): CS_WORK the work directory; CS_ZIG a zig program already
# unpacked; CS_HOST_CARGO a cargo argument for the host build (`--offline`); CS_RUNS, CS_ROUNDS;
# CS_FORMS the differential forms to build (names of FORMS), default all.
set -u

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
w="${CS_WORK:-${RUNNER_TEMP:?RUNNER_TEMP is not set: this script runs on a CI runner}/cs}"
on="$w/objnode"
bin="$w/bin"
runs="${CS_RUNS:-5}"
rounds="${CS_ROUNDS:-11}"
grant=environment,time,stdio

say() { printf '%s\n' "$*"; }

case "$(uname -s)" in
    Darwin) ext=dylib; sha() { shasum -a 256 "$1" | cut -d' ' -f1; }; cpu="$(sysctl -n machdep.cpu.brand_string), $(sysctl -n hw.ncpu) processors" ;;
    *) ext=so; sha() { sha256sum "$1" | cut -d' ' -f1; }; cpu="$(lscpu | sed -n 's/^Model name: *//p' | head -1), $(nproc) processors, $(lscpu | sed -n 's/^Hypervisor vendor: *//p')" ;;
esac
# The ziglang 0.17.1 wheels on PyPI: file, SHA-256 (read from PyPI's JSON and checked by download).
pypi=https://files.pythonhosted.org/packages
case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) whl=$pypi/59/e3/2a34676370a11c36b7cd04ffb2439c1089c0530cf4b01408c77cf7f8d9c3/ziglang-0.17.1-py3-none-manylinux_2_12_x86_64.manylinux2010_x86_64.musllinux_1_1_x86_64.whl
        pin=ea6cc5d87b033cf0aedfbc8f9549a908cae6c50ac31f1698188fa48a74524b54 ;;
    Linux-aarch64) whl=$pypi/91/72/bb7c4f098ba3e535fa2ebefd9f26327ba63fb0672562959255cb5dd37aff/ziglang-0.17.1-py3-none-manylinux_2_17_aarch64.manylinux2014_aarch64.musllinux_1_1_aarch64.whl
        pin=b7c5f02fccd40f89b999ee16a1f5ddced56e6182370f8affe494bcf8a28cf07e ;;
    Darwin-arm64) whl=$pypi/ea/e1/4a9a97324fcf2d292c14a2e0121ea0df86c01d0c307ea24fa35aebaccd15/ziglang-0.17.1-py3-none-macosx_13_0_arm64.whl
        pin=09953b6af7f64168b915180a42774f520f92d86ef6331b28e33915c7e1f0bb23 ;;
    Darwin-x86_64) whl=$pypi/17/f6/f4dfc8cf0e510980fda251a8edf99823b9446f5d7a2a6a24801e55e09c28/ziglang-0.17.1-py3-none-macosx_13_0_x86_64.whl
        pin=4e0b4b9c02b8d0d220e9948010f860b62ff11d96abb39762eca5fa2ef3f7bc97 ;;
    *) say "no zig wheel is pinned for $(uname -s)-$(uname -m)"; exit 1 ;;
esac

# The differential forms: name, then what CFLAGS holds (cargo's `cc` crate puts CFLAGS after its
# own flags, for every compiler).
FORMS=(
    'obj-zig-o3|-Xclang -O3'
    'obj-zig-nofp|-fomit-frame-pointer'
    'obj-zig-o3nofp|-Xclang -O3 -fomit-frame-pointer'
)

prep() {
    mkdir -p "$w" "$bin" "$w/sdk" "$w/pm" "$w/dl"
    say "machine: $cpu; $(uname -srm)"
    say "the runner's C compiler: $(command -v cc) :: $(cc --version 2>&1 | head -1)"
    rm -rf "$on"
    cp -R "$root/.github/sac-probe/objnode" "$on"
    rm -rf "$on/win/target" "$on/objload/target"
    for p in objnode.patch probe.patch; do
        (cd "$on" && git apply --whitespace=nowarn "$here/$p" 2>&1 | sed 's/^/    /')
        say "patch: git apply $p exit=${PIPESTATUS[0]}"
    done
    if [ -n "${CS_ZIG:-}" ]; then
        zig="$CS_ZIG"
    else
        curl -fsSL -o "$w/dl/zig.whl" "$whl"
        got="$(sha "$w/dl/zig.whl")"
        say "zig wheel: $(wc -c <"$w/dl/zig.whl" | tr -d ' ') bytes, SHA-256 $got, pinned $pin"
        [ "$got" = "$pin" ] || { say 'zig wheel: the SHA-256 differs'; exit 1; }
        mkdir -p "$w/zigtree"
        unzip -q -o "$w/dl/zig.whl" -d "$w/zigtree"
        zig="$w/zigtree/ziglang/zig"
        chmod +x "$zig"
    fi
    say "zig: $("$zig" version) at $zig; unpacked $(du -sk "$(dirname "$zig")" | cut -f1) KiB"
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
    ln -f "$bin/objhost" "$bin/goofi-cc"
    ln -f "$bin/objhost" "$bin/goofi-c++"
    h="$bin/objhost"
    rt="$bin/libprobe_rt.$ext"
    sdk="$(ls "$w"/sdk/libprobe_sdk-*.rlib | head -1)"
    sysroot="$(rustc --print sysroot)"
    triple="$(rustc -vV | sed -n 's/^host: //p')"
    say "rustc: $(rustc -V); host $triple"
    for b in cbundle scriptbundle; do
        CARGO_HOME="$w/home" cargo fetch --locked --manifest-path "$on/deps/$b/Cargo.toml" >"$w/fetch-$b.log" 2>&1
        say "fetch $b: exit=$?"
    done
    # A PATH with no C compiler, linker or archiver: the toolchain's bin and nothing else.
    nocpath="$sysroot/bin"
    wrapenv=(HOME="$HOME" CARGO_HOME="$w/home" DEVELOPER_DIR=/nonexistent SDKROOT=/nonexistent RUSTC_WRAPPER="$h"
        OBJHOST_WRAP_RT="$rt" OBJHOST_WRAP_SDK="$sdk" OBJHOST_WRAP_PM="$w/pm")
}

# The front's environment for build `$1`, in `front`.
frontenv() {
    front=(CC="$bin/goofi-cc" CXX="$bin/goofi-c++" OBJHOST_CC_ZIG="$zig" OBJHOST_CC_LOG="$w/$1.cc.log"
        ZIG_GLOBAL_CACHE_DIR="$w/$1-zc" ZIG_LOCAL_CACHE_DIR="$w/$1-zc")
}

report() {
    local name="$1" code="$2" t="$3"
    say "[build $name] cargo exit=$code in $((SECONDS - t)) s; goofi-cc calls: $(cut -d' ' -f1 "$w/$name.cc.log" 2>/dev/null | sort | uniq -c | tr -s ' ' | tr '\n' ',')"
    [ "$code" = 0 ] || grep -E 'error|refused|REFUSED|warning: (zstd|soxr)' "$w/$name.log" | head -25 | sed 's/^/    /'
}

# Wrapped cargo: objects linked in memory (`$w/$name-node`). `$2`: CFLAGS. `$3`: the bundle.
# `$4`: `trace` puts a script before goofi-cc that writes each command line to `$w/$name.trace`.
build_obj() {
    local name="$1" bundle="${3:-cbundle}" t=$SECONDS front cflags=()
    [ -n "${2:-}" ] && cflags=(CFLAGS="$2")
    rm -rf "$w/$name" "$w/$name-node" "$w/$name-zc" "$w/$name.cc.log"
    frontenv "$name"
    if [ "${4:-}" = trace ]; then
        printf '#!/bin/sh\necho "$@" >>"%s"\nexec "%s" "$@"\n' "$w/$name.trace" "$bin/goofi-cc" >"$w/trace-zig"
        chmod +x "$w/trace-zig"
        rm -f "$w/$name.trace"
        front[0]="CC=$w/trace-zig"
    fi
    env -i PATH="$nocpath" "${wrapenv[@]}" CARGO_TARGET_DIR="$w/$name" OBJHOST_WRAP_NODE="$w/$name-node" OBJHOST_WRAP_LOG="$w/$name.wrap.log" \
        "${front[@]}" AR="$zig ar" ${cflags[@]+"${cflags[@]}"} \
        "$sysroot/bin/cargo" build --release --offline --locked --manifest-path "$on/deps/$bundle/Cargo.toml" >"$w/$name.log" 2>&1
    report "$name" $? "$t"
}

# Plain cargo and the system linker: a library (`$w/$name/release/libprobe_cbundle.$ext`).
# `$2`: empty (cargo's own choice: the runner's `cc`), `zig` (goofi-cc), `trace` (the runner's
# `cc` behind a script that writes each command line to `$w/$name.trace`), or a program.
build_lib() {
    local name="$1" cc="${2:-}" t=$SECONDS front=()
    rm -rf "$w/$name" "$w/$name-zc" "$w/$name.cc.log"
    if [ "$cc" = zig ]; then
        frontenv "$name"
    elif [ "$cc" = trace ]; then
        printf '#!/bin/sh\necho "$@" >>"%s"\nexec cc "$@"\n' "$w/$name.trace" >"$w/trace-cc"
        chmod +x "$w/trace-cc"
        rm -f "$w/$name.trace"
        front=(CC="$w/trace-cc")
    elif [ -n "$cc" ]; then
        front=(CC="$cc")
    fi
    env -i HOME="$HOME" PATH="$sysroot/bin:/usr/bin:/bin" CARGO_HOME="$w/home" CARGO_TARGET_DIR="$w/$name" ${front[@]+"${front[@]}"} \
        "$sysroot/bin/cargo" build --release --offline --locked --manifest-path "$on/deps/cbundle/Cargo.toml" >"$w/$name.log" 2>&1
    report "$name" $? "$t"
}

# xbench <row> <input> <control input> <form>...
xbench() {
    local row="$1" in="$2" control="$3" list f i
    shift 3
    list=("lib=lib:$w/lib/release/libprobe_cbundle.$ext" "control=lib:$w/lib/release/libprobe_cbundle.$ext@$control" "lib2=lib:$w/lib2.$ext")
    for f in "$@"; do
        case "$f" in
            obj*) [ -f "$w/$f-node/deps.list" ] && list+=("$f=obj:$w/$f-node") ;;
            *) [ -f "$w/$f/release/libprobe_cbundle.$ext" ] && list+=("$f=lib:$w/$f/release/libprobe_cbundle.$ext") ;;
        esac
    done
    local out code
    for i in $(seq 1 "$runs"); do
        out="$("$h" xbench - "$grant" "$rt" "$in" "$rounds" "${list[@]}" 2>&1)"
        code=$?
        say "[xbench $row run $i] exit=$code :: $(printf '%s' "$out" | tr '\n' ' ')"
    done
}

# five <label> <command>...: five runs, each distinct answer with its count.
five() {
    local label="$1" i out code
    shift
    for i in 1 2 3 4 5; do
        out="$("$@" 2>&1)"
        code=$?
        printf 'exit=%s :: %s\n' "$code" "$(printf '%s' "$out" | tr '\n' ' ')"
    done | sort | uniq -c | sed "s|^ *\([0-9]*\) |[$label] x\1 |"
}

# The cc1 line of one compile: `$1` a label, then the command.
cc1() {
    local label="$1"
    shift
    say "[cc1 $label] driver: $*"
    say "[cc1 $label] $("$@" 2>&1 | grep -E -- '(^| |/)cc1"? |-cc1' | head -1)"
}

prep
build_lib lib
cp "$w/lib/release/libprobe_cbundle.$ext" "$w/lib2.$ext"
build_obj obj-zig
build_lib lib-zig zig
forms=(obj-zig lib-zig)
# A reference on Linux: today's library by the runner's clang (clang without zig's choices).
if [ "$ext" = so ] && command -v clang >/dev/null; then
    say "the runner's clang: $(clang --version | head -1)"
    build_lib lib-clang "$(command -v clang)"
    forms+=(lib-clang)
fi
for form in "${FORMS[@]}"; do
    name="${form%%|*}"
    case " ${CS_FORMS-all} " in *" all "* | *" $name "*) ;; *) continue ;; esac
    build_obj "$name" "${form#*|}"
    forms+=("$name")
done
for f in "${forms[@]}"; do
    [ -d "$w/$f-node" ] && say "[node $f] $(find "$w/$f-node" -type f | wc -l | tr -d ' ') files, $(cat "$w/$f-node"/*.o 2>/dev/null | wc -c | tr -d ' ') bytes of node objects"
done

# The study bundles with the one rule: they build and answer.
say '==== the study bundles with the one rule ===='
for t in 0 1 3; do
    five "cbundle: grant $grant, test $t" "$h" sys - "$grant" "$rt" "$w/obj-zig-node" "$t"
done
five 'cbundle: BROKEN grant time,stdio' "$h" sys - time,stdio "$rt" "$w/obj-zig-node" 0
five 'goofi-cc: BROKEN asked to link' env OBJHOST_CC_ZIG="$zig" "$bin/goofi-cc" -o "$w/linked" "$on/deps/ckernel/ckernel.c"
five 'goofi-cc: BROKEN a target with no header set' env OBJHOST_CC_ZIG="$zig" "$bin/goofi-cc" --target=riscv64gc-unknown-linux-gnu -c "$on/deps/ckernel/ckernel.c" -o "$w/riscv.o"
# The C kernel: one C file with no header (one goofi-cc call), its Rust side (an rlib), the node.
ck="$w/ck"
rm -rf "$ck" "$ck-rlib" "$ck-zc"
mkdir -p "$ck" "$ck-rlib"
unwind=()
[ "$ext" = dylib ] && unwind=(-C llvm-args=--emit-dwarf-unwind=always)
tag="$("$h" tag "$rt")"
sed -e "s/probe_rt_tag_BUILD/$tag/" -e "s|#\[path = \"\([^/]\)|#[path = \"$on/deps/ckernel/\1|" "$on/deps/ckernel/ckernel_wrap.rs" >"$w/ck.wrap.rs"
ckenv=(env -i HOME="$HOME" PATH="$nocpath" DEVELOPER_DIR=/nonexistent SDKROOT=/nonexistent RUSTC_BOOTSTRAP=1)
"${ckenv[@]}" "$sysroot/bin/rustc" --edition 2021 --crate-name ckernel --crate-type rlib --emit=link -C opt-level=3 -C codegen-units=16 -C panic=unwind \
    -C debuginfo=0 -C embed-bitcode=no -C extra-filename=-local ${unwind[@]+"${unwind[@]}"} --out-dir "$ck-rlib" "$on/deps/ckernel/lib.rs"
say "ckernel: one rustc call, the Rust side to an rlib: exit=$?"
"${ckenv[@]}" "$sysroot/bin/rustc" --edition 2021 --crate-name ck --crate-type cdylib --emit=obj -C opt-level=3 -C codegen-units=16 -C panic=unwind \
    -C debuginfo=0 ${unwind[@]+"${unwind[@]}"} --extern "probe_sdk=$sdk" -L "dependency=$w/sdk" --extern "ckernel=$ck-rlib/libckernel-local.rlib" -L "dependency=$ck-rlib" \
    --out-dir "$ck" "$w/ck.wrap.rs"
say "ckernel: one rustc call, the node against the rlib: exit=$?"
frontenv ck
five 'ckernel: goofi-cc, the C kernel to one object' env -i PATH="$nocpath" "${front[@]}" "$bin/goofi-cc" "--target=$triple" -O2 -c "$on/deps/ckernel/ckernel.c" -o "$ck/ckernel.o"
cp "$ck-rlib/libckernel-local.rlib" "$ck/"
five 'ckernel: grant none, the C kernel linked in memory' "$h" sys - none "$rt" "$ck"
mkdir -p "$ck-noc"
cp "$ck"/* "$ck-noc/"
rm -f "$ck-noc/ckernel.o"
five "ckernel: BROKEN the node without its C object" "$h" sys - none "$rt" "$ck-noc"
# The bundle with a build script (crossbeam-utils), built with the front in its environment.
build_obj script '' scriptbundle
five 'scriptbundle: the node' "$h" obj "$rt" "$w/script-node"

# The bits: the objects of zig against the library of the runner's compiler.
say '==== the answers: zig objects against the library of the runner'"'"'s compiler ===='
lib="$w/lib/release/libprobe_cbundle.$ext"
five 'ccompare: test 6 (the whole soxr output)' "$h" ccompare - "$grant" "$rt" "$w/obj-zig-node" "$lib" 6
five 'ccompare: test 1 (soxr: count, three samples, the peak)' "$h" ccompare - "$grant" "$rt" "$w/obj-zig-node" "$lib" 1
five 'ccompare: test 0 (zstd: integers)' "$h" ccompare - "$grant" "$rt" "$w/obj-zig-node" "$lib" 0
five 'ccompare: test 6 with bound 0 (ROUNDING then reads DIFFERENT)' "$h" ccompare - "$grant" "$rt" "$w/obj-zig-node" "$lib" 6 0

# The flags of each compiler: what cargo's `cc` crate gives the runner's compiler and the front
# (traced builds), and the cc1 lines for zstd's double-fast strategy (level 3) and soxr's rate
# kernel.
say '==== the compilers ===='
build_lib lib-trace trace
build_obj obj-trace '' cbundle trace
zsrc="$(find "$w/home/registry/src" -path '*zstd-sys-*/zstd/lib/compress/zstd_double_fast.c' | head -1)"
ssrc="$(find "$w/home/registry/src" -path '*soxr-sys-*/src/cr32.c' | head -1)"
say "sources: ${zsrc:-no zstd_double_fast.c} :: ${ssrc:-no cr32.c}"
frontenv cc1
for src in "$zsrc" "$ssrc"; do
    [ -n "$src" ] || continue
    base="$(basename "$src")"
    case "$base" in zstd_*) dir="${src%/zstd/lib/compress/*}" ;; *) dir="${src%/src/*}" ;; esac
    for who in lib obj; do
        line="$(grep -m1 -- "/$base\$" "$w/$who-trace.trace" | sed 's| -o [^ ]*| -o '"$w"'/cc1.o|')"
        if [ "$who" = lib ]; then cmd=(cc); else cmd=(env "${front[@]}" "$bin/goofi-cc"); fi
        say "[cc crate, $who, $base] $line"
        # shellcheck disable=SC2086
        say "[cc1 $who $base] $(cd "$dir" && "${cmd[@]}" -v $line 2>&1 | grep -E -- '/cc1 |-cc1 ' | head -1)"
    done
done
say "[defines zig] $(cd "$w" && printf '' | env "${front[@]}" "$bin/goofi-cc" "--target=$triple" -O3 -dM -E -x c - 2>/dev/null | grep -E '__(LP64|GNUC|GNUC_MINOR|clang_major|OPTIMIZE|SSE2|AVX|ARM_NEON|ARM_FEATURE_FMA|FP_FAST_FMA|GLIBC|ENVIRONMENT_MAC_OS_X_VERSION_MIN_REQUIRED|STDC_VERSION|NO_INLINE|FINITE_MATH_ONLY)__ ' | sort | tr '\n' ';')"
say "[defines cc] $(printf '' | cc -O3 -dM -E -x c - 2>/dev/null | grep -E '__(LP64|GNUC|GNUC_MINOR|clang_major|OPTIMIZE|SSE2|AVX|ARM_NEON|ARM_FEATURE_FMA|FP_FAST_FMA|GLIBC|ENVIRONMENT_MAC_OS_X_VERSION_MIN_REQUIRED|STDC_VERSION|NO_INLINE|FINITE_MATH_ONLY)__ ' | sort | tr '\n' ';')"

say '==== the rows ===='
xbench 'zstd 4,20 (control 4,21)' 4,20 4,21 "${forms[@]}"
xbench 'zstd one context 8,20 (control 8,21)' 8,20 8,21 "${forms[@]}"
xbench 'soxr 5,20 (control 5,21)' 5,20 5,21 "${forms[@]}"
xbench 'rust part 7,20 (control 7,21)' 7,20 7,21 "${forms[@]}"
say 'probe: done'
