#!/usr/bin/env bash
# Start goofi from a checkout: provision what is missing, build, and run. Arguments go to goofi.
set -e
cd "$(dirname "${BASH_SOURCE[0]}")"
command -v cargo >/dev/null || { echo "goofi needs cargo on PATH: install rustup from https://rustup.rs" >&2; exit 1; }
cargo run -p goofi-init
exec cargo run -- "$@"
