#!/bin/bash
# Does a start of goofi remove folders beside its version tree in the runtime root? On macOS the
# design puts the version trees in `~/Library/Application Support/goofi/versions`, which is also
# the runtime root that `goofi_supervisor::session::sweep_runtime` sweeps. Two stand-in folders,
# `versions/probe` and `components/probe`, are made in the runtime root of one profile; the
# program starts, answers and stops; then the folders are looked for. Five runs.
#
#   sweep.sh <install root> <work dir>
set -u
root="$1"
work="$2"
prog="$(ls -d "$root"/versions/*/goofi | head -1)"
profile="$work/sweep-profile"
mkdir -p "$profile/tmp"
case "$(uname -s)" in
    Darwin) rt="$profile/Library/Application Support/goofi" ; path=/usr/bin:/bin:/usr/sbin:/sbin ;;
    *) rt="$profile/.local/share/goofi" ; path=/usr/bin:/bin ;;
esac
user() { env -i HOME="$profile" PATH="$path" TMPDIR="$profile/tmp" LANG=C.UTF-8 "$@"; }
for run in 1 2 3 4 5; do
    mkdir -p "$rt/versions/probe" "$rt/components/probe"
    user "$prog" --headless --port 8690 >"$work/sweep-$run.log" 2>&1 &
    pid=$!
    answered=no
    for _ in $(seq 1 1200); do
        if user "$prog" session status >/dev/null 2>&1; then answered=yes; break; fi
        kill -0 "$pid" 2>/dev/null || break
        sleep 1
    done
    kill "$pid" 2>/dev/null
    wait "$pid" 2>/dev/null
    printf 'SWEEP run=%s answered=%s versions/probe=%s components/probe=%s runtime root holds: %s\n' "$run" "$answered" \
        "$([ -d "$rt/versions/probe" ] && echo kept || echo REMOVED)" "$([ -d "$rt/components/probe" ] && echo kept || echo REMOVED)" \
        "$(ls "$rt" | tr '\n' ' ')"
done
