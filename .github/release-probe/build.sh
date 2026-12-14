#!/bin/bash
# The release form of goofi, built on this runner and placed in the installed layout:
#
#   <root>/versions/<v>/goofi            the program, the frontend embedded
#   <root>/components/uv-<v>/uv           uv, the release of Astral
#   <root>/components/python-ft-<pin>/    the free-threaded interpreter with its packages
#   <root>/components/python-gil-<pin>/   the GIL interpreter with its packages
#
# There is no launcher here: goofi has none yet, and these runs start the program in its version
# tree. goofi.patch (beside this file) is applied to the checkout first; it is the change of
# goofi's code that this layout needs. Each phase prints its time; each tree its size.
#
#   build.sh <install root> <work dir>
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
root="$1"
work="$2"
FT=3.14.6t
GIL=3.12.13
UV=0.11.32
case "$(uname -s)" in
    Linux) plat=linux ;;
    Darwin) plat=mac ;;
    *) plat=win ;;
esac
exe=''
if [ "$plat" = win ]; then
    exe=.exe
    root="$(cygpath -m "$root")"
    work="$(cygpath -m "$work")"
fi
version="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$repo/Cargo.toml" | head -1)"
triple="$(rustc -vV | sed -n 's/^host: //p')"
mkdir -p "$root/versions/$version" "$root/components" "$work"
say() { printf '%s\n' "$*"; }
begin() {
    phase="$1"
    start=$SECONDS
    say "==== $phase ===="
}
end() { say "time $phase: $((SECONDS - start)) s"; }

# RP_SOURCE: the commit whose backend and workspace manifests are built, in this runner's checkout
# only (the job's own clone; never a shared one).
if [ -n "${RP_SOURCE:-}" ]; then
    rm -rf "$repo/backend"
    git -C "$repo" archive "$RP_SOURCE" backend Cargo.toml Cargo.lock | tar -x -C "$repo"
    say "source: backend and manifests of $(git -C "$repo" rev-parse --short "$RP_SOURCE")"
fi

begin 'goofi.patch'
git -C "$repo" apply -p1 "$here/goofi.patch"
git -C "$repo" diff --stat
end

begin "uv $UV"
case "$triple" in
    *windows*) archive="uv-$triple.zip" ;;
    *) archive="uv-$triple.tar.gz" ;;
esac
base="https://github.com/astral-sh/uv/releases/download/$UV"
curl -fsSL -o "$work/$archive" "$base/$archive"
curl -fsSL -o "$work/$archive.sha256" "$base/$archive.sha256"
want="$(cut -d ' ' -f 1 "$work/$archive.sha256")"
have="$( (sha256sum "$work/$archive" 2>/dev/null || shasum -a 256 "$work/$archive") | cut -d ' ' -f 1)"
say "$archive sha256 match: $([ "$want" = "$have" ] && echo yes || echo NO)"
[ "$want" = "$have" ]
uvdir="$root/components/uv-$UV"
mkdir -p "$uvdir" "$work/uvx"
case "$archive" in
    *.zip) /c/Windows/System32/tar.exe -xf "$work/$archive" -C "$work/uvx" ;;
    *) tar -xzf "$work/$archive" -C "$work/uvx" --strip-components 1 ;;
esac
cp "$work/uvx/uv$exe" "$uvdir/"
uv="$uvdir/uv$exe"
"$uv" --version
export UV_CACHE_DIR="$work/uv-cache" UV_PYTHON_INSTALL_DIR="$work/py-install" UV_PYTHON_BIN_DIR="$work/py-bin"
export UV_NO_CONFIG=1 UV_NO_PROGRESS=1
end

begin 'interpreters'
case "$triple" in
    x86_64-unknown-linux-gnu) suffix=linux-x86_64-gnu ;;
    aarch64-unknown-linux-gnu) suffix=linux-aarch64-gnu ;;
    aarch64-apple-darwin) suffix=macos-aarch64-none ;;
    x86_64-apple-darwin) suffix=macos-x86_64-none ;;
    x86_64-pc-windows-msvc) suffix=windows-x86_64-none ;;
    aarch64-pc-windows-msvc) suffix=windows-aarch64-none ;;
esac
"$uv" python install "cpython-${FT%t}+freethreaded-$suffix" "cpython-$GIL-$suffix"
for pair in "python-ft-$FT:cpython-${FT%t}+freethreaded-$suffix" "python-gil-$GIL:cpython-$GIL-$suffix"; do
    name="${pair%%:*}"
    from="$UV_PYTHON_INSTALL_DIR/${pair#*:}"
    # Moved, not copied: no file of the build may stay where the program could find it.
    mv "$from" "$root/components/$name"
    # The tree is goofi's own; uv's marker would refuse goofi's installs into it.
    find "$root/components/$name" -name EXTERNALLY-MANAGED -print -delete
done
rm -rf "$UV_PYTHON_INSTALL_DIR"
py() {
    local dir="$root/components/$1"
    if [ "$plat" != win ]; then echo "$dir/bin/python"; return; fi
    local f
    for f in "$dir"/python.exe "$dir"/python3*.exe; do
        if [ -f "$f" ]; then echo "$f"; return; fi
    done
}
ftpy="$(py "python-ft-$FT")"
gilpy="$(py "python-gil-$GIL")"
say "ft: $ftpy; gil: $gilpy"
if [ "$plat" = win ]; then say "executables at the root of the trees: $(ls "$root"/components/python-*/*.exe | tr '\n' ' ')"; fi
"$ftpy" -c 'import sys, sysconfig; print(sys.version, sysconfig.get_config_var("Py_GIL_DISABLED"))'
"$gilpy" -c 'import sys; print(sys.version)'
if [ "$plat" = mac ]; then
    lib="$(ls "$root/components/python-ft-$FT/lib/"libpython3*t.dylib | head -1)"
    say "libpython as uv placed it: $(otool -D "$lib" | tail -1)"
    for f in "$ftpy" "$gilpy"; do say "-- $(basename "$(dirname "$(dirname "$f")")") bin: $(otool -L "$(readlink -f "$f")" | tail -n +2 | awk '{print $1}' | tr '\n' ' ')"; done
    install_name_tool -id "@rpath/$(basename "$lib")" "$lib"
    codesign --force --sign - "$lib"
    say "libpython for the program: $(otool -D "$lib" | tail -1)"
fi
end

begin 'frontend dependencies (npm install)'
(cd "$repo/frontend" && npm install --no-fund --no-audit --loglevel=error)
end

begin 'the program (cargo, release)'
export PYO3_PYTHON="$ftpy"
# The build's own runtime: where the shipped nodes are built. Never the one of a user below.
export GOOFI_RUNTIME="$work/build-runtime"
case "$plat" in
    linux) link=(-C "link-arg=-Wl,-rpath,\$ORIGIN/../../components/python-ft-$FT/lib") ;;
    mac) link=(-C "link-arg=-Wl,-rpath,@executable_path/../../components/python-ft-$FT/lib") ;;
    win) link=() ;;
esac
# uv rewrites a tree's sysconfig for the place it installs it to; the tree was moved after that.
say "ft sysconfig LIBDIR: $("$ftpy" -c 'import sysconfig; print(sysconfig.get_config_var("LIBDIR"))'); base_prefix: $("$ftpy" -c 'import sys; print(sys.base_prefix)')"
if [ "$plat" != win ]; then
    # pyo3 takes the link directory from that sysconfig: the tree's own lib directory is added.
    # Encoded: the macOS root has a space (`Application Support`), which RUSTFLAGS splits at.
    CARGO_ENCODED_RUSTFLAGS="$(printf -- '-L\037native=%s' "$root/components/python-ft-$FT/lib")"
    export CARGO_ENCODED_RUSTFLAGS
fi
features=()
if [ "$plat" = win ] && [ -z "${CPAL_ASIO_DIR:-}" ]; then
    features=(--no-default-features --features python)
    say "no ASIO SDK on this runner: the program is built without the asio feature"
fi
# `${a[@]+"${a[@]}"}`: an empty array under `set -u` in the bash 3 of macOS.
build() { cargo rustc --release -p goofi-cli --bin goofi ${features[@]+"${features[@]}"} -- ${link[@]+"${link[@]}"} >"$work/build.log" 2>&1; }
failed() { grep -nE '^error|error(\[|:)|fatal error|panicked' "$work/build.log" | head -30; }
if ! build; then
    failed
    # asio-sys alone: the program is built again without the asio feature, and says so.
    if [ "$plat" = win ] && [ ${#features[@]} -eq 0 ] && grep -q 'custom build command for `asio-sys' "$work/build.log" \
        && ! grep -q 'custom build command for `goofi-' "$work/build.log"; then
        say "ASIO: asio-sys does not build on this runner (above); the program is built without the asio feature"
        features=(--no-default-features --features python)
        if ! build; then failed; tail -40 "$work/build.log"; exit 1; fi
    else
        tail -40 "$work/build.log"
        exit 1
    fi
fi
grep -vE '^\s+(Compiling|Downloaded|Downloading|Fresh) ' "$work/build.log" | tail -20
if grep -n '^warning' "$work/build.log"; then say 'the release build has warnings'; fi
target="${CARGO_TARGET_DIR:-$repo/target}"
cp "$target/release/goofi$exe" "$root/versions/$version/"
if [ "$plat" = win ]; then
    # The interpreter is an import of the program: Windows looks for it beside the program.
    cp "$root/components/python-ft-$FT/"python3*.dll "$root/versions/$version/"
    for dll in vcruntime140.dll vcruntime140_1.dll; do
        if [ -f "/c/Windows/System32/$dll" ]; then cp "/c/Windows/System32/$dll" "$root/versions/$version/"; fi
    done
fi
ls -l "$root/versions/$version"
end

begin 'the goofi wheel for each interpreter (maturin)'
for pair in "ft:$ftpy" "gil:$gilpy"; do
    label="${pair%%:*}"
    out="$work/wheels/$label"
    mkdir -p "$out"
    # From outside the checkout, as goofi-init builds it.
    (cd "$work" && "$uv" tool run maturin build --release -i "${pair#*:}" -o "$out" -m "$repo/backend/goofi-pymod/Cargo.toml" 2>&1 | tail -3)
    "$uv" pip install --python "${pair#*:}" "$out"/*.whl 2>&1 | tail -2
done
end

begin "the bundles' packages"
shared=()
gilonly=()
for f in "$repo"/node-bundles/*/requirements.txt; do shared+=(-r "$f"); done
for f in "$repo"/node-bundles/*/requirements-gil.txt; do gilonly+=(-r "$f"); done
install_set() {
    local label="$1" python="$2"
    shift 2
    say "-- $label: the whole set"
    if "$uv" pip install --python "$python" "$@" >"$work/pip-$label.log" 2>&1; then
        say "-- $label: installed"
    else
        tail -15 "$work/pip-$label.log"
        say "-- $label: the whole set failed; each requirement file alone:"
        while [ $# -gt 0 ]; do
            if "$uv" pip install --python "$python" "$1" "$2" >"$work/pip-one.log" 2>&1; then
                say "   ok   $2"
            else
                say "   FAIL $2 :: $(grep -vE '^\s*$' "$work/pip-one.log" | tail -4 | tr '\n' ' ')"
            fi
            shift 2
        done
    fi
    grep -E '^\s*(Built|Building) ' "$work/pip-$label.log" | sed "s/^/   from source ($label): /" || true
}
install_set ft "$ftpy" ${shared[@]+"${shared[@]}"}
install_set gil "$gilpy" ${shared[@]+"${shared[@]}"} ${gilonly[@]+"${gilonly[@]}"}
end

begin 'sizes'
pack() {
    local dir="$1"
    local files disk packed
    files="$(find "$dir" -type f | wc -l | tr -d ' ')"
    disk="$(du -sk "$dir" | cut -f1)"
    packed="$(tar -cf - -C "$(dirname "$dir")" "$(basename "$dir")" | gzip -6 | wc -c | tr -d ' ')"
    say "size ${dir#"$root"/}: files=$files disk=$((disk / 1024)) MiB packed(tar.gz -6)=$((packed / 1048576)) MiB"
}
pack "$root/versions/$version"
for c in "$root"/components/*; do pack "$c"; done
end

begin 'what the program needs from the system'
prog="$root/versions/$version/goofi$exe"
case "$plat" in
    linux)
        readelf -d "$prog" | grep -E 'NEEDED|RPATH|RUNPATH'
        say "glibc symbol versions: $(objdump -T "$prog" | grep -oE 'GLIBC_[0-9.]+' | sort -uV | tail -3 | tr '\n' ' ')"
        ;;
    mac) otool -L "$prog"; otool -l "$prog" | grep -A2 LC_RPATH ;;
    win) say "(the imports of a PE file are listed by the policy stage)" ;;
esac
end
