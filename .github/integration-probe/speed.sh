#!/usr/bin/env bash
# r16/I: the node speed probe of goofi, the commit before the object path (base, in `base/`)
# against the object path (head, the checkout), on one runner. Both are built in release first;
# then five runs of each, alternated, each on a GOOFI_HOME of its own. Head keeps the runtime
# the setup provisioned; base has one of its own.
set -euo pipefail
root=$PWD
runtime() { if [ "$1" = base ]; then echo "$root/target/goofi-runtime-base"; else echo "$GOOFI_RUNTIME"; fi; }
mkdir -p "$root/speed"
rustc -vV | sed "s/^/toolchain /"
echo "head $(git rev-parse HEAD), base $(git -C base rev-parse HEAD)"
for variant in base head; do
    dir=$root; [ "$variant" = base ] && dir=$root/base
    ( cd "$dir" && GOOFI_RUNTIME="$(runtime $variant)" cargo build --release -p goofi-tests --example node_speed --bin vst3scan 2>&1 | tail -3 )
done
# Windows started no program in the run loop (exit 127, "error while loading shared libraries"),
# while the builds above ran: each difference of the run loop alone, to name the one that fails.
try() { local name="$1"; shift; local out; out=$("$@" 2>&1) && echo "try $name: ok" || echo "try $name: exit $? ${out:0:200}"; }
probe_home=$(mktemp -d)
try plain cargo --version
try goofi-home env GOOFI_HOME="$probe_home" cargo --version
try to-file bash -c 'cargo --version > "$1" 2>&1' _ "$root/speed/try.log"
try subshell-cd bash -c 'cd "$1" && cargo --version' _ "$root/base"
try mktemp-run bash -c 'h=$(mktemp -d) && GOOFI_HOME="$h" cargo --version > "$2" 2>&1; e=$?; cat "$2"; rm -rf "$h"; exit $e' _ x "$root/speed/try2.log"
rm -rf "$probe_home"
for run in 1 2 3 4 5; do
    for variant in base head; do
        dir=$root; [ "$variant" = base ] && dir=$root/base
        home=$(mktemp -d)
        log="$root/speed/$variant-$run.log"
        # Through cargo: it puts the library directories of the build on PATH, as for the
        # situations (Windows found no DLL when the example was started directly).
        ( cd "$dir" && GOOFI_HOME="$home" GOOFI_RUNTIME="$(runtime $variant)" \
            cargo run -q --release -p goofi-tests --example node_speed ) > "$log" 2>&1 || echo "$variant $run exit $?"
        # A run that prints no row says why: the end of what it wrote.
        grep '^\[speed\]' "$log" | sed "s/^/$variant $run /" || tail -40 "$log" | sed "s/^/$variant $run log: /"
        rm -rf "$home"
    done
done
