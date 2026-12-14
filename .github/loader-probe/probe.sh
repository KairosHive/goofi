#!/bin/bash
# r11/U, r12/V, r13/W, r14/A, r15/L, r16/L: the loader probe. A study, not a gate: the node cases
# of the object loader, the same list and the same lines on Linux, Windows and macOS, for today's
# loader and for the proposed one (round 16: the first call on a new thread on macOS copies the
# places that exist, not the arena; a free run of places gives the fewest that hold an image; a
# name of the runtime out of reach is the one no-room text).
#
# The script copies .github/sac-probe/objnode twice. `old` is the copy as it is (round 16: the
# tree with the round 15 change merged). `new` gets loader.patch (the proposed loader, a diff
# against that tree), when that file exists. round14.patch and part1.patch turn the copy into the
# loader of round 14 and of round 15 part 1. Each copy is built with one cargo
# call and its `parity` (objnode/win/parity) runs every case five times.
#
# How to read the output:
#   OLD PARITY <case> | x5 | exit=<code> | <answer>     a case of today's loader
#   NEW PARITY ...                                      the same case of the proposed loader
#   PARITY-DIFF ...                                     a line of one log that the other does not have
#   PARITY-SAME <n> lines equal, <m> differ             the verdict of this runner
#   STARTFAIL <variant> <how> run <n>: exit=<code> | <answer>   r15/L: thread starts the system
#                                                       refuses, the runtime of `new` (`fixed`)
#                                                       and of part 1 (`broken`)
#   HOLDS <variant> <case> run <n>: exit=<code> | <answer>   r14/A: the node `hold` with the holds
#                                                       (`fixed`) and with the image unmapped at
#                                                       its drop (`broken`), five runs each
# An answer holds no address, size, time or path, so the logs of two runners compare line by
# line as well. The parts `speed`, `steps`, `t1` and `first` time two loaders in one process: see
# speed.sh for their lines and speed/ for the program. The parts `reload`, `broken` and `long` are
# the edits of rounds 14 and 15; `cost` and `arena` are Task 3 and Task 2 of round 15.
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
echo "machine: $(uname -sm); $(rustc -V); $(cargo -V); cpu: $(grep -m1 "model name" /proc/cpuinfo 2>/dev/null | cut -d: -f2 | xargs)"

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
elif [ "$part" = cost ]; then
    # r16/L: `old` is the checkout (round 15), `r14` the loader of round 14, `p1` the one of
    # round 15 part 1: speed.sh times each against another.
    sources old
    sources r14 round14.patch
    sources p1 part1.patch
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
        # r14/A: an image is not unmapped while code of it can run. `held`: the node's thread
        # waits while the host drops the image, then answers from it. `reloads`: 20 edits, each
        # called on two threads. `broken` unmaps the image at its drop.
        host="$w/new-t/release/objhost"
        rtlib="$(ls "$w"/new-t/release/libprobe_rt.so "$w"/new-t/release/libprobe_rt.dylib "$w"/new-t/release/probe_rt.dll 2>/dev/null | head -1)"
        for variant in fixed broken; do
            flag=""
            [ $variant = broken ] && flag=broken
            for node in hold hold-emu; do
                for n in 1 2 3 4 5; do
                    "$host" held "$rtlib" "$w/new-w/$node" $flag >"$w/holds.out" 2>&1
                    echo "HOLDS $variant held.$node run $n: exit=$? | $(tail -1 "$w/holds.out" | cut -c1-300)"
                    "$host" reloads "$rtlib" "$w/new-w/$node" 20 $flag >"$w/holds.out" 2>&1
                    echo "HOLDS $variant reloads.$node run $n: exit=$? | $(tail -1 "$w/holds.out" | cut -c1-300)"
                done
            done
        done
        # r15/L: a node whose `Drop` shuts its runtime of tokio down in the background: its
        # worker threads run code of the image after the node is gone. `broken` unmaps the
        # image at its drop.
        for variant in fixed broken; do
            flag=""
            [ $variant = broken ] && flag=broken
            for n in 1 2 3 4 5; do
                "$host" pool "$rtlib" "$w/new-w/pool-background" 50 $flag >"$w/holds.out" 2>&1
                echo "HOLDS $variant pool-background run $n: exit=$? | $(tail -1 "$w/holds.out" | cut -c1-300)"
            done
        done
        # r15/L part 2: thread starts that the system refuses. `fixed`: the runtime library of
        # `new`; `broken`: the one of round 15 part 1 (part1.patch), whose start keeps its hold
        # when no thread comes of it. 1000 refused starts, then the drop; one refused start while
        # a thread of the image runs, then the drop, then that thread's end.
        sources p1 part1.patch
        CARGO_TARGET_DIR="$w/p1-t" RUSTFLAGS="$hostflags" cargo build --release -p probe_rt --manifest-path "$w/p1/win/Cargo.toml" >"$w/p1-rt.log" 2>&1
        echo "build: the runtime library of part 1: cargo exit=$?"
        p1rt="$(ls "$w"/p1-t/release/libprobe_rt.so "$w"/p1-t/release/libprobe_rt.dylib "$w"/p1-t/release/probe_rt.dll 2>/dev/null | head -1)"
        for variant in fixed broken; do
            lib="$rtlib"
            [ $variant = broken ] && lib="$p1rt"
            for how in 1000 running; do
                for n in 1 2 3 4 5; do
                    "$host" edge "$lib" "$w/new-w/edge" start $how >"$w/holds.out" 2>&1
                    echo "STARTFAIL $variant $how run $n: exit=$? | $(tail -1 "$w/holds.out" | cut -c1-300)"
                done
            done
        done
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
        first-MINGW* | first-MSYS* | first-CYGWIN*)
            # The runtime library of `old`: on Windows the thread-local arena is in it.
            CARGO_TARGET_DIR="$w/old-t" RUSTFLAGS="$hostflags" cargo build --release -p probe_rt --manifest-path "$w/old/win/Cargo.toml" >"$w/old-rt.log" 2>&1
            echo "build: the runtime library of old: cargo exit=$?"
            oldrt="$w/old-t/release/probe_rt.dll"
            ;;
    esac
    . "$here/speed.sh"
fi
