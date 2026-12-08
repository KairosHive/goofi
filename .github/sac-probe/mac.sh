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

# name, then the entitlements of the variant
variant() {
    local name="$1"
    shift
    cp "$release/probe" "$out/probe-$name"
    if [ "$name" != linker ]; then
        entitlements "$name" "$@"
        codesign --force --sign - --options runtime --entitlements "$out/$name.plist" "$out/probe-$name"
    fi
    say "---- variant $name: $* ----"
    codesign -dv "$out/probe-$name" 2>&1 | grep -E 'flags|Signature|TeamIdentifier'
}

say '==== the variants ===='
variant linker
variant hardened
variant jit allow-jit
variant uem allow-unsigned-executable-memory
variant dlv disable-library-validation
variant all allow-jit allow-unsigned-executable-memory disable-library-validation

library="$release/libvictim_dll.dylib"
say "---- the library built on this machine ----"
codesign -dv "$library" 2>&1 | grep -E 'flags|Signature|TeamIdentifier'

"$out/probe-linker" precompile "$out/a.cwasm"

for name in linker hardened jit uem dlv all; do
    say "==== $name ===="
    probe="$out/probe-$name"
    five "$name, memory made writable then executable" "$probe" rawmap
    five "$name, memory asked for as MAP_JIT" "$probe" rawmap-jit
    five "$name, wasmtime compiles and runs" "$probe" jit
    five "$name, wasmtime loads a cache file" "$probe" cwasm "$out/a.cwasm"
    five "$name, dlopen of the library built here" "$probe" dll "$library"
done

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
