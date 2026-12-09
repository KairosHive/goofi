#!/bin/bash
# The node speed bench of the object-loader probe, for macOS and Linux: one goofi node as today's
# library against the same node as objects linked in memory. Windows has the same steps in
# `../win/sac-fragment.ps1` (ObjBench-Prepare, ObjBench-Run).
#
#   bench.sh prepare <work>        the release machine's part: goofi_rt and the SDK, today's
#                                  libraries (cargo, goofi's profile), the objects (one rustc call
#                                  each), the bench host
#   bench.sh run <work> <host>     every row once with the host given (a signed variant of objhost)
#
# Or `source` it and call `bench_prepare` and `bench_run`. Every row is one line; read them by
# the header of `bench_run`.
set -u

bench_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
bench_repo="$(cd "$bench_dir/../../../.." && pwd)"

# The compile of today's library, as goofi-build writes it (`backend/goofi-build/src/lib.rs`,
# `generate`): a crate of type cdylib around the node file, goofi's release profile, the SDK and
# the allowlist of the engine, the repository's lock file as the seed.
bench_crate() {
    local engine="$1" file="$2" name="$3" dir="$4" deps
    case "$engine" in
        signal) deps='rustfft = "6.4.1"
realfft = "3"
libm = "0.2"' ;;
        *) deps='libm = "0.2"' ;;
    esac
    mkdir -p "$dir/src"
    cat >"$dir/Cargo.toml" <<EOF
[package]
name = "$name"
version = "0.0.0"
edition = "2021"
publish = false

[lib]
crate-type = ["cdylib"]

[dependencies]
goofi-sdk = { path = "$bench_repo/backend/goofi-sdk" }
goofi-core = { path = "$bench_repo/backend/goofi-core" }
$deps

[profile.release]
opt-level = 3
debug = false
incremental = true
codegen-units = 16
panic = "unwind"

[workspace]
EOF
    printf '//! Generated as goofi-build does, around %s.\n#[forbid(unsafe_code)]\n#[path = "%s"]\nmod node;\ngoofi_sdk::%s::cdylib!(node, "%s", "bench");\n' \
        "$file" "$file" "$engine" "$engine" >"$dir/src/lib.rs"
    [ -f "$dir/Cargo.lock" ] || cp "$bench_repo/Cargo.lock" "$dir/Cargo.lock"
}

# The rows: engine, node file (repository-relative or absolute), row name, bench options.
bench_rows() {
    cat <<EOF
signal|node-bundles/signal/Math.rs|signal Math 32x1024|--shape 32x1024
signal|node-bundles/signal/Math.rs|signal Math 32x1024 clamp|--shape 32x1024 --param range.bound=clamp
signal|node-bundles/signal/Filter.rs|signal Filter 32x1024 causal|--shape 32x1024 --param filter.phase=causal
signal|node-bundles/signal/Fft.rs|signal Fft 32x1024 complex|--shape 32x1024 --param fft.form=complex
signal|node-bundles/signal/Psd.rs|signal Psd 32x1024|--shape 32x1024
audio|node-bundles/audio/Reverb.rs|audio Reverb 1ch|--channels 1
audio|node-bundles/audio/Gain.rs|audio Gain 1ch|--channels 1
audio|node-bundles/audio/BandFilter.rs|audio BandFilter 1ch|--channels 1
signal|node-bundles/signal/Null.rs|micro: signal Null 1x1, the call alone|--shape 1x1
audio|node-bundles/audio/Null.rs|micro: audio Null 1ch, the call alone|--channels 1
EOF
}

bench_lib_ext() { case "$(uname -s)" in Darwin) echo dylib ;; *) echo so ;; esac; }

# The node's compile in the proposed form: ONE rustc call, objects, no linker. The flags are those
# of today's profile, `-C incremental` included: without it rustc makes other code for some nodes
# (r2/I: Fft complex 1.13 to 1.19 slower, 1.00 with it). macOS adds the unwind flag the loader needs.
bench_obj() {
    local engine="$1" file="$2" name="$3" out="$4"
    shift 4
    local wrapper="$BENCH_WORK/wrap/$name.rs" sdk="$BENCH_WORK/sdk" ext=()
    mkdir -p "$BENCH_WORK/wrap"
    printf '#[forbid(unsafe_code)]\n#[path = "%s"]\nmod node;\ngoofi_sdk::%s::cdylib!(node, "%s", "bench");\n' "$file" "$engine" "$engine" >"$wrapper"
    for crate in goofi_sdk goofi_core rustfft realfft libm; do
        ext+=(--extern "$crate=$(ls "$sdk"/lib$crate-*.rlib | head -1)")
    done
    local mac=()
    [ "$(uname -s)" = Darwin ] && mac=(-C llvm-args=--emit-dwarf-unwind=always)
    rm -rf "$out" "$BENCH_WORK/inc/$(basename "$out")"
    mkdir -p "$out" "$BENCH_WORK/inc"
    env -i HOME="$HOME" PATH="$BENCH_SYSROOT/bin" DEVELOPER_DIR=/nonexistent SDKROOT=/nonexistent RUSTC_BOOTSTRAP=1 \
        "$BENCH_SYSROOT/bin/rustc" --edition 2021 --crate-name "$name" --crate-type cdylib --emit=obj \
        -C opt-level=3 -C codegen-units=16 -C panic=unwind -C debuginfo=0 -C "incremental=$BENCH_WORK/inc/$(basename "$out")" \
        ${mac[@]+"${mac[@]}"} "$@" "${ext[@]}" -L "dependency=$sdk" --out-dir "$out" "$wrapper"
}

bench_prepare() {
    export BENCH_WORK="$1"
    BENCH_SYSROOT="$(rustc --print sysroot)"
    local ext rt t0
    ext="$(bench_lib_ext)"
    t0=$(date +%s)
    mkdir -p "$BENCH_WORK"/{rt/src,sdk,lib,obj,crates}
    # The runtime library: std, the SDK closure and the allowlist as ONE Rust dylib, built as the
    # Windows fragment builds goofi_rt.dll (the probe runtime's source with goofi's crates).
    cat >"$BENCH_WORK/rt/Cargo.toml" <<EOF
[package]
name = "goofi_rt"
version = "0.0.0"
edition = "2021"
[lib]
crate-type = ["dylib"]
[dependencies]
goofi-sdk = { path = "$bench_repo/backend/goofi-sdk" }
goofi-core = { path = "$bench_repo/backend/goofi-core" }
rustfft = "6.4.1"
realfft = "3"
libm = "0.2"
[features]
counted-threads = []
[profile.release]
opt-level = 3
debug = false
panic = "unwind"
[workspace]
EOF
    cp "$bench_dir/../win/rt/src/emutls.rs" "$bench_dir/../win/rt/src/hook.rs" "$BENCH_WORK/rt/src/"
    cp -R "$bench_dir/../win/rt/src/os" "$BENCH_WORK/rt/src/"
    # The runtime takes one file of the loader by a path from its own place (`places.rs`); the
    # copy takes the file with it.
    cp "$bench_dir/../objload/src/places.rs" "$BENCH_WORK/rt/src/os/places.rs"
    sed 's|"../../../../objload/src/places.rs"|"places.rs"|' "$bench_dir/../win/rt/src/os/windows.rs" >"$BENCH_WORK/rt/src/os/windows.rs"
    cp "$bench_dir/../win/rt/build.rs" "$BENCH_WORK/rt/"
    sed 's/^pub extern crate probe_sdk;$/pub extern crate goofi_core;\npub extern crate goofi_sdk;\npub extern crate libm;\npub extern crate realfft;\npub extern crate rustfft;/' \
        "$bench_dir/../win/rt/src/lib.rs" >"$BENCH_WORK/rt/src/lib.rs"
    [ -f "$BENCH_WORK/rt/Cargo.lock" ] || cp "$bench_repo/Cargo.lock" "$BENCH_WORK/rt/Cargo.lock"
    CARGO_TARGET_DIR="$BENCH_WORK/trt" cargo build --release --manifest-path "$BENCH_WORK/rt/Cargo.toml" >"$BENCH_WORK/rt.log" 2>&1
    echo "bench: cargo build of goofi_rt: exit=$?"
    rt="$(find "$BENCH_WORK/trt" -name "libgoofi_rt.$ext" -type f | head -1)"
    cp "$rt" "$BENCH_WORK/libgoofi_rt.$ext"
    # The SDK as the node compile reads it, wherever this cargo keeps its files.
    find "$BENCH_WORK/trt" \( -name '*.rlib' -o -name '*.rmeta' -o -name "*.$ext" \) -type f ! -name "libgoofi_rt.$ext" -exec cp {} "$BENCH_WORK/sdk/" \;
    echo "bench: runtime $(wc -c <"$BENCH_WORK/libgoofi_rt.$ext") bytes; SDK $(ls "$BENCH_WORK/sdk" | wc -l | tr -d ' ') files"

    # Today's libraries, and the objects of the same files.
    local engine file row opts name
    while IFS='|' read -r engine file row opts; do
        [[ "$file" = /* ]] || file="$bench_repo/$file"
        name="${engine}_$(basename "$file" .rs | tr 'A-Z' 'a-z')"
        [ -d "$BENCH_WORK/obj/$name" ] && continue
        bench_crate "$engine" "$file" "$name" "$BENCH_WORK/crates/$name"
        CARGO_TARGET_DIR="$BENCH_WORK/tn" cargo build --release --manifest-path "$BENCH_WORK/crates/$name/Cargo.toml" >"$BENCH_WORK/lib-$name.log" 2>&1
        echo "bench: cargo build of today's library $name: exit=$?"
        cp "$(find "$BENCH_WORK/tn" -name "lib$name.$ext" -type f | head -1)" "$BENCH_WORK/lib/" || echo "bench: no lib$name.$ext under $BENCH_WORK/tn"
        bench_obj "$engine" "$file" "$name" "$BENCH_WORK/obj/$name" 2>"$BENCH_WORK/obj-$name.log"
        echo "bench: rustc --emit=obj $name: exit=$? $(ls "$BENCH_WORK/obj/$name" | grep -c '\.o$') objects"
    done < <(bench_rows; echo "signal|$bench_dir/nodes/TlsCount.rs|tls|")
    # The broken variant: the same node at opt-level 1, which the bench must see as slower.
    bench_obj signal "$bench_repo/node-bundles/signal/Math.rs" signal_math "$BENCH_WORK/obj/signal_math-o1" -C opt-level=1 2>"$BENCH_WORK/obj-o1.log"
    echo "bench: BROKEN variant signal_math at opt-level=1: exit=$?"
    # The node's own thread_local!: the emulated model (the form Windows and macOS link), and the
    # native model of ELF, which only the ELF loader takes.
    bench_obj signal "$bench_dir/nodes/TlsCount.rs" signal_tlscount "$BENCH_WORK/obj/signal_tlscount-emu" -Z tls-model=emulated 2>"$BENCH_WORK/obj-emu.log"
    echo "bench: TlsCount, emulated TLS: exit=$?"
    # The bench host: objhost with the bench mode.
    CARGO_TARGET_DIR="$BENCH_WORK/th" cargo build --release --manifest-path "$bench_dir/Cargo.toml" >"$BENCH_WORK/host.log" 2>&1
    echo "bench: cargo build of objhost with the bench mode: exit=$?"
    tail -3 "$BENCH_WORK/host.log"
    cp "$BENCH_WORK/th/release/objhost" "$BENCH_WORK/objhost-bench" 2>/dev/null || cp "$(find "$BENCH_WORK/th" -name objhost -type f -perm -u+x | head -1)" "$BENCH_WORK/objhost-bench"
    bench_w_prepare # r5/W
    echo "bench: prepare took $(($(date +%s) - t0)) s"
}

# Every row once. A line reads:
#   [bench <host>] row <name> :: ns per call: lib median M min A max B spread S% reference |
#       obj median ... ratio R (of minimums R2) :: 9 rounds of N calls each, order rotating ::
#       first replies bit-equal (...) :: load ... :: steady|NOISY
# R is obj over lib: above 1 is a loss. NOISY means a form's spread is over 10 % or R2 and R
# differ by more than 3 %: then the row says nothing either way. The BROKEN row (opt-level 1)
# must show R clearly above 1 and the TLS rows give ns per access.
bench_run() {
    local work="$1" host="$2" ms="${BENCH_MS:-100}" rounds="${BENCH_ROUNDS:-9}"
    local ext engine file row opts name label
    ext="$(bench_lib_ext)"
    label="$(basename "$host")"
    local rt="$work/libgoofi_rt.$ext"
    while IFS='|' read -r engine file row opts; do
        name="${engine}_$(basename "$file" .rs | tr 'A-Z' 'a-z')"
        # shellcheck disable=SC2086
        echo "[bench $label] $("$host" bench "$engine" "$(basename "$file" .rs)" --rt "$rt" --lib lib "$work/lib/lib$name.$ext" --obj obj "$work/obj/$name" \
            --row "$row" --rounds "$rounds" --ms "$ms" $opts 2>&1 | tr '\n' ' ') exit=$?"
    done < <(bench_rows)
    echo "[bench $label] $("$host" bench signal Math --rt "$rt" --lib lib "$work/lib/libsignal_math.$ext" --obj obj "$work/obj/signal_math" --obj obj-O1 "$work/obj/signal_math-o1" \
        --row 'BROKEN signal Math 32x1024, objects at opt-level 1' --rounds "$rounds" --ms "$ms" --shape 32x1024 2>&1 | tr '\n' ' ') exit=$?"
    local tls=(--lib lib "$work/lib/libsignal_tlscount.$ext" --obj obj-emulated "$work/obj/signal_tlscount-emu")
    tls+=(--obj obj-native "$work/obj/signal_tlscount")
    for mode in tls plain; do
        echo "[bench $label] $("$host" bench signal TlsCount --rt "$rt" "${tls[@]}" --row "thread_local, mode $mode" --param "count.mode=$mode" --per 1000000 \
            --rounds "$rounds" --ms "$ms" --shape 1x1 2>&1 | tr '\n' ' ') exit=$?"
    done
    bench_w_run "$work" "$host" # r5/W
}

# ---- r5/W begin: what costs the objects time on the audio call (round 5, item A)
# Probe nodes of `nodes/`: Calls (256 calls into the SDK in each block), Copy (16 `memcpy` of
# `copy.floats` floats), Chain (the control: GOOFI_BENCH_MORE makes it 5 % longer), and the audio
# entry compiled into the objects (`nodes/entry.rs`). Windows adds the forms `obj-far` (the
# placement before round 5) and `lib-static` (today's DLL with the static C runtime).
bench_w_nodes() {
    printf '%s\n' Calls Copy Chain
}

# The objects of one node file with the wrapper tail given (the SDK's cdylib! or entry.rs) and
# extra variables in the compiler's empty environment.
bench_w_obj() {
    local file="$1" name="$2" out="$3" tail="$4"
    shift 4
    local wrapper="$BENCH_WORK/wrap/$(basename "$out").rs" sdk="$BENCH_WORK/sdk" ext=() mac=()
    mkdir -p "$BENCH_WORK/wrap"
    printf '#[forbid(unsafe_code)]\n#[path = "%s"]\nmod node;\n%s\n' "$file" "$tail" >"$wrapper"
    for crate in goofi_sdk goofi_core rustfft realfft libm; do
        ext+=(--extern "$crate=$(ls "$sdk"/lib$crate-*.rlib | head -1)")
    done
    [ "$(uname -s)" = Darwin ] && mac=(-C llvm-args=--emit-dwarf-unwind=always)
    rm -rf "$out" "$BENCH_WORK/inc/$(basename "$out")"
    mkdir -p "$out" "$BENCH_WORK/inc"
    env -i HOME="$HOME" PATH="$BENCH_SYSROOT/bin" DEVELOPER_DIR=/nonexistent SDKROOT=/nonexistent RUSTC_BOOTSTRAP=1 "$@" \
        "$BENCH_SYSROOT/bin/rustc" --edition 2021 --crate-name "$name" --crate-type cdylib --emit=obj \
        -C opt-level=3 -C codegen-units=16 -C panic=unwind -C debuginfo=0 -C "incremental=$BENCH_WORK/inc/$(basename "$out")" \
        ${mac[@]+"${mac[@]}"} "${ext[@]}" -L "dependency=$sdk" --out-dir "$out" "$wrapper"
}

bench_w_prepare() {
    local ext node name file cdylib='goofi_sdk::audio::cdylib!(node, "audio", "bench");'
    ext="$(bench_lib_ext)"
    for node in $(bench_w_nodes); do
        file="$bench_dir/nodes/$node.rs"
        name="audio_$(echo "$node" | tr 'A-Z' 'a-z')"
        bench_crate audio "$file" "$name" "$BENCH_WORK/crates/$name"
        CARGO_TARGET_DIR="$BENCH_WORK/tn" cargo build --release --manifest-path "$BENCH_WORK/crates/$name/Cargo.toml" >"$BENCH_WORK/lib-$name.log" 2>&1
        echo "bench: cargo build of today's library $name: exit=$?"
        cp "$(find "$BENCH_WORK/tn" -name "lib$name.$ext" -type f | head -1)" "$BENCH_WORK/lib/" || echo "bench: no lib$name.$ext under $BENCH_WORK/tn"
        bench_w_obj "$file" "$name" "$BENCH_WORK/obj/$name" "$cdylib" 2>"$BENCH_WORK/obj-$name.log"
        echo "bench: rustc --emit=obj $name: exit=$? $(ls "$BENCH_WORK/obj/$name" | grep -c '\.o$') objects"
    done
    bench_w_obj "$bench_dir/nodes/Chain.rs" audio_chain "$BENCH_WORK/obj/audio_chain-more" "$cdylib" GOOFI_BENCH_MORE=1 2>"$BENCH_WORK/obj-chain-more.log"
    echo "bench: CONTROL Chain, 5 % longer: exit=$?"
    for node in Null Gain; do
        name="audio_$(echo "$node" | tr 'A-Z' 'a-z')"
        bench_w_obj "$bench_repo/node-bundles/audio/$node.rs" "$name" "$BENCH_WORK/obj/$name-entry" "include!(\"$bench_dir/nodes/entry.rs\");" 2>"$BENCH_WORK/obj-$name-entry.log"
        echo "bench: $name with the audio entry in the objects: exit=$?"
    done
}

bench_w_run() {
    local work="$1" host="$2" ms="${BENCH_MS:-100}" rounds="${BENCH_ROUNDS:-9}" ext label rt
    ext="$(bench_lib_ext)"
    label="$(basename "$host")"
    rt="$work/libgoofi_rt.$ext"
    w_row() {
        local type="$1" name="$2" row="$3"
        shift 3
        echo "[bench $label] $("$host" bench audio "$type" --rt "$rt" --lib lib "$work/lib/lib$name.$ext" --row "$row" --rounds "$rounds" --ms "$ms" --channels 1 "$@" 2>&1 | tr '\n' ' ') exit=$?"
    }
    w_row Chain audio_chain 'CONTROL audio Chain, objects 5 % longer (must be 1.04 to 1.06)' --obj obj-more "$work/obj/audio_chain-more"
    w_row Calls audio_calls 'audio Calls, 256 calls into the SDK' --obj obj "$work/obj/audio_calls"
    local spec
    for spec in '64 0' '256 0' '4096 0' '4096 2'; do
        set -- $spec
        w_row Copy audio_copy "audio Copy, 16 x $1 floats at offset $2" --obj obj "$work/obj/audio_copy" --param "copy.floats=$1" --param "copy.offset=$2"
    done
    w_row Null audio_null 'audio Null, the entry in the objects' --obj obj "$work/obj/audio_null" --obj obj-entry "$work/obj/audio_null-entry"
    w_row Gain audio_gain 'audio Gain, the entry in the objects' --obj obj "$work/obj/audio_gain" --obj obj-entry "$work/obj/audio_gain-entry"
}
# ---- r5/W end

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
    case "${1:-}" in
        prepare) bench_prepare "$2" ;;
        run) bench_run "$2" "$3" ;;
        *) echo "usage: bench.sh prepare <work> | bench.sh run <work> <host>" >&2; exit 2 ;;
    esac
fi
