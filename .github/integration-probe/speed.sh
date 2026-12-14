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
# Windows: the example did not start, with or without cargo (exit 127, "error while loading
# shared libraries"; job 151949264152). The DLLs it does not find, then goofi-cli's staged
# interpreter DLLs (in the profile directory) copied beside it, where the loader looks.
for dir in "$root" "$root/base"; do
    examples="$dir/target/release/examples"
    if [ -f "$examples/node_speed.exe" ]; then
        ldd "$examples/node_speed.exe" 2>&1 | grep -iv '/c/windows/' | sed "s|^|ldd ${dir#"$root"}: |" || true
        ls "$dir/target/release/"*.dll 2>/dev/null | sed "s|^|staged ${dir#"$root"}: |" || true
        cp "$dir/target/release/"*.dll "$examples/" 2>/dev/null || true
    fi
done
# Job 151966577519: `python314t.dll => not found` for both, and no interpreter DLL staged in the
# release profile directory. The interpreter's own DLL, from the Python installs (the tree's
# runtime, uv's install directory), beside each example.
for variant in base head; do
    dir=$root; [ "$variant" = base ] && dir=$root/base
    examples="$dir/target/release/examples"
    [ -f "$examples/node_speed.exe" ] || continue
    places=("$(runtime $variant)")
    [ -n "${UV_PYTHON_INSTALL_DIR:-}" ] && places+=("$(cygpath -u "$UV_PYTHON_INSTALL_DIR" 2>/dev/null || echo "$UV_PYTHON_INSTALL_DIR")")
    dlls=$(find "${places[@]}" -iname 'python3*t.dll' 2>/dev/null || true)
    echo "$dlls" | head -3 | sed "s|^|interpreter $variant: |"
    dll=$(echo "$dlls" | head -1)
    [ -n "$dll" ] && cp "$dll" "$examples/"
    ldd "$examples/node_speed.exe" 2>&1 | grep 'not found' | sed "s|^|still $variant: |" || true
done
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
