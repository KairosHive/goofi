#!/usr/bin/env bash
# Build the copies that copy.sh made, with one release key for all of them.
#
#   build.sh product         update-copy without test hooks: the launcher, the version, mkrelease
#   build.sh faults          update-copy with the `faults` feature, and the matrix program
#   build.sh controls        the same, and update-base and update-head with `faults`
#   build.sh tree            the same as faults, and update-tree (the tree as it is) with
#                            `faults` and its own matrix program
#   build.sh controls tree   both
#
# CARGO_TARGET_DIR holds update-copy's programs in release/, the others in base/release/,
# head/release/ and tree/release/.
set -eu
what=" $* "
target=${CARGO_TARGET_DIR:?}
faults=goofi-launcher/faults,goofi-app/faults
case $what in
" product " | *" faults "* | *" controls "* | *" tree "*) ;;
*) echo "build.sh: product, faults, controls or tree" >&2; exit 2 ;;
esac
cargo build -q --release --manifest-path ../update-copy/Cargo.toml -p mkrelease
target=$(cd "$target" && pwd)
"$target/release/mkrelease" keygen ../update-copy/keys release
"$target/release/mkrelease" keygen ../update-copy/keys other
if [ "$what" = " product " ]; then
	cargo build -q --release --manifest-path ../update-copy/Cargo.toml -p goofi-launcher -p goofi-app
	exit 0
fi
cargo build -q --release --manifest-path ../update-copy/Cargo.toml -p goofi-launcher -p goofi-app -p update-matrix --features $faults
case $what in *" controls "*) others="base head" ;; *) others="" ;; esac
for name in $others; do
	cp -R ../update-copy/keys "../update-$name/keys"
	cargo build -q --release --manifest-path "../update-$name/Cargo.toml" -p goofi-launcher -p goofi-app -p mkrelease --features $faults --target-dir "$target/$name"
done
case $what in
*" tree "*)
	cp -R ../update-copy/keys ../update-tree/keys
	cargo build -q --release --manifest-path ../update-tree/Cargo.toml -p goofi-launcher -p goofi-app -p mkrelease -p update-matrix --features $faults --target-dir "$target/tree"
	;;
esac
