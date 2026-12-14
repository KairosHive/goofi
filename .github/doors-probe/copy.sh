#!/usr/bin/env bash
# The update prototype for one job, as four copies beside the checkout:
#
#   ../update-copy   the tree with the round 16 change (update-r16.patch): the tested one
#   ../update-tree   the tree as it is: the code before round 16, for the rows of its defects
#   ../update-base   the prototype before round 12: the round 11 protocol (commit f37fee5)
#   ../update-head   the prototype before round 11 (commit d861065)
#
# The tree holds rounds 11 to 15 (merged at 752c9fa, 4134ffe and 2f5a049). The two older forms
# are the tree as it was at those commits, read from the history of the repository. When the
# tree already holds update-r16.patch (the lead merged it), update-copy is the tree as it is.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
src=$here/../sac-probe/update
repo=$(cd "$here/../.." && pwd)
for name in copy tree; do
	rm -rf "../update-$name"
	cp -R "$src" "../update-$name"
	rm -rf "../update-$name/target" "../update-$name/keys"
done
base=f37fee58aa53f53fba18b79c617887b6974084ef
head=d86106564646c195e38e87b025d0bef4786bd2d1
git -C "$repo" cat-file -e "$base^{commit}" 2>/dev/null && git -C "$repo" cat-file -e "$head^{commit}" 2>/dev/null ||
	git -C "$repo" fetch -q --depth=1 origin "$base" "$head"
for pair in "base $base" "head $head"; do
	set -- $pair
	rm -rf "../update-$1" "../update-$1.x"
	mkdir -p "../update-$1.x"
	git -C "$repo" archive "$2" .github/sac-probe/update | tar -x -C "../update-$1.x"
	mv "../update-$1.x/.github/sac-probe/update" "../update-$1"
	rm -rf "../update-$1.x"
	echo "update-$1: the tree of commit ${2:0:7}"
done
patch=$here/update-r16.patch
if (cd ../update-copy && git apply --check -R -p4 "$patch" 2>/dev/null); then
	echo "round 16 patch: the tree holds it; update-copy is the tree as it is"
elif (cd ../update-copy && git apply --check -p4 "$patch" 2>/dev/null); then
	(cd ../update-copy && git apply -p4 "$patch")
	echo "round 16 patch: applied to update-copy"
else
	echo "round 16 patch: it does not apply to the tree and the tree does not hold it" >&2
	exit 1
fi
