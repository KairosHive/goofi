#!/usr/bin/env bash
# The gate of a distribution (`goofi-init dist <dir>`): in a home of its own, on a PATH whose
# cargo, rustc, uv, node, npm, git, pip and python are decoys, and under variables that name a
# foreign Python and a foreign uv config, it starts, builds a Rust node the user wrote and loads
# a Python node. It runs no decoy, and leaves no directory of those tools in the home.
#
#   tests/dist.sh <dir>
set -euo pipefail
dist=$(cd "$1" && pwd)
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
for tool in cargo rustc rustup uv node npm git pip python python3; do
    printf '#!/bin/sh\necho "$0 $*" >> "%s/decoy/ran"\nexit 1\n' "$home" > "$home/decoy/$tool"
done
chmod +x "$home/decoy"/*
cat > "$home/.goofi/custom/DistRust.rs" <<'EOF'
use goofi_core::SlotType;
use goofi_sdk::signal::{Inputs, Manifest, Node, NodeCtx, NodeResult, OutputDecl, Outputs, Params, SlotDecl, Tag};

#[derive(Default)]
struct DistRust;

impl Node for DistRust {
    fn process(&mut self, inp: &Inputs<'_>, out: &mut Outputs<'_>, _c: &mut NodeCtx, _p: &Params<'_>) -> NodeResult {
        out.set("out", inp.get("input").ok_or("`input` is required")?.clone());
        Ok(())
    }
}

static MANIFEST: Manifest = Manifest {
    tags: &[Tag::Control],
    doc: "An array passed through whole.",
    inputs: &[SlotDecl { name: "input", kind: SlotType::Array, trigger_process: true, multi: false, required: true }],
    outputs: &[OutputDecl { name: "out", kind: SlotType::Array }],
    params: &[],
    producer: false,
};

goofi_sdk::signal::export!(DistRust, MANIFEST);
EOF
cat > "$home/.goofi/custom/dist_python.py" <<'EOF'
import numpy as np
import goofi


class DistPython(goofi.SignalNode):
    """An array passed through whole."""

    INPUTS = {"data": goofi.InputSlot(goofi.DataType.ARRAY, required=True)}
    OUTPUTS = {"out": goofi.DataType.ARRAY}

    def process(self, data):
        return np.asarray(data.data), data
EOF

# goofi's own overrides are gone, and the variables of the other tools name nothing that exists.
if ! env -u GOOFI_RUNTIME -u GOOFI_HOME -u XDG_DATA_HOME \
    PATH="$path" HOME="$home" USERPROFILE="$home" LOCALAPPDATA="$home/AppData/Local" APPDATA="$home/AppData/Roaming" \
    PYTHONHOME="$home/none" PYTHONPATH="$home/none" UV_CONFIG_FILE="$home/none" \
    GOOFI_BOOT_ONLY=1 "$dist/goofi" --headless > "$home/.goofi/boot.log" 2>&1 < /dev/null; then
    cat "$home/.goofi/boot.log"
    echo "dist: goofi did not start"
    exit 1
fi
cat "$home/.goofi/boot.log"
for node in signal:DistRust signal:DistPython; do
    if ! grep -q "node types:.*$node" "$home/.goofi/boot.log" || grep -q "node \`$node\` unavailable" "$home/.goofi/boot.log"; then
        echo "dist: $node is not available"
        exit 1
    fi
done
# The interpreter's library is the distribution's, not the install the build linked against.
case "$(uname -s)" in
    Linux) lib=$(ldd "$dist/goofi" | grep libpython) ;;
    Darwin) lib=$(DYLD_PRINT_LIBRARIES=1 "$dist/goofi" help 2>&1 | grep libpython) ;;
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
# Outside goofi's two directories, where a tool's own home or cache would be.
stray=$(find "$home" \( -path "$home/.goofi" -o -path "$data" -o -path "$home/decoy" \) -prune -o \
    \( -name .cargo -o -name .rustup -o -name .npm -o -name npm-cache -o -name uv -o -name pip \) -print)
if [ -n "$stray" ]; then
    echo "dist: goofi wrote to a tool's own directory:"
    echo "$stray"
    exit 1
fi
echo "dist: passed"
