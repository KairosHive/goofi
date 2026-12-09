#!/bin/bash
# r11/U, r12/V, r13/W: the loader probe. A study, not a gate: the node cases of the object
# loader, the same list and the same lines on Linux, Windows and macOS, for today's loader (three
# readers of one model, one plan) and for the proposed one (round 13: a load does no work that an
# earlier step or an earlier load did; a thread-local place is given again).
#
# The script copies .github/sac-probe/objnode twice. `old` is the copy as it is. `new` gets
# loader.patch (the proposed loader), when that file exists. Each copy is built with one cargo
# call and its `parity` (objnode/win/parity) runs every case five times.
#
# How to read the output:
#   OLD PARITY <case> | x5 | exit=<code> | <answer>     a case of today's loader
#   NEW PARITY ...                                      the same case of the proposed loader
#   PARITY-DIFF ...                                     a line of one log that the other does not have
#   PARITY-SAME <n> lines equal, <m> differ             the verdict of this runner
# An answer holds no address, size, time or path, so the logs of two runners compare line by
# line as well. The parts `speed`, `steps`, `t1` and `first` time two loaders in one process: see
# speed.sh for their lines and speed/ for the program.
set -u
# `speed-2` is the part `speed` once more, on one more machine of the label.
part="${1:-parity}"
part="${part%%-*}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../.." && pwd)"
tmp="${RUNNER_TEMP:?this script runs on a CI runner}"
tmp="$(cygpath -m "$tmp" 2>/dev/null || echo "$tmp")"
w="$tmp/lp"
rm -rf "$w"
mkdir -p "$w"
case "$(uname -s)" in
    # A static C runtime for the host and the runtime library: Windows does not ship VCRUNTIME140.dll.
    MINGW* | MSYS* | CYGWIN*) hostflags='-C target-feature=+crt-static' ;;
    *) hostflags='' ;;
esac
echo "machine: $(uname -sm); $(rustc -V); $(cargo -V)"

# name, then the patches of this directory to apply to the copy.
prepare() {
    local name="$1" p start
    shift
    cp -R "$root/.github/sac-probe/objnode" "$w/$name"
    rm -rf "$w/$name/win/target" "$w/$name/bench/target"
    for p in "$@"; do
        (cd "$w/$name" && git apply --whitespace=nowarn "$here/$p")
        echo "patch: $name: git apply $p exit=$?"
    done
    start=$(date +%s)
    CARGO_TARGET_DIR="$w/$name-t" RUSTFLAGS="$hostflags" cargo build --release --manifest-path "$w/$name/win/Cargo.toml" >"$w/$name-build.log" 2>&1
    echo "build: $name: cargo exit=$? in $(($(date +%s) - start)) s"
    tail -3 "$w/$name-build.log" | sed 's/^/    /'
}

run_parity() {
    local name="$1" label="$2" start
    start=$(date +%s)
    "$w/$name-t/release/parity" "$w/$name" "$w/$name-w" >"$w/$name.log" 2>"$w/$name.err"
    echo "parity: $name: exit=$? in $(($(date +%s) - start)) s"
    sed "s/^/$label /" "$w/$name.log"
    tail -5 "$w/$name.err" | sed "s/^/$label stderr: /"
}

# The unit tests of the loader, five times: `UNIT <copy> run <n>: <the result line>`.
run_units() {
    local name="$1" n
    for n in 1 2 3 4 5; do
        (cd "$w/$name/objload" && CARGO_TARGET_DIR="$w/$name-u" cargo test --release -- --nocapture 2>&1) >"$w/$name-unit.log"
        echo "UNIT $name run $n: exit=$? $(grep -E '^test result' "$w/$name-unit.log" | head -1)"
        grep -E '^test .* FAILED|panicked at|^STAMP' "$w/$name-unit.log" | head -6 | cut -c1-300 | sed 's/^/    /'
    done
}

# What Windows says of the change journal of the volume of the work directory and of the
# volume of the user's temporary directory (the memo's stamp is a file's update sequence number).
case "$(uname -s)" in
    MINGW* | MSYS* | CYGWIN*)
        for drive in "${tmp:0:2}" "$(cygpath -m "${TEMP:-$tmp}" | cut -c1-2)"; do
            echo "volume $drive: $(fsutil fsinfo volumeinfo "$drive" 2>&1 | tr -d '\r' | grep -iE 'file system name|usn' | tr '\n' ';')"
            echo "volume $drive: change journal: $(fsutil usn queryjournal "$drive" 2>&1 | tr -d '\r' | head -4 | tr '\n' ';')"
        done
        ;;
esac

# name, then the patches: a copy for its loader's sources alone.
sources() {
    local name="$1" p
    shift
    cp -R "$root/.github/sac-probe/objnode" "$w/$name"
    for p in "$@"; do
        (cd "$w/$name" && git apply --whitespace=nowarn "$here/$p")
        echo "patch: $name: git apply $p exit=$?"
    done
}

if [ "$part" = parity ]; then
    prepare old
else
    # A timed part builds the copy `new` alone; it takes the loader's sources of `old`.
    sources old
fi
have_new=0
if [ -s "$here/loader.patch" ]; then
    have_new=1
    prepare new loader.patch
fi

if [ "$part" = parity ]; then
    run_parity old OLD
    if [ $have_new = 1 ]; then
        run_parity new NEW
        grep '^PARITY' "$w/old.log" >"$w/old.parity"
        grep '^PARITY' "$w/new.log" >"$w/new.parity"
        diff "$w/old.parity" "$w/new.parity" | grep '^[<>]' | sed 's/^</PARITY-DIFF old:/; s/^>/PARITY-DIFF new:/'
        same=$(comm -12 <(sort "$w/old.parity") <(sort "$w/new.parity") | wc -l | tr -d ' ')
        differ=$(diff "$w/old.parity" "$w/new.parity" | grep -c '^[<>]')
        echo "PARITY-SAME $same lines equal, $differ differ"
        run_units old
        run_units new
        # Windows: the work directory of a runner is on a volume without a change journal (see
        # the `volume` lines above), so no memo is kept there. The memo cases again, with the
        # nodes on the volume of the user's temporary directory.
        case "$(uname -s)" in
            MINGW* | MSYS* | CYGWIN*)
                j="$(cygpath -m "$TEMP")/lp-journal"
                rm -rf "$j"
                mkdir -p "$j"
                for name in old new; do
                    "$w/$name-t/release/parity" "$w/$name" "$j/$name-w" only memo. >"$w/$name-j.log" 2>"$w/$name-j.err"
                    echo "parity, nodes on the volume ${j:0:2}: $name: exit=$?"
                    grep '^PARITY' "$w/$name-j.log" | sed "s/^/JOURNAL $name /"
                done
                rm -rf "$j"
                ;;
        esac
    fi
fi
if [ "$part" != parity ] && [ $have_new = 1 ]; then
    case "$part-$(uname -s)" in
        speed-MINGW* | speed-MSYS* | speed-CYGWIN* | steps-MINGW* | steps-MSYS* | steps-CYGWIN* | t1-MINGW* | t1-MSYS* | t1-CYGWIN*)
            # The loader before round 12, for the row of round 12 on Windows x64.
            three=57f7eeb5dd04b7b6f83ab7d8dababa71917a27c2
            mkdir -p "$w/three"
            git -C "$root" fetch -q --depth 1 origin "$three" && git -C "$root" archive "$three" .github/sac-probe/objnode/objload | tar -x -C "$w/three" --strip-components 3
            echo "sources: three: exit=$? $(ls "$w/three")"
            ;;
        first-MINGW* | first-MSYS* | first-CYGWIN*)
            # The runtime library of `old`: on Windows the thread-local arena is in it.
            CARGO_TARGET_DIR="$w/old-t" RUSTFLAGS="$hostflags" cargo build --release -p probe_rt --manifest-path "$w/old/win/Cargo.toml" >"$w/old-rt.log" 2>&1
            echo "build: the runtime library of old: cargo exit=$?"
            oldrt="$w/old-t/release/probe_rt.dll"
            ;;
    esac
    case "$part" in
        speed)
            sources t1 step-1.patch
            ;;
        t1)
            sources t1a step-1a.patch
            sources t1b step-1b.patch
            sources t1c step-1c.patch
            sources t1 step-1.patch
            ;;
        first)
            # The proposed loader with the relocation record of before step 1B.
            sources n24 loader.patch reloc-24.patch
            ;;
        steps)
            sources t1 step-1.patch
            sources t2 loader.patch
            # t2 is the proposed loader with one thread for every read.
            many="$w/t2/objload/src/many.rs"
            sed -i.bak 's/^    processors\.min(8)\.min(n)\.min(weight \/ grain\.max(1))\.max(1)$/    processors.min(n).min(weight \/ grain.max(1)).clamp(1, 1)/' "$many"
            echo "patch: t2: one thread: $(grep -c 'clamp(1, 1)' "$many") line"
            ;;
    esac
    . "$here/speed.sh"
fi
