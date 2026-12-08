#!/bin/bash
# The macOS probe for a Mac with System Integrity Protection on (a user's Mac, Apple silicon).
# A hosted runner has it off and applies no hardened runtime, so the entitlement that goofi needs
# for code made at run time can be measured only on such a Mac.
#
# It needs the base system only: no sudo, no change of a setting, no Xcode. It runs the probe
# programs of this archive and reads the system's state. It writes nothing outside its own folder.
#
# Fetch the archive with `gh run download` or `curl`, not with a browser: a browser sets the
# quarantine attribute, and Gatekeeper then refuses an ad hoc program before the probe starts.
#   tar -xzf goofi-mac-probe.tgz && bash goofi-mac-probe/mac-owner.sh 2>&1 | tee result.txt
set -u
here="$(cd "$(dirname "$0")" && pwd)"
cd "$here" || exit 1

say() { printf '%s\n' "$*"; }

# Five runs of one command: each distinct answer with its count. A killed probe prints no line
# and leaves an exit status above 128 (137 is SIGKILL, the answer to a code-signing violation).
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
csrutil status 2>&1
spctl --status 2>&1
sysctl vm.cs_enforcement vm.cs_system_enforcement vm.cs_library_validation vm.cs_force_kill vm.cs_force_hard 2>&1
say '==== quarantine attributes (expected: none) ===='
xattr -l probe-* libvictim_dll.dylib 2>&1 | grep -i quarantine || say 'no quarantine attribute'

if command -v codesign >/dev/null 2>&1; then
    say '==== the signatures ===='
    for file in probe-* libvictim_dll.dylib; do
        say "-- $file"
        codesign -dv --entitlements - "$file" 2>&1 | grep -E 'flags|Signature|TeamIdentifier|<key>'
    done
fi

# The cache file is made on this Mac: a cache file is for the processor that made it.
"$here/probe-linker" precompile "$here/a.cwasm"

for name in linker hardened jit uem dlv all; do
    probe="$here/probe-$name"
    say "==== $name ===="
    five "$name, memory made writable then executable" "$probe" rawmap
    five "$name, memory asked for as MAP_JIT" "$probe" rawmap-jit
    five "$name, wasmtime compiles and runs" "$probe" jit
    five "$name, wasmtime loads a cache file" "$probe" cwasm "$here/a.cwasm"
    five "$name, wasmtime loads a cache file read into memory" "$probe" cwasm-read "$here/a.cwasm"
    five "$name, wasmtime runs code in memory the host mapped as MAP_JIT" "$probe" jit-raw
    five "$name, dlopen of an ad hoc library" "$probe" dll "$here/libvictim_dll.dylib"
done

say '==== what the system logged (an empty answer is not a failure) ===='
log show --last 10m --style compact --predicate 'eventMessage CONTAINS "CODE SIGNING" OR eventMessage CONTAINS "Library Validation" OR eventMessage CONTAINS "MAP_JIT"' 2>&1 | tail -n 40
say '==== done ===='
