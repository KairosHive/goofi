#!/bin/bash
# r16/S: the speed probe. A study, not a gate: does a node linked in memory cost anything at run
# time, against today's library, on every system? The same request bytes go to today's library
# (cargo, goofi's profile) and to the node's objects (one rustc call) that the loader of
# .github/sac-probe/objnode links against the runtime library, in one process (bench/).
#
#   probe.sh [part] [work dir]      part: rows (default), code
#
# Every row line (`RUN <n> | ROW ...`) carries its own checks: an A/A pair of each form and a
# control (today's library with 5 % more calls). See bench/src/main.rs for the forms. A row
# counts only when its line ends with COUNTS.
#
# `code` prints the machine code of the hot function of the audio call in both forms
# (`CODE <form> | <instruction>`), from the files, at the places the bench reads in the process,
# and compares each node's functions in each arm with today's library (`NODECODE`, cmpcode.py).
#
# The arm `fix` (when objnode.patch of this directory is not empty) is the tree with that patch
# applied: its objects, its runtime library and its loader, timed against the same libraries.
set -u
part="${1:-rows}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="${SPEED_ROOT:-$(cd "$here/../.." && pwd)}"
tree="${SPEED_TREE:-$root/.github/sac-probe/objnode}"
# Windows: cargo reads the paths of a manifest as Windows paths.
here="$(cygpath -m "$here" 2>/dev/null || echo "$here")"
root="$(cygpath -m "$root" 2>/dev/null || echo "$root")"
tree="$(cygpath -m "$tree" 2>/dev/null || echo "$tree")"
w="${2:-${RUNNER_TEMP:?give a work dir}/sp}"
w="$(cygpath -m "$w" 2>/dev/null || echo "$w")"
rm -rf "$w"
mkdir -p "$w"
# SPEED_SOURCE: the commit whose backend and nodes both forms are built from. Today's library is
# the form before the commit that made a node objects (5e913f4), so the study keeps that source.
if [ -n "${SPEED_SOURCE:-}" ]; then
    mkdir -p "$w/source"
    git -C "$root" archive "$SPEED_SOURCE" backend node-bundles Cargo.lock Cargo.toml | tar -x -C "$w/source"
    code=$?
    echo "source: backend and nodes of $(git -C "$root" rev-parse --short "$SPEED_SOURCE"): tar exit=$code"
    root="$w/source"
fi
runs="${SPEED_RUNS:-5}"
rounds="${SPEED_ROUNDS:-101}"

case "$(uname -s)" in
    MINGW* | MSYS* | CYGWIN*) os=windows ext=dll pre='' crt='-C target-feature=+crt-static' ;;
    Darwin) os=macos ext=dylib pre=lib crt='' ;;
    *) os=linux ext=so pre=lib crt='' ;;
esac
# The rows hold `;` and `,`: the shell of Windows must hand them on as they are.
export MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL='*'
sysroot="$(rustc --print sysroot)"
sysroot="$(cygpath -u "$sysroot" 2>/dev/null || echo "$sysroot")"
echo "machine: $(uname -sm); $(rustc -V); cpus: $(getconf _NPROCESSORS_ONLN 2>/dev/null || echo "${NUMBER_OF_PROCESSORS:-?}"); cpu: $( (grep -m1 'model name' /proc/cpuinfo 2>/dev/null | cut -d: -f2; sysctl -n machdep.cpu.brand_string 2>/dev/null; echo "${PROCESSOR_IDENTIFIER:-}") | head -1 | xargs)"

# The arms, each a fixture of one cause. `base`: the tree as it is. `inc`: the runtime library
# and its SDK built with `incremental = true` and 16 codegen units, the profile cargo gives the
# SDK in today's library. `same`: `inc`, and on Windows the C runtime of today's library (the
# DLL, not the static one) for the runtime library and the objects. `ntdll`: `base`, with the
# memory functions of the runtime library from ntdll.dll. `fix`: the tree with objnode.patch.
# arm: copy the loader tree, apply the patch (arm `fix`), build the runtime library and the SDK.
arm_prepare() {
    local arm="$1" start profile='' rtcrt="$crt"
    case "$arm" in
        inc) profile='incremental = true
codegen-units = 16' ;;
        same) profile='incremental = true
codegen-units = 16' rtcrt='' ;;
        # Windows: the static C runtime, but memcpy, memmove and memset from ntdll.dll, a part of
        # the system. LINK searches a library of its command line before the default libraries.
        ntdll) rtcrt="$crt -C link-arg=ntdll.lib" ;;
    esac
    cp -R "$tree" "$w/$arm"
    rm -rf "$w/$arm/win/target" "$w/$arm/bench/target"
    if [ "$arm" = fix ]; then
        (cd "$w/$arm" && git apply --whitespace=nowarn "$here/objnode.patch")
        echo "patch: fix: git apply objnode.patch exit=$?"
    fi
    local rtsrc="$w/$arm/win/rt"
    mkdir -p "$w/$arm-rt" "$w/$arm-sdk"
    cat >"$w/$arm-rt/Cargo.toml" <<EOF
[package]
name = "goofi_rt"
version = "0.0.0"
edition = "2021"
build = "$rtsrc/build.rs"
[lib]
crate-type = ["dylib"]
path = "$rtsrc/src/lib.rs"
[dependencies]
goofi-sdk = { path = "$root/backend/goofi-sdk" }
goofi-core = { path = "$root/backend/goofi-core" }
rustfft = "6.4.1"
realfft = "3"
libm = "0.2"
[features]
default = ["goofi"]
goofi = []
c-glue = []
[profile.release]
opt-level = 3
debug = false
panic = "unwind"
$profile
[workspace]
EOF
    cp "$root/Cargo.lock" "$w/$arm-rt/Cargo.lock"
    start=$(date +%s)
    CARGO_TARGET_DIR="$w/$arm-trt" RUSTFLAGS="$rtcrt" cargo build --release --manifest-path "$w/$arm-rt/Cargo.toml" >"$w/$arm-rt.log" 2>&1
    echo "build: goofi_rt ($arm): cargo exit=$? in $(($(date +%s) - start)) s"
    grep -E '^(warning|error)' -A5 "$w/$arm-rt.log" | head -20 | sed 's/^/    /'
    cp "$w/$arm-trt/release/${pre}goofi_rt.$ext" "$w/$arm-${pre}goofi_rt.$ext"
    # cargo 1.100 keeps no fixed `release/deps`: every rlib of the build, wherever it lies.
    # The proc-macro libraries beside them: rustc loads those to read the SDK.
    find "$w/$arm-trt" \( -name '*.rlib' -o -name "*.$ext" \) -type f ! -name "${pre}goofi_rt.$ext" -exec cp {} "$w/$arm-sdk/" \;
    echo "build: runtime $(wc -c <"$w/$arm-${pre}goofi_rt.$ext") bytes; SDK $(ls "$w/$arm-sdk" | wc -l | tr -d ' ') rlibs"
    if [ $os = windows ]; then
        # Which DLL gives the runtime library its memory functions.
        "$dump" -p "$w/$arm-${pre}goofi_rt.$ext" 2>/dev/null | tr -d '\r' | awk '/DLL Name:/ {d=$3} /(^|[ \t])(memcpy|memmove|memset)$/ {print "build: runtime imports " $NF " from " d}'
    fi
    # The bench program against this arm's loader: `inc` and `same` have the loader of `base`.
    if [ "$arm" != base ] && [ "$arm" != fix ]; then
        return
    fi
    cp -R "$here/bench" "$w/$arm-bench"
    sed -i.bak "s#\"../../sac-probe/objnode/objload\"#\"$w/$arm/objload\"#; s#\"../../../backend/#\"$root/backend/#" "$w/$arm-bench/Cargo.toml"
    start=$(date +%s)
    CARGO_TARGET_DIR="$w/$arm-tb" RUSTFLAGS="$crt" cargo build --release --manifest-path "$w/$arm-bench/Cargo.toml" >"$w/$arm-bench.log" 2>&1
    echo "build: speedbench ($arm): cargo exit=$? in $(($(date +%s) - start)) s"
    grep -E '^(warning|error)' -A5 "$w/$arm-bench.log" | head -20 | sed 's/^/    /'
}

# The rows: engine | node file | row name | options of the bench.
rows() {
    local n="$tree/bench/nodes"
    cat <<EOF
audio|$root/node-bundles/audio/Null.rs|audio call alone (Null 1ch)|--channels 1
audio|$root/node-bundles/audio/Gain.rs|audio Gain 1ch|--channels 1
audio|$root/node-bundles/audio/Reverb.rs|audio Reverb 1ch|--channels 1
audio|$root/node-bundles/audio/BandFilter.rs|audio BandFilter 1ch|--channels 1
signal|$root/node-bundles/signal/Null.rs|signal call alone (Null 1x1)|--shape 1x1
signal|$root/node-bundles/signal/Math.rs|signal Math 32x1024|--shape 32x1024
signal|$root/node-bundles/signal/Fft.rs|signal Fft 32x1024 complex|--shape 32x1024 --param fft.form=complex
audio|$n/Calls.rs|audio Calls, 256 SDK calls|--channels 1
signal|$n/TlsCount.rs|node's own thread_local, per access|--shape 1x1 --per 1000000 --ms 20 --rounds 31
audio|$n/Copy.rs|audio Copy, 16 copies of 16 KiB|--channels 1 --param copy.floats=4096
EOF
}

name_of() { echo "${1}_$(basename "$2" .rs | tr 'A-Z' 'a-z')"; }

# Today's library: a crate of type cdylib around the node file, as goofi-build writes it, with
# goofi's release profile and the engine's allowlist. A second copy of the file is the A/A form.
lib_build() {
    local engine="$1" file="$2" name="$3" dir="$w/crates/$3" deps
    case "$engine" in
        signal) deps='rustfft = "6.4.1"
realfft = "3"
libm = "0.2"' ;;
        *) deps='libm = "0.2"' ;;
    esac
    mkdir -p "$dir/src" "$w/lib"
    cat >"$dir/Cargo.toml" <<EOF
[package]
name = "$name"
version = "0.0.0"
edition = "2021"
publish = false
[lib]
crate-type = ["cdylib"]
[dependencies]
goofi-sdk = { path = "$root/backend/goofi-sdk" }
goofi-core = { path = "$root/backend/goofi-core" }
$deps
[profile.release]
opt-level = 3
debug = false
incremental = true
codegen-units = 16
panic = "unwind"
[workspace]
EOF
    printf '#[forbid(unsafe_code)]\n#[path = "%s"]\nmod node;\ngoofi_sdk::%s::cdylib!(node, "%s", "bench");\n' "$file" "$engine" "$engine" >"$dir/src/lib.rs"
    cp "$root/Cargo.lock" "$dir/Cargo.lock"
    # One target dir per engine: the two engines' crates resolve their dependencies apart, and so
    # build two different SDKs.
    CARGO_TARGET_DIR="$w/tn-$engine" cargo build --release --manifest-path "$dir/Cargo.toml" >"$w/lib-$name.log" 2>&1
    local code=$?
    cp "$w/tn-$engine/release/${pre}$name.$ext" "$w/lib/${pre}$name.$ext" && cp "$w/lib/${pre}$name.$ext" "$w/lib/${pre}${name}_aa.$ext"
    echo "build: today's library $name: cargo exit=$code"
    [ $code = 0 ] || grep -E "^error" -A8 "$w/lib-$name.log" | head -20 | sed 's/^/    /'
}

# The node's objects: ONE rustc call, the flags of today's profile, no linker.
obj_build() {
    local arm="$1" engine="$2" file="$3" name="$4" out="$5" sdk="$w/$1-sdk" ext_args=() mac=() crate
    [ "$arm" = libsdk ] && sdk="$w/libsdk-$engine-sdk"
    shift 5
    mkdir -p "$w/wrap" "$w/inc"
    local wrapper="$w/wrap/$name.rs"
    printf '#[forbid(unsafe_code)]\n#[path = "%s"]\nmod node;\ngoofi_sdk::%s::cdylib!(node, "%s", "bench");\n' "$file" "$engine" "$engine" >"$wrapper"
    for crate in goofi_sdk goofi_core rustfft realfft libm; do
        ext_args+=(--extern "$crate=$(ls "$sdk"/lib$crate-*.rlib | head -1)")
    done
    [ $os = macos ] && mac=(-C llvm-args=--emit-dwarf-unwind=always)
    local objcrt="$crt"
    [ "$arm" = same ] && objcrt=''
    rm -rf "$out" "$w/inc/$arm-$(basename "$out")"
    mkdir -p "$out"
    # shellcheck disable=SC2086
    RUSTC_BOOTSTRAP=1 "$sysroot/bin/rustc" --edition 2021 --crate-name "$name" --crate-type cdylib --emit=obj \
        -C opt-level=3 -C codegen-units=16 -C panic=unwind -C debuginfo=0 -C "incremental=$w/inc/$arm-$(basename "$out")" $objcrt \
        ${mac[@]+"${mac[@]}"} "$@" "${ext_args[@]}" -L "dependency=$sdk" --out-dir "$out" "$wrapper" >"$out.log" 2>&1
    local code=$?
    echo "build: objects $arm/$(basename "$out"): rustc exit=$code, $(ls "$out" | grep -c '\.o$') objects"
    [ $code = 0 ] || tail -5 "$out.log" | sed 's/^/    /'
}

rustup component add llvm-tools >/dev/null 2>&1
dump="$(ls "$sysroot"/lib/rustlib/*/bin/llvm-objdump* 2>/dev/null | head -1)"
# SPEED_ARMS: more arms beside `base` (`inc`, `same`, `ntdll`; `ntdll` on Windows only).
arms=(base)
for arm in ${SPEED_ARMS:-}; do
    [ "$arm" = ntdll ] && [ $os != windows ] && continue
    arms+=("$arm")
done
for arm in "${arms[@]}"; do arm_prepare "$arm"; done
for arm in "${arms[@]}"; do
    if [ ! -s "$w/$arm-${pre}goofi_rt.$ext" ] || [ ! -x "$w/base-tb/release/speedbench" ]; then
        echo "FAILED: the runtime library of $arm or the bench program was not built"
        exit 1
    fi
done
if [ -s "$here/objnode.patch" ]; then
    arm_prepare fix
    arms+=(fix)
fi
start=$(date +%s)
while IFS='|' read -r engine file row opts; do
    name="$(name_of "$engine" "$file")"
    [ -f "$w/lib/${pre}$name.$ext" ] || lib_build "$engine" "$file" "$name"
    for arm in "${arms[@]}"; do
        [ -d "$w/$arm-obj/$name" ] || obj_build "$arm" "$engine" "$file" "$name" "$w/$arm-obj/$name"
    done
done < <(rows)
echo "build: libraries and objects in $(($(date +%s) - start)) s"
# Which SDK each form was compiled against: today's libraries (cargo, a target dir per engine) and the
# runtime library of each arm. The file name holds cargo's hash of the crate and its flags.
for arm in "${arms[@]}"; do
    echo "sdk: $arm: $(cd "$w/$arm-sdk" && ls libgoofi_sdk-*.rlib libgoofi_core-*.rlib | tr '\n' ' ')"
done
for engine in audio signal; do
    echo "sdk: today's $engine libraries: $(find "$w/tn-$engine" -name 'libgoofi_sdk-*.rlib' -o -name 'libgoofi_core-*.rlib' | sed 's#.*/##' | sort -u | tr '\n' ' ')"
done
if [ "$part" = code ]; then
    # The arm `libsdk` (code only, never timed): the objects compiled against the SDK of today's
    # libraries, to see whether the SDK alone makes the node's code differ.
    for engine in audio signal; do
        mkdir -p "$w/libsdk-$engine-sdk"
        find "$w/tn-$engine" \( -name '*.rlib' -o -name "*.$ext" \) -type f -exec cp {} "$w/libsdk-$engine-sdk/" \;
    done
    while IFS='|' read -r engine file row opts; do
        name="$(name_of "$engine" "$file")"
        obj_build libsdk "$engine" "$file" "$name" "$w/libsdk-obj/$name"
    done < <(rows)
fi

bench() {
    local arm="$1"
    case "$arm" in inc | same | ntdll) arm=base ;; esac
    "$w/$arm-tb/release/speedbench" "${@:2}"
}

# One row: the arm, the engine, the node file, the row name, the options; then the extra forms.
row() {
    local arm="$1" engine="$2" file="$3" label="$4" opts="$5" name n type
    shift 5
    name="$(name_of "$engine" "$file")"
    type="$(basename "$file" .rs)"
    for n in $(seq 1 "$runs"); do
        # shellcheck disable=SC2086
        echo "RUN $n | $arm | $(bench "$arm" row "$w/$arm-${pre}goofi_rt.$ext" "$engine" "$type" --row "$label" --rounds "$rounds" \
            --lib "$w/lib/${pre}$name.$ext" --lib2 "$w/lib/${pre}${name}_aa.$ext" --obj "$w/$arm-obj/$name" $opts "$@" 2>&1 | tr '\n' ' ')"
    done
}

if [ "$part" = rows ]; then
    for arm in "${arms[@]}"; do
        while IFS='|' read -r engine file label opts; do
            row "$arm" "$engine" "$file" "$label" "$opts"
        done < <(rows)
    done
fi

if [ "$part" = code ]; then
    echo "code: llvm-objdump: ${dump:-none}"
    # The hot function is at <offset> from the base of the library that holds it: the file's own
    # address of it is that offset, plus the image base of a PE file. `obj-<arm>`: the copy of the
    # runtime library of that arm.
    for arm in "${arms[@]}"; do
        where="$(bench base where "$w/$arm-${pre}goofi_rt.$ext" audio Null --lib "$w/lib/${pre}audio_null.$ext" --obj "$w/$arm-obj/audio_null" 2>&1)"
        echo "$where" | sed "s/^/$arm: /"
        for form in lib obj; do
            [ $form = lib ] && [ $arm != base ] && continue
            line="$(echo "$where" | grep "^WHERE .* $form: ")"
            off="$(echo "$line" | sed -n 's/.*offset \(0x[0-9a-f]*\).*/\1/p' | head -1)"
            case "$form" in
                lib) file="$w/lib/${pre}audio_null.$ext" label=lib ;;
                obj) file="$w/$arm-${pre}goofi_rt.$ext" label="obj-$arm" ;;
            esac
            # PE: the image base; ELF and Mach-O libraries: 0.
            base=0
            [ $os = windows ] && base="$("$dump" -p "$file" | awk '/ImageBase/ {print "0x"$2; exit}')"
            [ -z "$base" ] && base=0
            at=$((base + off))
            echo "code: $label: $file at $(printf '%#x' $at)"
            out="$("$dump" -d --no-show-raw-insn --start-address="$(printf '%#x' $at)" --stop-address="$(printf '%#x' $((at + 768)))" "$file" 2>&1 | tr -d '\r')"
            if echo "$out" | grep -qE '^ *[0-9a-f]+:'; then
                echo "$out" | grep -E '^ *[0-9a-f]+:' | sed "s/^/CODE $label | /" | head -200
            else
                echo "code: $label: no instruction in the output of llvm-objdump:"
                echo "$out" | head -8 | sed 's/^/    /'
            fi
        done
    done
    # The node's own machine code in each arm against today's library, function by function. A
    # library of Windows names no function (its symbols are in a PDB file): not compared there.
    if [ $os = windows ]; then
        echo "NODECODE: not compared: a DLL names no function"
    else
        py="$(command -v python3 || command -v python)"
        while IFS='|' read -r engine file label opts; do
            name="$(name_of "$engine" "$file")"
            for arm in "${arms[@]}" libsdk; do
                "$py" "$here/cmpcode.py" "$dump" "$w/lib/${pre}$name.$ext" "$w/$arm-obj/$name" -v 2>&1 | sed "s/^/NODECODE $arm $name | /"
            done
        done < <(rows)
    fi
fi
