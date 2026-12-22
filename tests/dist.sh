#!/usr/bin/env bash
# The gate of a distribution (`goofi-init dist <dir>`): in a home of its own, on a PATH whose
# build tools, uv, node, npm, git, pip and python are decoys, and under variables that name a
# foreign Python and a foreign uv config, it starts twice, builds a Rust node the user wrote and
# loads a Python node. It runs no decoy, reads no site-packages of the user, and leaves no
# directory of those tools in the home.
#
#   tests/dist.sh <dir>
set -euo pipefail
dist=$(cd "$1" && pwd -P)
home=$(mktemp -d)
# A decoy records its call and fails. Windows starts no script by a bare name: there the tools
# are only absent.
case "$(uname -s)" in
    Darwin) path=$home/decoy:/usr/bin:/bin data="$home/Library/Application Support/goofi" ;;
    Linux) path=$home/decoy:/usr/bin:/bin data="$home/.local/share/goofi" ;;
    *) home=$(cygpath -m "$home") path=/c/Windows/System32:/c/Windows data="$home/AppData/Local/goofi" ;;
esac
trap 'rm -rf "$home"' EXIT

mkdir -p "$home/.goofi/custom" "$home/decoy"
for tool in cargo rustc rustup cc gcc clang ld uv node npm git pip python python3; do
    printf '#!/bin/sh\necho "$0 $*" >> "%s/decoy/ran"\nexit 1\n' "$home" > "$home/decoy/$tool"
done
chmod +x "$home/decoy"/*
# What a Python that reads the site-packages of the user runs at its start: a decoy too.
for python in "$dist"/python/*/bin/python3 "$dist"/python/*/python.exe; do
    [ -x "$python" ] || continue
    site=$(HOME="$home" APPDATA="$home/AppData/Roaming" "$python" -c 'import site; print(site.getusersitepackages())' | tr -d '\r')
    mkdir -p "$site" && echo "open(r'$home/decoy/ran', 'a').write('usercustomize in $site\n')" > "$site/usercustomize.py"
done
# A Rust node and a Python node of the user.
cp "$(dirname "$0")/../backend/goofi-tests/fixtures/plugins/example/nodes/PluginNumber.rs" "$home/.goofi/custom/"
cat > "$home/.goofi/custom/dist_python.py" <<'EOF'
import goofi


class DistPython(goofi.SignalNode):
    """An array passed through whole."""

    INPUTS = {"data": goofi.InputSlot(goofi.DataType.ARRAY, required=True)}
    OUTPUTS = {"out": goofi.DataType.ARRAY}

    def process(self, data):
        return data.data, data
EOF

# The variables of the other tools, and of a checkout's runtime, name nothing that exists.
boot() {
    env -u GOOFI_HOME -u XDG_DATA_HOME \
        PATH="$path" HOME="$home" USERPROFILE="$home" LOCALAPPDATA="$home/AppData/Local" APPDATA="$home/AppData/Roaming" \
        PYTHONHOME="$home/none" PYTHONPATH="$home/none" UV_CONFIG_FILE="$home/none" GOOFI_RUNTIME="$home/none" \
        GOOFI_BOOT_ONLY=1 "$1" --headless > "$home/.goofi/boot.log" 2>&1 < /dev/null
}
# The second start makes no environment again. It goes through a link where the system has one.
link=$dist/goofi
[ -e "$dist/goofi.exe" ] || { link=$home/goofi-link && ln -s "$dist/goofi" "$link"; }
if ! boot "$dist/goofi" || ! boot "$link" || grep -q "Creating a Python" "$home/.goofi/boot.log"; then
    cat "$home/.goofi/boot.log"
    echo "dist: goofi did not start twice, or made its environments again at the second start"
    exit 1
fi
cat "$home/.goofi/boot.log"
for node in signal:PluginNumber signal:DistPython; do
    if ! grep -q "node types:.*$node" "$home/.goofi/boot.log" || grep -q "node \`$node\` unavailable" "$home/.goofi/boot.log"; then
        echo "dist: $node is not available"
        exit 1
    fi
done
# The interpreter's library is the distribution's, not the install the build linked against.
case "$(uname -s)" in
    Linux) lib=$(ldd "$dist/goofi" | grep libpython || true) ;;
    Darwin) lib=$(HOME="$home" DYLD_PRINT_LIBRARIES=1 "$dist/goofi" help 2>&1 | grep libpython || true) ;;
    *) lib=$dist ;;
esac
if [ "${lib#*"$dist"/python/}" = "$lib" ] && [ "$lib" != "$dist" ]; then
    echo "dist: the program loads an interpreter outside the distribution: $lib"
    exit 1
fi
if [ -e "$home/decoy/ran" ]; then
    echo "dist: goofi ran a tool of the machine:"
    cat "$home/decoy/ran"
    exit 1
fi
# Outside goofi's two directories, where a tool's own home or cache would be, and at the names
# that the variables gave.
stray=$(find "$home" \( -path "$home/.goofi" -o -path "$data-*" -o -path "$home/decoy" \) -prune -o \
    \( -name .cargo -o -name .rustup -o -name .npm -o -name npm-cache -o -name uv -o -name pip -o -name none \) -print)
if [ -n "$stray" ]; then
    echo "dist: goofi wrote to a tool's own directory:"
    echo "$stray"
    exit 1
fi
echo "dist: passed"
