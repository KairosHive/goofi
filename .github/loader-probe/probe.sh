#!/bin/bash
# r11/U, r12/V: the loader probe. A study, not a gate: the node cases of the object loader, the
# same list and the same lines on Linux, Windows and macOS, for today's loader (three format
# files, each a whole pipeline) and for the proposed one (three readers of one model, one plan).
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
# line as well. `speed` (the second part) times both loaders in one process: see speed/.
set -u
part="${1:-parity}"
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

if [ "$part" = speed ]; then
    # The speed part builds the copy `new` alone; it takes the loader's sources of `old`.
    cp -R "$root/.github/sac-probe/objnode" "$w/old"
else
    prepare old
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
if [ "$part" = speed ] && [ $have_new = 1 ]; then
    # The proposed loader before its last step, when prev.patch says it: sources alone.
    if [ -s "$here/prev.patch" ]; then
        cp -R "$root/.github/sac-probe/objnode" "$w/prev"
        (cd "$w/prev" && git apply --whitespace=nowarn "$here/prev.patch")
        echo "patch: prev: git apply prev.patch exit=$?"
    fi
    . "$here/speed.sh"
fi
