#!/usr/bin/env bash
# The gate of the release files (`goofi-dist <dir>`): `install.sh` installs them as an agent
# drives it, with no terminal: it changes nothing until a variable names the action, then
# installs into the directory and with the home that two more name, and a new terminal finds
# the program. Then, on a PATH whose build
# tools, uv, node, npm, git, pip and python
# are decoys, and under variables that name a foreign Python and a foreign uv config, goofi
# starts three times in that home, which it reads beside the program, builds two Rust nodes
# the user wrote and loads a Python node. Its first
# start fetches the two Pythons and numpy into the home: the gate needs the network. It runs no
# decoy, reads no site-packages of the user, leaves no directory of those tools in the home, and
# keeps no cache entry that its last run did not use. It writes nothing into the distribution.
# The installer then updates it, and it starts again in a home that
# `GOOFI_HOME` names, where it makes everything anew. The installer then removes it: the
# program, its place on PATH and what goofi made in its home go, and the user's files stay.
#
#   tests/dist.sh <dir>
set -euo pipefail
from=file://$(cd "$1" && pwd -P)
home=$(mktemp -d)
# A decoy records its call and fails. Windows starts no script by a bare name: there the tools
# are only absent. `system` is the PATH of the installer: the shell's tools, and no goofi.
case "$(uname -s)" in
    Darwin | Linux) path=$home/decoy:/usr/bin:/bin system=/usr/bin:/bin ;;
    *) home=$(cygpath -m "$home") path=/c/Windows/System32:/c/Windows system=/usr/bin:/bin:$path:/c/Windows/System32/WindowsPowerShell/v1.0 from=file:///$(cygpath -am "$1") ;;
esac
# The place of the program and the home of goofi, neither the installer's default: the
# installer finds the program again only by what it put on the PATH of new terminals, and goofi
# its home only by what the installer wrote beside the program. And a start file of the user,
# with a byte that is no text and with blank lines at its end: the installer leaves it whole.
place=$home/programs/goofi kept=$home/studio
printf 'export MINE="\351"\n\n\n' > "$home/.profile" && cp "$home/.profile" "$home/mine"
# The home goes at the end, and the goofi of the gate before it, where a new terminal still
# finds it: on Windows the PATH of the user names it. The distribution is read-only during the
# starts, and a removal needs it writable: an early end gives that back.
trap '[ -z "$(found)" ] || { chmod -R u+w "$place"; install GOOFI_INSTALLER_MODE=uninstall > /dev/null 2>&1 || :; }; rm -rf "$home"' EXIT

# The installer, in the home of the gate and on a PATH with no goofi of this machine, with the
# variables that a call gives and no other of its own. The first install names the places. A
# call after it finds that goofi as a user's second call does. The shell is one with no file of
# its own here, so the profile alone takes the PATH.
install() {
    env -u GOOFI_INSTALLER_MODE -u GOOFI_INSTALL -u GOOFI_HOME -u GOOFI_REMOVE_FILES -u ZDOTDIR PATH="$system" HOME="$home" SHELL=/bin/sh GOOFI_FROM="$from" "$@" sh "$(dirname "$0")/../install.sh"
}
# The directory that a new terminal of this home finds goofi in: Windows keeps the PATH of the
# user in the registry, and a login shell reads the profile elsewhere.
found() {
    case "$(uname -s)" in
        Darwin | Linux) env -i HOME="$home" PATH="$system" sh -l -c 'command -v goofi' 2> /dev/null | sed 's|/goofi$||' ;;
        *) reg query 'HKCU\Environment' //v Path | tr -d '\r' | tr ';' '\n' | grep -iF "$(cygpath -w "$home")" | sed 's/^ *Path *REG_[A-Z_]* *//' | cygpath -m -f - ;;
    esac
}
# What a removal left of that: the line in a start file, the entry in the registry.
left() {
    case "$(uname -s)" in
        Darwin | Linux) LC_ALL=C grep -as '# goofi$' "$home/.profile" "$home/.bashrc" "$home/.zshrc" || : ;;
        *) found ;;
    esac
}
# With no action named, the installer says how to name one and changes nothing. An action
# that it does not offer stops it, and so does a second place beside the goofi that is there.
if ! install > "$home/asked" || ! grep -q "GOOFI_INSTALLER_MODE=install " "$home/asked" || [ -e "$home/.local" ] || [ -n "$(found)" ] || install GOOFI_INSTALLER_MODE=update > "$home/asked" 2>&1 || ! grep -q "is no action here" "$home/asked"; then
    cat "$home/asked"
    echo "dist: with no action the installer did not print its actions or changed something, or it ran an action that it does not offer"
    exit 1
fi
install GOOFI_INSTALL="$place" GOOFI_HOME="$kept" GOOFI_INSTALLER_MODE=install
if install GOOFI_INSTALL="$home/second" GOOFI_INSTALLER_MODE=install > "$home/asked" 2>&1 || ! grep -q "leave GOOFI_INSTALL out" "$home/asked" || [ -e "$home/second" ]; then
    cat "$home/asked"
    echo "dist: the installer made a second goofi beside the one in $place"
    exit 1
fi
dist=$(cd "$place" && pwd -P)
if [ "$(found)" != "$dist" ] && [ "$(found)" != "$place" ]; then
    echo "dist: a new terminal does not find goofi in $dist, but in: $(found)"
    exit 1
fi
mkdir -p "$kept/custom" "$home/decoy"
# The distribution holds what goofi cannot make, and no start writes into it: its files are not
# writable (where the system holds this user to that), and none is dated after this mark.
chmod -R a-w "$dist" && touch "$home/held"
for tool in cargo rustc rustup cc gcc clang ld uv node npm git pip python python3; do
    printf '#!/bin/sh\necho "$0 $*" >> "%s/decoy/ran"\nexit 1\n' "$home" > "$home/decoy/$tool"
done
chmod +x "$home/decoy"/*
# Two Rust nodes and a Python node of the user.
cp "$(dirname "$0")/../backend/goofi-tests/fixtures/plugins/example/nodes/PluginNumber.rs" "$kept/custom/"
sed 's/PluginNumber/PluginKept/g' "$kept/custom/PluginNumber.rs" > "$kept/custom/PluginKept.rs"
cat > "$kept/custom/dist_python.py" <<'EOF'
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
    goofi GOOFI_BOOT_ONLY=1 "$1" --headless > "$kept/boot.log" 2>&1 < /dev/null
}
# How many entries the cache `$1` of the home's runtime holds.
caches() {
    find "$kept"/runtime/*/build/"$1" -mindepth 1 -maxdepth 1 ! -name '.*' | wc -l | tr -d ' '
}
# How many lines the memos hold: one for each memo that the first start made and no start made again.
memos() {
    cat "$kept"/runtime/*/build/probes/* | wc -l | tr -d ' '
}
# The second start makes no environment again. It goes through a link where the system has one.
# Before it, the user changes one Rust node, and each memo gets a line that only it has.
link=$dist/goofi
[ -e "$dist/goofi.exe" ] || { link=$home/decoy/goofi-link && ln -s "$dist/goofi" "$link"; }
boot "$dist/goofi" && probes=$(caches probes) && echo "// changed" >> "$kept/custom/PluginNumber.rs"
# What a Python that reads the site-packages of the user runs at its start: a decoy too, for
# each Python that the first start fetched, and so for every start after it.
for python in "$kept"/runtime/python/*/bin/python3 "$kept"/runtime/python/*/python.exe; do
    [ -x "$python" ] || continue
    site=$(HOME="$home" APPDATA="$home/AppData/Roaming" "$python" -B -s -c 'import site; print(site.getusersitepackages())' | tr -d '\r')
    mkdir -p "$site" && echo "open(r'$home/decoy/ran', 'a').write('usercustomize in $site\n')" > "$site/usercustomize.py"
done
[ -n "${site:-}" ] || { echo "dist: the first start left no Python in the home"; exit 1; }
for memo in "$kept"/runtime/*/build/probes/*; do [ ! -f "$memo" ] || echo >> "$memo"; done
if [ -z "${probes:-}" ] || ! boot "$link" || grep -q "Creating the Python" "$kept/boot.log"; then
    cat "$kept/boot.log"
    echo "dist: goofi did not start twice, or made its environments again at the second start"
    exit 1
fi
# The third start is by the program's name, with its directory on PATH as a new terminal has
# it. It builds nothing, and its caches hold what the
# run before it used and no more: every memo of the first run, the build of the node that stayed
# and the second build of the node that changed. The sweep is for a goofi alone: no other runs
# on this machine.
if ! (path=$path:$dist && boot goofi) || grep -q "Building native node" "$kept/boot.log" || [ "$probes" = 0 ] || [ "$(memos)" != "$probes" ] || [ "$(caches out)" != 2 ]; then
    cat "$kept/boot.log"
    echo "dist: goofi did not start by its command, or the third start built a node, or the caches do not hold what the last run used: $probes memos, $(memos) of them kept; $(caches out) node builds. Does another goofi run?"
    exit 1
fi
cat "$kept/boot.log"
for node in signal:LFO signal:PluginNumber signal:PluginKept signal:DistPython; do
    if ! grep -q "node types:.*$node" "$kept/boot.log" || grep -q "node \`$node\` unavailable" "$kept/boot.log"; then
        echo "dist: $node is not available"
        exit 1
    fi
done
# A node built after the scan runs in a child of its own, which loads it as this one does.
if ! goofi "$dist/goofi" host describe "$kept"/runtime/*/build/out/*/PluginNumber > /dev/null; then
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
    Darwin) lib=$(otool -L "$dist/goofi" | grep libpython | grep -v '@loader_path/' || true) && lib=${lib:-$dist} ;;
    *) lib=$dist ;;
esac
if [ "${lib#*"$dist"/}" = "$lib" ] && [ "$lib" != "$dist" ]; then
    echo "dist: the program loads an interpreter outside the distribution: $lib"
    exit 1
fi
# goofi keeps files in the distribution and in its home: not where a tool has its own
# home or cache, not in a data directory of the system, not at the names that the variables gave.
stray=$(find "$home" \( -path "$kept" -o -path "$place" -o -path "$home/decoy" -o -path "$home/AppData/Local/Temp" \) -prune -o \
    \( -name .cargo -o -name .rustup -o -name .npm -o -name npm-cache -o -name uv -o -name pip -o -name none -o -name 'goofi*' \) -print)
# What the distribution ships stays in it: the home's runtime holds no runtime library, and the
# builds of the user's nodes alone. A start writes nothing beside a shipped node file.
stray=$stray$(find "$kept/runtime" -path '*/build/rt' -print -o -path '*/build/out/*/*' -prune ! -name 'Plugin*' -print)
stray=$stray$(find "$dist" -newer "$home/held")
if [ -n "$stray" ] || ! ls -d "$kept"/runtime/*/python/nodes > /dev/null; then
    echo "dist: files of goofi are not in their place, a start wrote into the distribution, or the home holds no environments:"
    echo "$stray"
    exit 1
fi
# The installer updates the goofi that is installed, here one that names an older version. And
# what a start makes, goofi makes again: in a home that the variable names it starts as the
# first time, now with the decoys of the user's site-packages in place, and writes nothing
# into the home of before.
chmod -R u+w "$dist" && echo 0 > "$dist/version" && install GOOFI_INSTALLER_MODE=update
other=$home/other && mkdir "$other" && cp -R "$kept/custom" "$other/custom" && touch "$home/held"
if [ "$(cat "$dist/version")" = 0 ] || ! (path=$path:$dist && goofi GOOFI_HOME="$other" GOOFI_BOOT_ONLY=1 goofi --headless > "$other/boot.log" 2>&1 < /dev/null) \
    || ! grep -q "Creating the Python" "$other/boot.log" || ! grep -q "node types:.*signal:DistPython" "$other/boot.log" || [ -n "$(find "$kept" -newer "$home/held")" ]; then
    cat "$other/boot.log"
    echo "dist: the installer did not update goofi, or goofi did not start in the home that GOOFI_HOME names, or wrote into another"
    exit 1
fi
if [ -e "$home/decoy/ran" ]; then
    echo "dist: goofi ran a tool of the machine:"
    cat "$home/decoy/ran"
    exit 1
fi
# The installer removes goofi: the program, its place on
# PATH and what goofi made in the home of the install. The user's files there stay, and so does
# the home that the variable named. goofi never made the default home.
install GOOFI_INSTALLER_MODE=uninstall
if [ -e "$dist" ] || [ -n "$(left)" ] || [ -e "$kept/runtime" ] || [ ! -f "$kept/custom/PluginNumber.rs" ] || [ ! -d "$other/runtime" ] || [ -e "$home/.goofi" ] || ! cmp -s "$home/.profile" "$home/mine"; then
    echo "dist: the installer did not remove goofi, or removed or changed files of the user: on PATH '$(left)'"
    ls -A "$home" "$kept" "$other" "$home/programs"
    exit 1
fi
echo "dist: passed"
