#!/bin/bash
# The release form of goofi with the hardened runtime of macOS, per entitlement. The signatures
# are ad hoc: this runner has no Developer ID, and it has System Integrity Protection off, so it
# applies the hardened runtime only where the signature asks for the rules by name (the `forced`
# forms of .github/sac-probe/mac.sh). That is a floor, not a proof.
#
# Each variant signs the executables of the install root (the program and the interpreters) with
# its options and entitlements. The libraries stay as they were delivered: an extension module
# from PyPI comes with the linker's ad hoc signature, and libpython with the ad hoc signature that
# build.sh gave it after its install name changed.
#
#   mac.sh <install root>
set -u
here="$(cd "$(dirname "$0")" && pwd)"
root="$1"
out="${RUNNER_TEMP:-/tmp}/rp-mac"
mkdir -p "$out"
say() { printf '%s\n' "$*"; }

say '==== the machine ===='
sw_vers
csrutil status 2>&1
spctl --status 2>&1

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
    echo "$file"
}

executables() {
    ls -d "$root"/versions/*/goofi
    for c in "$root"/components/python-*; do
        find "$c/bin" -type f -perm -u+x -name 'python3*' ! -name '*-config'
    done
}

# name, options, then the entitlements
variant() {
    local name="$1" options="$2"
    shift 2
    local plist
    plist="$(entitlements "$name" "$@")"
    while read -r f; do
        if [ "$options" = none ]; then
            codesign --force --sign - "$f" 2>&1 | grep -v 'replacing existing signature'
        else
            codesign --force --sign - --options "$options" --entitlements "$plist" "$f" 2>&1 | grep -v 'replacing existing signature'
        fi
    done < <(executables)
    say "==== variant $name: options $options; entitlements: ${*:-none} ===="
    codesign -dv "$(ls -d "$root"/versions/*/goofi)" 2>&1 | grep -E '^(CodeDirectory|Signature)'
    local gil ft
    gil="$(ls -d "$root"/components/python-gil-*)/bin/python"
    ft="$(ls -d "$root"/components/python-ft-*)/bin/python"
    for py in "$gil" "$ft"; do
        local tier
        tier="$(basename "$(dirname "$(dirname "$py")")")"
        for _ in 1 2 3 4 5; do
            env -i HOME="$out" PATH=/usr/bin:/bin "$py" -c 'import numpy, PIL._imaging; print("numpy", numpy.__version__)' 2>&1 | tail -1 | tr '\n' ' '
            echo "exit=${PIPESTATUS[0]}"
        done | sort | uniq -c | while read -r count text; do say "[$name, $tier alone: import numpy and PIL] x$count :: $text"; done
    done
}

run_checks() {
    RP_ROOT="$root" RP_LABEL="mac-$1" RP_RUNS=5 RP_FRESH="$2" RP_STEPS="$3" RP_BROWSER=chrome RP_WORK="$out/check-$1" \
        node "$here/check.mjs"
    say "check.mjs ($1) exit=$?"
}

# The order: the variants that refuse come last, so a refusal cannot leave a state the next reads.
variant adhoc none
run_checks adhoc 1 headless,shader,python,record,frontend,audio
variant design runtime,library allow-jit disable-library-validation
run_checks design 1 headless,shader,python,record,frontend,audio
variant hardened runtime
run_checks hardened 0 headless,python
variant library-dlv runtime,library disable-library-validation
run_checks library-dlv 0 headless,python
variant library-jit runtime,library allow-jit
run_checks library-jit 0 headless,python
variant library runtime,library
run_checks library 0 headless,python
