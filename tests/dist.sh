#!/usr/bin/env bash
# The gate of the release files (`goofi-dist <dir>`): `install.sh` installs them in a home of
# its own, as a user does. Then, on a PATH whose build tools, uv, node, npm, git, pip and python
# are decoys, and under variables that name a foreign Python and a foreign uv config, goofi
# starts three times, builds two Rust nodes the user wrote and loads a Python node. Its first
# start fetches the two Pythons and numpy into the home: the gate needs the network. It runs no
# decoy, reads no site-packages of the user, leaves no directory of those tools in the home, and
# keeps no cache entry that its last run did not use. It writes nothing into the distribution.
# The installer then updates it, and it starts again with what it made in the home gone.
#
#   tests/dist.sh <dir>
set -euo pipefail
from=file://$(cd "$1" && pwd -P)
home=$(mktemp -d)
# A decoy records its call and fails. Windows starts no script by a bare name: there the tools
# are only absent.
case "$(uname -s)" in
    Darwin | Linux) path=$home/decoy:/usr/bin:/bin ;;
    *) home=$(cygpath -m "$home") path=/c/Windows/System32:/c/Windows from=file:///$(cygpath -am "$1") ;;
esac
# The home goes at the end. The distribution is read-only during the starts, and a removal
# needs it writable: an early end gives that back.
trap '[ ! -d "$home/.local/share/goofi" ] || chmod -R u+w "$home/.local/share/goofi"; rm -rf "$home"' EXIT

# Its places are named: the installer would else update a goofi that this machine's PATH holds.
install() {
    HOME="$home" GOOFI_INSTALL="$home/.local/share/goofi" GOOFI_BIN="$home/.local/bin" GOOFI_FROM="$from" sh "$(dirname "$0")/../install.sh" -y
}
install
dist=$(cd "$home/.local/share/goofi" && pwd -P) bin=$(cd "$home/.local/bin" && pwd -P)
mkdir -p "$home/.goofi/custom" "$home/decoy"
# The distribution holds what goofi cannot make, and no start writes into it: its files are not
# writable (where the system holds this user to that), and none is dated after this mark.
chmod -R a-w "$dist" && touch "$home/held"
for tool in cargo rustc rustup cc gcc clang ld uv node npm git pip python python3; do
    printf '#!/bin/sh\necho "$0 $*" >> "%s/decoy/ran"\nexit 1\n' "$home" > "$home/decoy/$tool"
done
chmod +x "$home/decoy"/*
# Two Rust nodes and a Python node of the user.
cp "$(dirname "$0")/../backend/goofi-tests/fixtures/plugins/example/nodes/PluginNumber.rs" "$home/.goofi/custom/"
sed 's/PluginNumber/PluginKept/g' "$home/.goofi/custom/PluginNumber.rs" > "$home/.goofi/custom/PluginKept.rs"
cat > "$home/.goofi/custom/dist_python.py" <<'EOF'
import goofi


class DistPython(goofi.SignalNode):
    """An array passed through whole."""

    INPUTS = {"data": goofi.InputSlot(goofi.DataType.ARRAY, required=True)}
    OUTPUTS = {"out": goofi.DataType.ARRAY}

    def process(self, data):
        return data.data, data
EOF

# The variables of the other tools name nothing that exists.
goofi() {
    env -u GOOFI_HOME \
        PATH="$path" HOME="$home" USERPROFILE="$home" LOCALAPPDATA="$home/AppData/Local" APPDATA="$home/AppData/Roaming" \
        PYTHONHOME="$home/none" PYTHONPATH="$home/none" UV_CONFIG_FILE="$home/none" "$@"
}
boot() {
    goofi GOOFI_BOOT_ONLY=1 "$1" --headless > "$home/.goofi/boot.log" 2>&1 < /dev/null
}
# How many entries the cache `$1` of the home's runtime holds.
caches() {
    find "$home"/.goofi/runtime/*/build/"$1" -mindepth 1 -maxdepth 1 ! -name '.*' | wc -l | tr -d ' '
}
# How many lines the memos hold: one for each memo that the first start made and no start made again.
memos() {
    cat "$home"/.goofi/runtime/*/build/probes/* | wc -l | tr -d ' '
}
# The second start makes no environment again. It goes through a link where the system has one.
# Before it, the user changes one Rust node, and each memo gets a line that only it has.
link=$dist/goofi
[ -e "$dist/goofi.exe" ] || { link=$home/decoy/goofi-link && ln -s "$dist/goofi" "$link"; }
boot "$dist/goofi" && probes=$(caches probes) && echo "// changed" >> "$home/.goofi/custom/PluginNumber.rs"
# What a Python that reads the site-packages of the user runs at its start: a decoy too, for
# each Python that the first start fetched, and so for every start after it.
for python in "$home"/.goofi/runtime/*/python/installs/*/bin/python3 "$home"/.goofi/runtime/*/python/installs/*/python.exe; do
    [ -x "$python" ] || continue
    site=$(HOME="$home" APPDATA="$home/AppData/Roaming" "$python" -B -s -c 'import site; print(site.getusersitepackages())' | tr -d '\r')
    mkdir -p "$site" && echo "open(r'$home/decoy/ran', 'a').write('usercustomize in $site\n')" > "$site/usercustomize.py"
done
[ -n "${site:-}" ] || { echo "dist: the first start left no Python in the home"; exit 1; }
for memo in "$home"/.goofi/runtime/*/build/probes/*; do [ ! -f "$memo" ] || echo >> "$memo"; done
if [ -z "${probes:-}" ] || ! boot "$link" || grep -q "Creating the Python" "$home/.goofi/boot.log"; then
    cat "$home/.goofi/boot.log"
    echo "dist: goofi did not start twice, or made its environments again at the second start"
    exit 1
fi
# The third start is by the command the installer wrote, with its directory on PATH for this
# start alone. It builds nothing, and its caches hold what the
# run before it used and no more: every memo of the first run, the build of the node that stayed
# and the second build of the node that changed. The sweep is for a goofi alone: no other runs
# on this machine.
if ! (path=$path:$bin && boot goofi) || grep -q "Building native node" "$home/.goofi/boot.log" || [ "$probes" = 0 ] || [ "$(memos)" != "$probes" ] || [ "$(caches out)" != 2 ]; then
    cat "$home/.goofi/boot.log"
    echo "dist: goofi did not start by its command, or the third start built a node, or the caches do not hold what the last run used: $probes memos, $(memos) of them kept; $(caches out) node builds. Does another goofi run?"
    exit 1
fi
cat "$home/.goofi/boot.log"
for node in signal:LFO signal:PluginNumber signal:PluginKept signal:DistPython; do
    if ! grep -q "node types:.*$node" "$home/.goofi/boot.log" || grep -q "node \`$node\` unavailable" "$home/.goofi/boot.log"; then
        echo "dist: $node is not available"
        exit 1
    fi
done
# A node built after the scan runs in a child of its own, which loads it as this one does.
if ! goofi "$dist/goofi" host describe "$home"/.goofi/runtime/*/build/out/*/PluginNumber > /dev/null; then
    echo "dist: the child of a hosted node does not load the user's node"
    exit 1
fi
# With no goofi running, the program runs an `env` op itself: both environments, made.
if [ "$(goofi "$dist/goofi" env list | grep -c '"made":true')" != 2 ]; then
    echo "dist: \`goofi env list\` with no goofi running does not show both environments made"
    exit 1
fi
# The interpreter's library is the distribution's, not the install the build linked against.
case "$(uname -s)" in
    Linux) lib=$(ldd "$dist/goofi" | grep libpython || true) ;;
    Darwin) lib=$(HOME="$home" DYLD_PRINT_LIBRARIES=1 "$dist/goofi" help 2>&1 | grep libpython || true) ;;
    *) lib=$dist ;;
esac
if [ "${lib#*"$dist"/}" = "$lib" ] && [ "$lib" != "$dist" ]; then
    echo "dist: the program loads an interpreter outside the distribution: $lib"
    exit 1
fi
# goofi keeps files in the distribution and in its home, `.goofi`: not where a tool has its own
# home or cache, not in a data directory of the system, not at the names that the variables gave.
stray=$(find "$home" \( -path "$home/.goofi" -o -path "$home/.local/share/goofi" -o -path "$home/.local/bin" -o -path "$home/decoy" -o -path "$home/AppData/Local/Temp" \) -prune -o \
    \( -name .cargo -o -name .rustup -o -name .npm -o -name npm-cache -o -name uv -o -name pip -o -name none -o -name 'goofi*' \) -print)
# What the distribution ships stays in it: the home's runtime holds no runtime library, and the
# objects of the user's nodes alone. A start writes nothing beside a shipped node file.
stray=$stray$(find "$home/.goofi/runtime" -path '*/build/rt' -print -o -path '*/build/out/*/*' -prune ! -name 'Plugin*' -print)
stray=$stray$(find "$dist" -newer "$home/held")
if [ -n "$stray" ] || ! ls -d "$home"/.goofi/runtime/*/python/nodes > /dev/null; then
    echo "dist: files of goofi are not in their place, a start wrote into the distribution, or the home holds no environments:"
    echo "$stray"
    exit 1
fi
# The installer updates the goofi that is installed, here one that names an older version. And
# what a start makes, goofi makes again: with the home's runtime gone it starts as the first
# time, now with the decoys of the user's site-packages in place.
chmod -R u+w "$dist" && echo 0 > "$dist/version" && install
rm -rf "$home/.goofi/runtime"
if [ "$(cat "$dist/version")" = 0 ] || ! (path=$path:$bin && boot goofi) || ! grep -q "Creating the Python" "$home/.goofi/boot.log" || ! grep -q "node types:.*signal:DistPython" "$home/.goofi/boot.log"; then
    cat "$home/.goofi/boot.log"
    echo "dist: the installer did not update goofi, or goofi did not start again with the home's runtime gone"
    exit 1
fi
if [ -e "$home/decoy/ran" ]; then
    echo "dist: goofi ran a tool of the machine:"
    cat "$home/decoy/ran"
    exit 1
fi
echo "dist: passed"
