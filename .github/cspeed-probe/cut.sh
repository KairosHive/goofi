#!/bin/bash
# cut.sh <ziglang dir> <new dir> <os>...: the part of a zig 0.17.1 tree that the C front needs
# (`zig cc -c`, `zig c++ -c`, `zig ar`, `zig lib`) for the named systems (linux, macos, windows).
#   zig (zig.exe)                 the program: clang, the archiver
#   LICENSE                       zig's licence; and the licence file of each part that is kept:
#                                 lib/libcxx, lib/libcxxabi, lib/libunwind (LICENSE.TXT),
#                                 lib/libc/glibc/LICENSES (linux), lib/libc/mingw/COPYING (windows)
#   lib/std/std.zig               the file by which zig finds its lib directory (0 bytes kept)
#   lib/include                   clang's own headers (stddef.h, the intrinsics)
#   lib/libc/include/<sets>       the C library headers of each system
#   lib/libcxx/include, lib/libcxxabi/include, lib/libunwind/include   for `zig c++ -c`
set -eu
src="$1"; dst="$2"; shift 2
rm -rf "$dst"
mkdir -p "$dst/lib/std" "$dst/lib/libc/include"
for f in zig zig.exe LICENSE; do [ -f "$src/$f" ] && cp -p "$src/$f" "$dst/"; done
: >"$dst/lib/std/std.zig"
cp -Rp "$src/lib/include" "$dst/lib/include"
for d in libcxx libcxxabi libunwind; do
    mkdir -p "$dst/lib/$d"
    cp -Rp "$src/lib/$d/include" "$dst/lib/$d/include"
    cp -p "$src/lib/$d/LICENSE.TXT" "$dst/lib/$d/"
done
for os in "$@"; do
    case "$os" in
        linux) sets="any-linux-any generic-glibc x86-linux-gnu x86-linux-any aarch64-linux-gnu aarch64-linux-any"; notice=glibc/LICENSES ;;
        macos) sets="any-darwin-any"; notice= ;;
        windows) sets="any-windows-any"; notice=mingw/COPYING ;;
        *) echo "cut.sh: no header set for $os" >&2; exit 1 ;;
    esac
    for s in $sets; do cp -Rp "$src/lib/libc/include/$s" "$dst/lib/libc/include/$s"; done
    if [ -n "$notice" ]; then
        mkdir -p "$dst/lib/libc/${notice%/*}"
        cp -p "$src/lib/libc/$notice" "$dst/lib/libc/$notice"
    fi
done
