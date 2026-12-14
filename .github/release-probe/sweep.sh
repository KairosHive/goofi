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
# Started by `env` itself, not by the function: `$!` of a function is its subshell, and a kill of
# that left the program running (seen in run 49369016875, job 151936458602).
userenv=(env -i HOME="$profile" PATH="$path" TMPDIR="$profile/tmp" LANG=C.UTF-8)
# An answer counts when it names an instance that no earlier run named: a session of an earlier
# run that still answers is said as such (`stale`), not taken for this start.
seen=' '
for run in 1 2 3 4 5; do
    mkdir -p "$rt/versions/probe" "$rt/components/probe"
    "${userenv[@]}" "$prog" --headless --port 8690 >"$work/sweep-$run.log" 2>&1 &
    pid=$!
    answered=no
    stale=0
    for _ in $(seq 1 1200); do
        if out="$(user "$prog" session status 2>/dev/null)"; then
            id="$(printf '%s' "$out" | sed -n 's/.*"instance_id": *"\([^"]*\)".*/\1/p' | head -1)"
            case "$seen" in
                *" $id "*) stale=$((stale + 1)) ;;
                *) if [ -n "$id" ]; then answered=yes; seen="$seen$id "; break; fi ;;
            esac
        fi
        kill -0 "$pid" 2>/dev/null || break
        sleep 1
    done
    kill "$pid" 2>/dev/null
    wait "$pid" 2>/dev/null
    # What of the install still runs once the program has ended, and whether the session answers.
    left="$(ps -eo pid=,ppid=,args= | grep -F "$root" | grep -v grep | cut -c1-200)"
    after="$(user "$prog" session status 2>&1 | sed -n 's/.*"instance_id": *"\([^"]*\)".*/\1/p' | head -1)"
    printf 'SWEEP-AFTER run=%s program ended; session status names: %s; processes of the install left: %s\n' "$run" "${after:-none}" "$(printf '%s' "${left:-none}" | tr '\n' ';')"
    if [ "$answered" = no ]; then printf 'SWEEP-LOG run=%s :: %s\n' "$run" "$(tail -6 "$work/sweep-$run.log" | tr '\n' ' ')"; fi
    printf 'SWEEP run=%s answered=%s stale-answers=%s versions/probe=%s components/probe=%s runtime root holds: %s\n' "$run" "$answered" "$stale" \
        "$([ -d "$rt/versions/probe" ] && echo kept || echo REMOVED)" "$([ -d "$rt/components/probe" ] && echo kept || echo REMOVED)" \
        "$(ls "$rt" | tr '\n' ' ')"
done
