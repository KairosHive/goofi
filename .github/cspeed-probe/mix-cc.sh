#!/bin/sh
# mix-cc.sh: a probe-only CC for plain cargo. The C files named in MIX_FILES (space list of base
# names) go to the bundled zig through goofi-cc; every other call goes to the machine's cc.
# MIX_INVERT=1 swaps the two. The cc crate sees the machine's cc (its family), so the zig calls
# get the target in place of gcc's `-march`.
last=""
for a in "$@"; do last="$a"; done
base="${last##*/}"
pick=cc
for f in $MIX_FILES; do [ "$f" = "$base" ] && pick=zig; done
if [ -n "${MIX_INVERT:-}" ]; then
    case "$base" in *.c) [ "$pick" = zig ] && pick=cc || pick=zig ;; esac
    case "$base" in *detect_compiler_family.c|flag_check.c) pick=cc ;; esac
fi
if [ "$pick" = zig ]; then
    n=$#
    while [ "$n" -gt 0 ]; do
        a="$1"; shift; n=$((n - 1))
        case "$a" in -march=*) ;; *) set -- "$@" "$a" ;; esac
    done
    exec "$MIX_FRONT" "--target=$MIX_TARGET" "$@" ${MIX_ZIGFLAGS:-}
fi
exec cc "$@" ${MIX_CCFLAGS:-}
