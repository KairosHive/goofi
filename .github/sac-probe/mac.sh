#!/bin/bash
# What the hardened runtime of macOS lets a signed program do with code it makes or finds at run
# time, per entitlement. The signature here is ad hoc: no Developer ID, no notarization, no
# Gatekeeper and no privacy prompt is part of this. Each line is what one variant answered; equal
# answers of the five runs are counted, not repeated.
set -u
here="$(cd "$(dirname "$0")" && pwd)"
out="${RUNNER_TEMP:-/tmp}/mac"
mkdir -p "$out"
release="$here/target/release"

say() { printf '%s\n' "$*"; }

# Five runs of one command: each distinct answer with its count.
five() {
    local label="$1"
    shift
    for _ in 1 2 3 4 5; do
        "$@" 2>&1 | tr '\n' ' '
        printf 'exit=%s\n' "${PIPESTATUS[0]}"
    done | sort | uniq -c | while read -r count text; do say "[$label] x$count :: $text"; done
}

say '==== the machine ===='
sw_vers
uname -m
rustc -vV
xcode-select -p
# Whether this machine enforces code signing at all: a runner image may have it off, and then
# the entitlement answers below say nothing.
csrutil status 2>&1
spctl --status 2>&1
nvram boot-args 2>&1
sysctl vm.cs_enforcement vm.cs_force_kill vm.cs_force_hard vm.cs_library_validation vm.cs_system_enforcement 2>&1

entitlements() {
    local file="$out/$1.plist"
    shift
    {
        echo '<?xml version="1.0" encoding="UTF-8"?>'
        echo '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">'
        echo '<plist version="1.0"><dict>'
        for key in "$@"; do echo "<key>com.apple.security.cs.$key</key><true/>"; done
        echo '</dict></plist>'
    } >"$file"
}

# name, then the entitlements of the variant; `options` names the code-signing flags
variant() {
    local name="$1"
    shift
    cp "$release/probe" "$out/probe-$name"
    if [ "$name" != linker ]; then
        entitlements "$name" "$@"
        codesign --force --sign - --options "${options:-runtime}" --entitlements "$out/$name.plist" "$out/probe-$name" || say "codesign refused the options ${options:-runtime}"
    fi
    say "---- variant $name (${options:-runtime}): $* ----"
    codesign -dv "$out/probe-$name" 2>&1 | grep -E 'flags|Signature|TeamIdentifier'
}

say '==== the variants ===='
variant linker
variant hardened
variant jit allow-jit
variant uem allow-unsigned-executable-memory
variant dlv disable-library-validation
variant all allow-jit allow-unsigned-executable-memory disable-library-validation
# This runner has System Integrity Protection off, and then the hardened runtime is not applied.
# The same rules asked for by name in the signature: does the kernel apply them here?
options=runtime,enforcement,kill,hard variant forced
options=runtime,enforcement,kill,hard variant forced-jit allow-jit
options=runtime,enforcement,kill,hard variant forced-uem allow-unsigned-executable-memory
options=runtime,library variant forced-library
options=runtime,library variant forced-library-dlv disable-library-validation

library="$release/libvictim_dll.dylib"
say "---- the library built on this machine ----"
codesign -dv "$library" 2>&1 | grep -E 'flags|Signature|TeamIdentifier'

"$out/probe-linker" precompile "$out/a.cwasm"

for name in linker hardened jit uem dlv all forced forced-jit forced-uem forced-library forced-library-dlv; do
    say "==== $name ===="
    probe="$out/probe-$name"
    five "$name, memory made writable then executable" "$probe" rawmap
    five "$name, memory asked for as MAP_JIT" "$probe" rawmap-jit
    five "$name, wasmtime compiles and runs" "$probe" jit
    five "$name, wasmtime loads a cache file" "$probe" cwasm "$out/a.cwasm"
    five "$name, wasmtime loads a cache file read into memory" "$probe" cwasm-read "$out/a.cwasm"
    five "$name, wasmtime runs code in memory the host mapped as MAP_JIT" "$probe" jit-raw
    five "$name, dlopen of the library built here" "$probe" dll "$library"
done

# The same variants for a Mac that applies the hardened runtime: the workflow keeps this archive.
owner="$out/goofi-mac-probe"
mkdir -p "$owner"
for name in linker hardened jit uem dlv all; do cp "$out/probe-$name" "$owner/"; done
cp "$library" "$here/mac-owner.sh" "$owner/"
tar -czf "$out/goofi-mac-probe.tgz" -C "$out" goofi-mac-probe
say "the archive for a Mac with System Integrity Protection on: $(du -k "$out/goofi-mac-probe.tgz" | cut -f1) kB"

say '==== the toolchain with no developer tools in reach ===='
sysroot="$(rustc --print sysroot)"
say "toolchain: $sysroot"
for file in "$sysroot/bin/rustc" "$sysroot/bin/cargo" "$sysroot"/lib/librustc_driver-*.dylib; do
    say "-- $file"
    codesign -dv "$file" 2>&1 | grep -E 'flags|Signature|TeamIdentifier'
done
ls "$sysroot/lib/rustlib/"*/bin 2>/dev/null
bare() { env -i HOME="$HOME" PATH="$sysroot/bin" DEVELOPER_DIR=/nonexistent SDKROOT=/nonexistent "$@"; }
five 'rustc to wasm32-wasip1, PATH holds the toolchain only' bare "$sysroot/bin/rustc" --target wasm32-wasip1 --crate-type cdylib -C opt-level=2 -o "$out/node.wasm" "$here/fixtures/node.rs"
five 'rustc to wasm32-unknown-unknown, PATH holds the toolchain only' bare "$sysroot/bin/rustc" --target wasm32-unknown-unknown --crate-type cdylib -C opt-level=2 -o "$out/node-u.wasm" "$here/fixtures/node.rs"
five 'rustc to a native library, PATH holds the toolchain only' bare "$sysroot/bin/rustc" --crate-type cdylib -C opt-level=1 -o "$out/fresh.dylib" "$here/fixtures/fresh.rs"
five 'rustc to a native object, no link, PATH holds the toolchain only' bare "$sysroot/bin/rustc" --crate-type lib --emit obj -C opt-level=1 -o "$out/fresh.o" "$here/fixtures/fresh.rs"
five 'hardened, no entitlement: runs the wasm of that rustc' "$out/probe-hardened" wasmfile "$out/node-u.wasm"
five 'hardened, unsigned executable memory: runs the wasm of that rustc' "$out/probe-uem" wasmfile "$out/node-u.wasm"

say '==== a real goofi node: one rustc call, a minimal toolchain, an empty environment ===='
repo="$(cd "$here/../.." && pwd)"
git -C "$repo" apply -p1 "$here/sdk-wasm.patch" && say 'the wasm patch of the SDK: applied'
host="$(rustc -vV | sed -n 's/^host: //p')"
sdk="$out/sdk"
mkdir -p "$sdk/wasm" "$sdk/host"
# cargo builds the SDK here, with the developer tools: this machine stands in for the release machine.
CARGO_TARGET_DIR="$out/t-sdk" cargo build --release --target wasm32-wasip1 --manifest-path "$here/closure/Cargo.toml" --message-format=json >"$out/sdk-build.json" 2>"$out/sdk-build.err"
say "cargo build of the SDK closure: exit=$?"
tail -3 "$out/sdk-build.err"
python3 - "$out/sdk-build.json" "$sdk" <<'PY'
import json, shutil, sys
log, sdk = sys.argv[1], sys.argv[2]
for line in open(log):
    if not line.startswith('{"reason":"compiler-artifact"'):
        continue
    artifact = json.loads(line)
    for name in artifact["filenames"]:
        if name.endswith(".rlib") and "/wasm32-wasip1/" in name:
            shutil.copy(name, sdk + "/wasm")
        elif "proc-macro" in artifact["target"]["kind"] and name.endswith(".dylib"):
            shutil.copy(name, sdk + "/host")
PY
say "SDK: $(ls "$sdk/wasm" | wc -l | tr -d ' ') wasm rlibs; proc-macro libraries: $(ls "$sdk/host" | tr '\n' ' ')"
mini="$out/mini"
mkdir -p "$mini/bin" "$mini/lib/rustlib/$host/bin"
cp "$sysroot/bin/rustc" "$mini/bin/"
cp "$sysroot"/lib/librustc_driver-*.dylib "$sysroot"/lib/libLLVM*.dylib "$mini/lib/"
cp "$sysroot/lib/rustlib/$host/bin/rust-lld" "$mini/lib/rustlib/$host/bin/"
cp -R "$sysroot/lib/rustlib/wasm32-wasip1" "$mini/lib/rustlib/"
say "minimal toolchain: $(find "$mini" -type f | wc -l | tr -d ' ') files, $(du -sm "$mini" | cut -f1) MB"
# What those files need from the machine.
find "$mini" -type f ! -path '*/wasm32-wasip1/*' | while read -r file; do
    say "-- ${file#"$mini"/}: $(otool -L "$file" | tail -n +2 | awk '{print $1}' | tr '\n' ' ')"
done
rlib() { ls "$sdk/wasm/lib$1-"*.rlib | head -1; }
# engine, node file, output
node_build() {
    local stem wrapper
    stem="$(basename "$2" .rs)"
    mkdir -p "$out/wrap"
    wrapper="$out/wrap/$1_$stem.rs"
    printf '#[forbid(unsafe_code)]\n#[path = "%s"]\nmod node;\ngoofi_sdk::%s::cdylib!(node, "%s", "probe-sdk-hash");\n' "$2" "$1" "$1" >"$wrapper"
    env -i "$mini/bin/rustc" --edition 2021 --crate-name "$1_$(echo "$stem" | tr 'A-Z' 'a-z')" --crate-type cdylib --target wasm32-wasip1 \
        -C opt-level=3 -C debuginfo=0 -C strip=debuginfo \
        --extern "goofi_sdk=$(rlib goofi_sdk)" --extern "goofi_core=$(rlib goofi_core)" --extern "rustfft=$(rlib rustfft)" \
        --extern "realfft=$(rlib realfft)" --extern "libm=$(rlib libm)" \
        -L "dependency=$sdk/wasm" -L "dependency=$sdk/host" -o "$3" "$wrapper"
}
for pair in signal:signal/Fft.rs audio:audio/Reverb.rs audio:audio/Gain.rs; do
    engine="${pair%%:*}"
    file="$repo/node-bundles/${pair#*:}"
    name="${engine}_$(basename "$file" .rs)"
    five "one rustc call, $name" node_build "$engine" "$file" "$out/$name.wasm"
    five "hardened host runs $name" "$out/probe-hardened" node "$out/$name.wasm"
done

# A node as native objects linked in MAP_JIT memory, per entitlement set.
source "$here/objnode/mac/mac-fragment.sh"
