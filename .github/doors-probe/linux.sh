#!/usr/bin/env bash
# The Linux door, measured: install.sh served on loopback, run as a user with no sudo right,
# then start, update through the update prototype, uninstall; five cycles; broken variants;
# shellcheck; the same install line in containers of other distributions.
#
#   DOORS_WORK=<dir> DOORS_RUNAS=sudo|setpriv [DOORS_CONTAINERS=1] bash linux.sh
#
# DOORS_RUNAS=sudo makes a user `gu` with useradd (a CI runner); setpriv runs as uid 4242 with
# a home under the work folder (the lead's machine, see lead.sh). The update prototype is built
# from UPDATE_SRC (else ../sac-probe/update) with CARGO_TARGET_DIR, which the caller sets.
# Round 12: the cycle also goes back one version by the op. A `must` line names what each of the
# five courses has to be; the script ends with 1 when one is not.

set -u
here=$(cd "$(dirname "$0")" && pwd)
proto=$(cd "${UPDATE_SRC:-$here/../sac-probe/update}" && pwd)
work=${DOORS_WORK:?DOORS_WORK names the work folder}
runas=${DOORS_RUNAS:?DOORS_RUNAS is sudo or setpriv}
case "$work" in
/dev/shm/r9P/* | /tmp/claude-0/s/819258799340/scratchpad/r9/P/*) ;;
*) if [ "${GITHUB_ACTIONS:-}" = true ] && [ -n "${RUNNER_TEMP:-}" ] && [ "${work#"$RUNNER_TEMP"/}" != "$work" ]; then :; else
	echo "refused: the work folder $work is not under /dev/shm/r9P, the study area or \$RUNNER_TEMP" >&2
	exit 2
fi ;;
esac
port=28800
gport=28731
base="http://127.0.0.1:$port"
target=${CARGO_TARGET_DIR:?CARGO_TARGET_DIR names the build folder}
uid=4242

say() { printf '%s\n' "$*"; }
rm -rf "$work"
mkdir -p "$work/www/dist" "$work/www/dist2" "$work/www/bad" "$work/rel" "$work/log"

say "==== inventory ===="
say "system: $(. /etc/os-release && echo "$PRETTY_NAME"), kernel $(uname -r), $(uname -m)"
say "/bin/sh is $(readlink -f /bin/sh)"
say "shellcheck: $(shellcheck --version 2>/dev/null | sed -n 's/^version: //p' || true)"

mk=$target/release/mkrelease
if [ "${DOORS_BUILT:-}" != 1 ]; then
	say "==== build the update prototype ===="
	cargo build -q --release --manifest-path "$proto/Cargo.toml" -p mkrelease || exit 1
	[ -f "$proto/keys/release.pub" ] || "$mk" keygen "$proto/keys" release
	[ -f "$proto/keys/other.pub" ] || "$mk" keygen "$proto/keys" other
	cargo build -q --release --manifest-path "$proto/Cargo.toml" -p goofi-launcher -p goofi-app || exit 1
fi
platform=$("$mk" platform)
say "built: launcher $(stat -c %s "$target/release/goofi") bytes, program $(stat -c %s "$target/release/goofi-app") bytes, platform $platform"

# The releases: one program file stands for every version; tree.json names the version.
release() { # name version key
	local t="$work/tree-$1"
	mkdir -p "$t"
	cp "$target/release/goofi-app" "$t/goofi-app"
	echo "asset of $2" >"$t/asset.txt"
	"$mk" release --key "$3" --dist "$work/rel/$1" --version "$2" --tree "$t" >/dev/null
}
release v1 1.0.0 "$proto/keys/release.key"
release v2 2.0.0 "$proto/keys/release.key"
cp -r "$work/rel/v2" "$work/rel/edited"
printf ' ' >>"$work/rel/edited/manifest.json"
publish() { rm -f "$work/www/dist/"*; cp "$work/rel/$1/"* "$work/www/dist/"; }
cp "$work/rel/v2/"* "$work/www/dist2/"

# The launcher archive, its hash in the script; the BROKEN archive: one byte changed.
mkdir -p "$work/la"
cp "$target/release/goofi" "$work/la/goofi"
tar -czf "$work/www/goofi-launcher-linux-x86_64.tar.gz" -C "$work/la" goofi
sha=$(sha256sum "$work/www/goofi-launcher-linux-x86_64.tar.gz" | cut -d ' ' -f 1)
script() { # base, out
	sed -e "s|@BASE@|$1|g" -e "s|@MANIFEST@|$base/dist/manifest.json|g" -e "s|@SHA_X86_64@|$sha|g" -e "s|@SHA_AARCH64@||g" "$here/install.sh.in" >"$2"
}
script "$base" "$work/www/install.sh"
script "$base/bad" "$work/www/bad/install.sh"
cp "$work/www/goofi-launcher-linux-x86_64.tar.gz" "$work/www/bad/"
size=$(stat -c %s "$work/www/bad/goofi-launcher-linux-x86_64.tar.gz")
python3 - "$work/www/bad/goofi-launcher-linux-x86_64.tar.gz" "$((size / 2))" <<'EOF'
import sys
p, at = sys.argv[1], int(sys.argv[2])
b = bytearray(open(p, 'rb').read())
b[at] ^= 0x01
open(p, 'wb').write(b)
EOF
say "launcher archive sha256 $sha; the broken copy differs in $(cmp -l "$work/www/goofi-launcher-linux-x86_64.tar.gz" "$work/www/bad/goofi-launcher-linux-x86_64.tar.gz" | wc -l) byte"

python3 -m http.server --bind 127.0.0.1 --directory "$work/www" "$port" >"$work/log/http.log" 2>&1 &
http=$!
trap 'kill "$http" 2>/dev/null' EXIT
for _ in $(seq 1 100); do curl -fs "$base/install.sh" >/dev/null && break; sleep 0.1; done

say "==== the user ===="
case "$runas" in
sudo)
	uhome=/home/gu
	sudo userdel -r gu >/dev/null 2>&1
	sudo useradd -m -u "$uid" -s /bin/bash gu
	as() { sudo -u gu -H env -i HOME="$uhome" PATH="$1" LANG=C.UTF-8 sh -c "$2"; }
	as_exec() { exec sudo -u gu -H env -i HOME="$uhome" PATH="$1" LANG=C.UTF-8 sh -c "$2"; }
	said=$(sudo -u gu -H sudo -n true 2>&1)
	code=$?
	say "user gu: $(id gu); sudo as gu: exit=$code $(printf '%s' "$said" | head -1)"
	;;
setpriv)
	uhome=$work/home
	mkdir -p "$uhome"
	cp /etc/skel/.profile /etc/skel/.bashrc "$uhome/" 2>/dev/null
	chown -R "$uid:$uid" "$uhome"
	as() { setpriv --reuid="$uid" --regid="$uid" --clear-groups env -i HOME="$uhome" PATH="$1" LANG=C.UTF-8 sh -c "$2"; }
	as_exec() { exec setpriv --reuid="$uid" --regid="$uid" --clear-groups env -i HOME="$uhome" PATH="$1" LANG=C.UTF-8 sh -c "$2"; }
	say "user: uid $uid, home $uhome, groups: $(as /usr/bin:/bin 'id -G')"
	;;
*) say "DOORS_RUNAS is sudo or setpriv"; exit 2 ;;
esac
say "the user writes /usr/local: $(as /usr/bin:/bin 'touch /usr/local/goofi-probe-test 2>&1; echo exit=$?')"
plain=/usr/local/bin:/usr/bin:/bin
withbin=$uhome/.local/bin:$plain
profiles=".profile .bashrc .bash_profile .bash_login .zshrc .zprofile .config/fish/config.fish .pam_environment .xprofile"
hashes() { (cd "$uhome" && for f in $profiles; do if [ -f "$f" ]; then printf '%s=%s ' "$f" "$(sha256sum "$f" | cut -c1-12)"; else printf '%s=absent ' "$f"; fi; done); }

api() { curl -s -m 30 -X "$1" "http://127.0.0.1:$gport$2"; }
field() { python3 -c 'import json,sys
try: v=json.load(sys.stdin)
except Exception: print("no-answer"); sys.exit()
for k in sys.argv[1:]:
    v=v.get(k) if isinstance(v,dict) else None
print(v)' "$@"; }
# Wait until the page reports $1 and the launcher committed it. Answers what it saw.
serves() {
	local seen=none
	for _ in $(seq 1 240); do
		seen=$(api GET /api/version | field version)
		if [ "$seen" = "$1" ] && [ "$(cat "$uhome/.local/lib/goofi/current" 2>/dev/null)" = "$1" ] && [ ! -e "$uhome/.local/lib/goofi/next.json" ]; then
			echo "$1"
			return
		fi
		sleep 0.25
	done
	echo "$seen(current=$(cat "$uhome/.local/lib/goofi/current" 2>/dev/null))"
}
start() {
	(as_exec "$withbin" "exec goofi --port $gport") >>"$work/log/goofi.log" 2>&1 &
	gpid=$!
}
stop() {
	kill -TERM "$gpid" 2>/dev/null
	wait "$gpid" 2>/dev/null
}
# One line per course; each distinct line with its count.
five() { # label function
	say "---- $1 ----"
	last=$(for i in 1 2 3 4 5; do "$2" "$i"; done | sort | uniq -c | sed 's/^ */    x/')
	say "$last"
}
bad=0
# The five courses of the last block are one line, and it matches the pattern.
must() {
	if [ "$(printf '%s\n' "$last" | wc -l)" = 1 ] && printf '%s\n' "$last" | grep -Eq "^ *x5 .*$1"; then return; fi
	say "    NOT AS IT MUST BE: five times a line with: $1"
	bad=1
}

cycle() {
	local c out hint i
	publish v1
	touch "$work/mark"
	sleep 1
	local before
	before=$(hashes)
	out=$(as "$plain" "curl -fsSL $base/install.sh | sh" 2>&1)
	c="install exit=$?"
	[ "$1" = 1 ] && printf '%s\n' "$out" | sed 's/^/      | /' >&2
	hint=no
	printf '%s' "$out" | grep -q 'is not on your PATH' && hint=yes
	c="$c hint=$hint current=$(cat "$uhome/.local/lib/goofi/current" 2>/dev/null) link=$(readlink "$uhome/.local/bin/goofi" | sed "s|$uhome|~|")"
	c="$c launcher=$(as "$withbin" 'goofi --launcher-version' 2>&1)"
	out=$(as "$withbin" "curl -fsSL $base/install.sh | sh" 2>&1)
	i=$?
	hint=no
	printf '%s' "$out" | grep -q 'is not on your PATH' && hint=yes
	c="$c; again exit=$i hint=$hint $(printf '%s' "$out" | grep -c 'renewed') renewed"
	start
	c="$c; serves $(serves 1.0.0)"
	c="$c; check=$(api POST /api/update/check | field state)"
	publish v2
	c="$c; button: check=$(api POST /api/update/check | field state) apply=$(api POST /api/update/apply | field ok)"
	c="$c, serves $(serves 2.0.0), previous=$(cat "$uhome/.local/lib/goofi/previous" 2>/dev/null)"
	c="$c; cli check=$(as "$withbin" 'goofi update check' | field state)"
	c="$c; rollback=$(api POST /api/update/rollback | field ok), serves $(serves 1.0.0), previous=$(cat "$uhome/.local/lib/goofi/previous" 2>/dev/null)"
	stop
	as "$plain" 'mkdir -p ~/.goofi && echo mine > ~/.goofi/patch.gfi'
	out=$(as "$plain" "curl -fsSL $base/install.sh | sh -s -- --uninstall" 2>&1)
	c="$c; uninstall exit=$? root=$([ -e "$uhome/.local/lib/goofi" ] && echo present || echo absent) link=$([ -L "$uhome/.local/bin/goofi" ] && echo present || echo absent) ~/.goofi=$(cat "$uhome/.goofi/patch.gfi" 2>/dev/null)"
	as "$plain" 'rm -rf ~/.goofi'
	[ "$before" = "$(hashes)" ] && c="$c; profiles unchanged" || c="$c; PROFILES CHANGED"
	c="$c; other files written in the home: $(cd "$uhome" && find . -newer "$work/mark" -type f ! -path './.local/lib/goofi/*' ! -path './.goofi/*' | sort | tr '\n' ' ')"
	echo "$c"
}

say "==== the door: install, start, update, uninstall (5 cycles) ===="
say "profiles before: $(hashes)"
five 'curl -fsSL .../install.sh | sh, as the user' cycle
must 'install exit=0 .*current=1\.0\.0 .*; serves 1\.0\.0; check=up_to_date; button: check=available apply=True, serves 2\.0\.0, previous=1\.0\.0; cli check=up_to_date; rollback=True, serves 1\.0\.0, previous=2\.0\.0; uninstall exit=0 root=absent link=absent ~/\.goofi=mine; profiles unchanged; other files written in the home: $'
say "profiles after: $(hashes)"

bad_archive() {
	local out
	out=$(as "$plain" "curl -fsSL $base/bad/install.sh | sh" 2>&1)
	echo "BROKEN archive (one byte): exit=$? root=$([ -e "$uhome/.local/lib/goofi" ] && echo present || echo absent) link=$([ -L "$uhome/.local/bin/goofi" ] && echo present || echo absent) says: $(printf '%s' "$out" | tail -1 | sed 's/(SHA-256 [0-9a-f]*, expected [0-9a-f]*)/(SHA-256 ..)/')"
}
five 'BROKEN: the archive with one byte changed' bad_archive
must 'exit=1 root=absent link=absent'

bad_update() {
	local c
	publish v1
	as "$plain" "curl -fsSL $base/install.sh | sh" >/dev/null 2>&1
	publish edited
	c="edited manifest: $(as "$withbin" 'goofi update apply' | field refused)"
	publish v2
	as "$withbin" 'goofi update apply' >/dev/null
	start
	c="$c; signed 2.0.0 serves $(serves 2.0.0)"
	stop
	publish v1
	c="$c; older 1.0.0 published: $(as "$withbin" 'goofi update apply' | field refused)"
	as "$plain" "curl -fsSL $base/install.sh | sh -s -- --uninstall" >/dev/null 2>&1
	echo "$c"
}
five 'BROKEN: a manifest changed after signing, an older version' bad_update
must 'edited manifest: signature; signed 2\.0\.0 serves 2\.0\.0; older 1\.0\.0 published: downgrade$'

through_dash() {
	local a b
	publish v1
	as "$plain" "curl -fsSL $base/install.sh | dash" >/dev/null 2>&1
	a=$?
	as "$plain" "curl -fsSL $base/install.sh | dash -s -- --uninstall" >/dev/null 2>&1
	b=$?
	echo "dash: install exit=$a, uninstall exit=$b, root=$([ -e "$uhome/.local/lib/goofi" ] && echo present || echo absent)"
}
five '| dash' through_dash
must 'dash: install exit=0, uninstall exit=0, root=absent$'

running() {
	local c
	publish v1
	as "$plain" "curl -fsSL $base/install.sh | sh" >/dev/null 2>&1
	start
	serves 1.0.0 >/dev/null
	c="uninstall while goofi runs: $(as "$plain" "curl -fsSL $base/install.sh | sh -s -- --uninstall" 2>&1 | tail -1 | sed 's/process [0-9]*/process N/'), serves $(serves 1.0.0)"
	stop
	as "$plain" "curl -fsSL $base/install.sh | sh -s -- --uninstall" >/dev/null 2>&1
	c="$c; after stop: root=$([ -e "$uhome/.local/lib/goofi" ] && echo present || echo absent)"
	echo "$c"
}
five 'uninstall while goofi runs' running
must 'serves 1\.0\.0; after stop: root=absent'

# A version waits: the command line staged it while goofi serves the version before. A second
# start on the port is refused and judges nothing, the installer of the installed version
# changes nothing, and the cancel of the user removes the version that waits.
waiting() {
	local c out code root=$uhome/.local/lib/goofi
	waits() { if [ -e "$root/next.json" ]; then field version <"$root/next.json"; else echo none; fi; }
	publish v1
	as "$plain" "curl -fsSL $base/install.sh | sh" >/dev/null 2>&1
	start
	c="serves $(serves 1.0.0)"
	publish v2
	c="$c; apply=$(as "$withbin" 'goofi update apply' | field ok) waits=$(waits)"
	out=$(as "$withbin" "goofi --port $gport" 2>&1)
	code=$?
	c="$c; a second start on the port: exit=$code, $(printf '%s' "$out" | grep -c 'already runs there') line says that goofi runs there, waits=$(waits)"
	stop
	publish v1
	as "$withbin" "curl -fsSL $base/install.sh | sh" >/dev/null 2>&1
	c="$c; the installer again: exit=$? waits=$(waits) current=$(cat "$root/current" 2>/dev/null)"
	c="$c; cancel=$(as "$withbin" 'goofi update cancel' | field ok) waits=$(waits) tree=$([ -e "$root/versions/2.0.0" ] && echo present || echo absent) reason=$(field kind <"$root/update-error.json")"
	start
	c="$c; the next start serves $(serves 1.0.0)"
	stop
	as "$plain" "curl -fsSL $base/install.sh | sh -s -- --uninstall" >/dev/null 2>&1
	c="$c; uninstall exit=$? root=$([ -e "$root" ] && echo present || echo absent)"
	echo "$c"
}
five 'a version waits: a second start, the installer again, the cancel' waiting
must 'serves 1\.0\.0; apply=True waits=2\.0\.0; a second start on the port: exit=69, 1 line says that goofi runs there, waits=2\.0\.0; the installer again: exit=0 waits=2\.0\.0 current=1\.0\.0; cancel=True waits=none tree=absent reason=cancelled; the next start serves 1\.0\.0; uninstall exit=0 root=absent$'

say "==== shellcheck ===="
if command -v shellcheck >/dev/null; then
	shellcheck -s sh "$work/www/install.sh" && say "shellcheck -s sh install.sh: no finding (exit 0)"
	printf 'x=$1\nrm -rf $x/*\n' >"$work/broken.sh"
	shellcheck -s sh "$work/broken.sh" >/dev/null
	say "BROKEN: shellcheck of a script with an unquoted variable: exit $?"
else
	say "shellcheck: not on this machine"
fi

if [ "${DOORS_CONTAINERS:-}" = 1 ]; then
	say "==== the same line in containers (docker is a test tool here) ===="
	publish v1
	for image in debian:stable fedora:latest archlinux:latest opensuse/tumbleweed:latest alpine:latest; do
		name=doors-$(echo "$image" | tr -c 'a-z0-9\n' '-')
		docker rm -f "$name" >/dev/null 2>&1
		if ! docker run -d --name "$name" --network host -v "$here:/probe:ro" "$image" sleep 900 >/dev/null 2>"$work/log/docker.err"; then
			say "[$image] did not start: $(tail -1 "$work/log/docker.err")"
			continue
		fi
		say "[$image] $(docker exec "$name" sh -c '. /etc/os-release; echo "$PRETTY_NAME"'), $(docker exec "$name" sh /probe/container-prep.sh "$uid" 2>&1 | tail -1)"
		dl="curl -fsSL"
		docker exec "$name" sh -c 'command -v curl' >/dev/null || dl="wget -qO-"
		for i in 1 2 3 4 5; do
			docker exec -u "$uid" -e HOME=/home/gu -e PATH=/usr/local/bin:/usr/bin:/bin "$name" sh /probe/container-user.sh "$base" "$((gport + 10 + i))" "$dl"
		done | sort | uniq -c | sed "s|^ *|    [$image] x|" | tee "$work/log/container.out"
		case $image in
		alpine*) grep -Eq 'x5 install exit=1 ' "$work/log/container.out" || { say "    NOT AS IT MUST BE: [$image] five refused installs"; bad=1; } ;;
		*) [ "$(wc -l <"$work/log/container.out")" = 1 ] && grep -Eq 'x5 install exit=0; serves 1\.0\.0; apply "ok":true, serves 2\.0\.0; rollback "ok":true, serves 1\.0\.0 previous=2\.0\.0; uninstall exit=0 root=absent link=absent$' "$work/log/container.out" || { say "    NOT AS IT MUST BE: [$image] five whole courses"; bad=1; } ;;
		esac
		docker rm -f "$name" >/dev/null
	done
fi
exit "$bad"
