#!/usr/bin/env bash
# r16/I: the node speed probe of goofi, the commit before the object path (base, in `base/`)
# against the object path (head, the checkout), on one runner. Both are built in release first;
# then five runs of each, alternated, each on a GOOFI_HOME of its own. Head keeps the runtime
# the setup provisioned; base has one of its own.
set -euo pipefail
root=$PWD
runtime() { if [ "$1" = base ]; then echo "$root/target/goofi-runtime-base"; else echo "$GOOFI_RUNTIME"; fi; }
exe=""
case "$(uname -s)" in MINGW*|MSYS*|CYGWIN*) exe=".exe" ;; esac
mkdir -p "$root/speed"
rustc -vV | sed "s/^/toolchain /"
echo "head $(git rev-parse HEAD), base $(git -C base rev-parse HEAD)"
for variant in base head; do
    dir=$root; [ "$variant" = base ] && dir=$root/base
    ( cd "$dir" && GOOFI_RUNTIME="$(runtime $variant)" cargo build --release -p goofi-tests --example node_speed --bin vst3scan 2>&1 | tail -3 )
done
for run in 1 2 3 4 5; do
    for variant in base head; do
        dir=$root; [ "$variant" = base ] && dir=$root/base
        home=$(mktemp -d)
        ( cd "$dir" && GOOFI_HOME="$home" GOOFI_RUNTIME="$(runtime $variant)" \
            "target/release/examples/node_speed$exe" ) 2>&1 | tee "$root/speed/$variant-$run.log" | grep '^\[speed\]' | sed "s/^/$variant $run /"
        rm -rf "$home"
    done
done
