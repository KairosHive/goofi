#!/usr/bin/env bash
# The update prototype for one job, as three copies beside the checkout:
#
#   ../update-copy   the prototype with the round 14 change (update-r14.patch): the tested one
#   ../update-base   the prototype before round 12: the round 11 protocol
#   ../update-head   the prototype before round 11 (update.patch taken out)
#
# A round patch is a change against the tree with the rounds before it in it. When the tree
# already holds it (the lead merged it), it is taken out of the two older copies first, the
# newest first, and it is not applied; if not, it goes on update-copy alone, the oldest first.
# update-r14.patch: round 14 (the icon entry, Quit, the native message). update-r13.patch:
# round 13. update-r12.patch: round 12. update.patch: round 11.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
src=$here/../sac-probe/update
for name in copy base head; do
	rm -rf "../update-$name"
	cp -R "$src" "../update-$name"
	rm -rf "../update-$name/target" "../update-$name/keys"
done
# Take the patch of round $1 out of the two older copies if the tree holds it. The check runs
# on update-base, which is the tree without the newer rounds at this point. Answers yes or no.
held() {
	local patch=$here/update-r$1.patch
	if [ -f "$patch" ] && (cd ../update-base && git apply --check -R -p4 "$patch" 2>/dev/null); then
		(cd ../update-base && git apply -R -p4 "$patch")
		(cd ../update-head && git apply -R -p4 "$patch")
		echo "round $1 patch: the tree holds it; taken out of update-base and update-head" >&2
		echo yes
	else
		echo no
	fi
}
held14=$(held 14)
held13=$(held 13)
held12=$(held 12)
(cd ../update-head && git apply -R -p4 "$here/update.patch")
echo "update-head: the round 11 patch is taken out"
# The rounds that the tree does not hold go on update-copy, the oldest first.
for round in 12 13 14; do
	eval "held=\$held$round"
	patch=$here/update-r$round.patch
	[ "$held" = no ] && [ -f "$patch" ] || continue
	if (cd ../update-copy && git apply --check -p4 "$patch" 2>/dev/null); then
		(cd ../update-copy && git apply -p4 "$patch")
		echo "round $round patch: applied to update-copy"
	else
		echo "round $round patch: it does not apply to the tree and the tree does not hold it" >&2
		exit 1
	fi
done
