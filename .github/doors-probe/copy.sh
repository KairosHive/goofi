#!/usr/bin/env bash
# The update prototype for one job, as three copies beside the checkout:
#
#   ../update-copy   the prototype with the round 13 change (update-r13.patch): the tested one
#   ../update-base   the prototype before round 12: the round 11 protocol
#   ../update-head   the prototype before round 11 (update.patch taken out)
#
# update-r12.patch is the round 12 change against the tree. When the tree already holds it
# (the lead merged it), the patch is taken out of the two older copies and not applied.
# update-r13.patch is the round 13 change against the tree with round 12 in it: it goes on
# update-copy alone, or nowhere when the tree already holds it.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
src=$here/../sac-probe/update
r12=$here/update-r12.patch
r13=$here/update-r13.patch
for name in copy base head; do
	rm -rf "../update-$name"
	cp -R "$src" "../update-$name"
	rm -rf "../update-$name/target" "../update-$name/keys"
done
if [ ! -f "$r12" ]; then
	echo "no round 12 patch: update-copy is the tree as it is"
elif (cd ../update-copy && git apply --check -p4 "$r12" 2>/dev/null); then
	(cd ../update-copy && git apply -p4 "$r12")
	echo "round 12 patch: applied to update-copy"
else
	(cd ../update-base && git apply -R -p4 "$r12")
	(cd ../update-head && git apply -R -p4 "$r12")
	echo "round 12 patch: the tree holds it; taken out of update-base and update-head"
fi
(cd ../update-head && git apply -R -p4 "$here/update.patch")
echo "update-head: the round 11 patch is taken out"
if [ ! -f "$r13" ]; then
	echo "no round 13 patch: update-copy is the tree as it is"
elif (cd ../update-copy && git apply --check -p4 "$r13" 2>/dev/null); then
	(cd ../update-copy && git apply -p4 "$r13")
	echo "round 13 patch: applied to update-copy"
elif (cd ../update-copy && git apply --check -R -p4 "$r13" 2>/dev/null); then
	echo "round 13 patch: the tree holds it"
else
	echo "round 13 patch: it does not apply to the tree and the tree does not hold it" >&2
	exit 1
fi
