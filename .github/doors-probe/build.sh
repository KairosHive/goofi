#!/usr/bin/env bash
# Build the copies that copy.sh made, with one release key for all of them.
#
#   build.sh product         update-copy without test hooks: the launcher, the version, mkrelease
#   build.sh faults          update-copy with the `faults` feature, and the matrix program
#   build.sh controls        the same, and update-base and update-head with `faults`
#
# CARGO_TARGET_DIR holds update-copy's programs in release/, the others in base/release/ and
# head/release/.
set -eu
what=${1:?product, faults or controls}
target=${CARGO_TARGET_DIR:?}
faults=goofi-launcher/faults,goofi-app/faults
cargo build -q --release --manifest-path ../update-copy/Cargo.toml -p mkrelease
target=$(cd "$target" && pwd)
"$target/release/mkrelease" keygen ../update-copy/keys release
"$target/release/mkrelease" keygen ../update-copy/keys other
case $what in
product) cargo build -q --release --manifest-path ../update-copy/Cargo.toml -p goofi-launcher -p goofi-app ;;
faults | controls)
	cargo build -q --release --manifest-path ../update-copy/Cargo.toml -p goofi-launcher -p goofi-app -p update-matrix --features $faults
	;;
*) echo "build.sh: product, faults or controls" >&2; exit 2 ;;
esac
if [ "$what" = controls ]; then
	for name in base head; do
		cp -R ../update-copy/keys "../update-$name/keys"
		cargo build -q --release --manifest-path "../update-$name/Cargo.toml" -p goofi-launcher -p goofi-app -p mkrelease --features $faults --target-dir "$target/$name"
	done
fi
