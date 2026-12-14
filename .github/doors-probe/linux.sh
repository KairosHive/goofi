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
# The archive also holds the icon of the desktop entry.
mkdir -p "$work/la"
cp "$target/release/goofi" "$work/la/goofi"
cat >"$work/la/goofi.svg" <<'SVG'
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><circle cx="32" cy="32" r="28" fill="#3b5"/></svg>
SVG
tar -czf "$work/www/goofi-launcher-linux-x86_64.tar.gz" -C "$work/la" goofi goofi.svg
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

entry=$uhome/.local/share/applications/goofi.desktop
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
	c="$c launcher=$(as "$withbin" 'goofi --launcher-version' 2>&1) entry=$([ -f "$entry" ] && echo present || echo absent)"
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
	c="$c; uninstall exit=$? root=$([ -e "$uhome/.local/lib/goofi" ] && echo present || echo absent) link=$([ -L "$uhome/.local/bin/goofi" ] && echo present || echo absent) entry=$([ -e "$entry" ] && echo present || echo absent) ~/.goofi=$(cat "$uhome/.goofi/patch.gfi" 2>/dev/null)"
	as "$plain" 'rm -rf ~/.goofi'
	[ "$before" = "$(hashes)" ] && c="$c; profiles unchanged" || c="$c; PROFILES CHANGED"
	c="$c; other files written in the home: $(cd "$uhome" && find . -newer "$work/mark" -type f ! -path './.local/lib/goofi/*' ! -path './.goofi/*' | sort | tr '\n' ' ')"
	echo "$c"
}

say "==== the door: install, start, update, uninstall (5 cycles) ===="
say "profiles before: $(hashes)"
five 'curl -fsSL .../install.sh | sh, as the user' cycle
must 'install exit=0 .*current=1\.0\.0 .* entry=present; again .*; serves 1\.0\.0; check=up_to_date; button: check=available apply=True, serves 2\.0\.0, previous=1\.0\.0; cli check=up_to_date; rollback=True, serves 1\.0\.0, previous=2\.0\.0; uninstall exit=0 root=absent link=absent entry=absent ~/\.goofi=mine; profiles unchanged; other files written in the home: $'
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
		case $image in
		alpine*) ;;
		*)
			# What xdg-open needs here: the image has it or not, and the package that holds it.
			say "    [$image] xdg-open in the image: $(docker exec "$name" sh -c 'command -v xdg-open || echo absent'); the package: $(docker exec "$name" sh -c 'if command -v apt-cache >/dev/null; then apt-cache policy xdg-utils 2>/dev/null | sed -n 3p; elif command -v dnf >/dev/null; then dnf -q info xdg-utils 2>/dev/null | grep -E "^(Name|Version|Repository)" | tr -s " " | tr "\n" " "; elif command -v pacman >/dev/null; then pacman -Si xdg-utils 2>/dev/null | grep -E "^(Repository|Version)" | tr -s " " | tr "\n" " "; elif command -v zypper >/dev/null; then zypper -q info xdg-utils 2>/dev/null | grep -E "^(Repository|Version)" | tr -s " " | tr "\n" " "; fi' 2>&1 | head -c 200)"
			# What the tell needs here: gdbus (of GLib), and the package that holds it, with what
			# the package manager says of it.
			say "    [$image] gdbus in the image: $(docker exec "$name" sh -c 'command -v gdbus || echo absent'); the package: $(docker exec "$name" sh -c 'if command -v apt-cache >/dev/null; then apt-cache show libglib2.0-bin 2>/dev/null | grep -E "^(Package|Version|Priority)" | head -3 | tr "\n" " "; elif command -v dnf >/dev/null; then dnf -q repoquery --whatprovides /usr/bin/gdbus 2>/dev/null | head -1; elif command -v pacman >/dev/null; then pacman -Si glib2 2>/dev/null | grep -E "^(Name|Version)" | tr -s " " | tr "\n" " "; elif command -v zypper >/dev/null; then zypper -q search --provides --match-exact /usr/bin/gdbus 2>/dev/null | tail -1 | tr -s " "; fi' 2>&1 | head -c 200)"
			for i in 1 2 3 4 5; do
				docker exec -u "$uid" -e HOME=/home/gu -e PATH=/usr/local/bin:/usr/bin:/bin "$name" sh /probe/container-open.sh "$base" "$((gport + 20))" "$dl"
			done | sort | uniq -c | sed "s|^ *|    [$image] goofi open: x|" | tee "$work/log/container-open.out"
			[ "$(wc -l <"$work/log/container-open.out")" = 1 ] && grep -Eq 'x5 install exit=0, xdg-open: absent; serves 1\.0\.0; says: goofi runs, but the browser did not open \(.*\)\. Open http://127\.0\.0\.1:[0-9]+/ in your browser\.; quit: "ok":true, the launcher ended with 0; uninstall exit=0$' "$work/log/container-open.out" || { say "    NOT AS IT MUST BE: [$image] five starts of goofi open that say the URL"; bad=1; }
			;;
		esac
		docker rm -f "$name" >/dev/null
	done
fi
# Round 14: the icon of the application list. The chain from the click to the page: the desktop
# reads ~/.local/share/applications/goofi.desktop, runs its Exec (`goofi open`) with no terminal;
# the launcher serves on port 8700 and runs `xdg-open URL`; xdg-open runs the handler of
# x-scheme-handler/http. Here an X server (Xvfb), a session bus and a notification server
# (dunst) stand for the desktop, `gio launch` is the launcher of the desktop that reads the
# file, and a registered handler that reads the page with curl stands for the browser.
if [ "$runas" = sudo ]; then
	say "==== the icon of the application list (Xvfb, a session bus, dunst, a registered browser) ===="
	for t in desktop-file-validate Xvfb dbus-daemon gio gdbus dunst dunstctl xdg-open xdg-mime; do say "$t: $(command -v "$t" || echo absent) $(dpkg -S "$(command -v "$t" 2>/dev/null || echo none)" 2>/dev/null | cut -d: -f1 | head -1)"; done
	gport=8700
	Xvfb :77 -ac -nolisten tcp >"$work/log/xvfb.log" 2>&1 &
	xvfb=$!
	for _ in $(seq 1 100); do [ -e /tmp/.X11-unix/X77 ] && break; sleep 0.1; done
	bus=$(sudo -u gu -H env -i HOME="$uhome" PATH=/usr/bin:/bin dbus-daemon --session --fork --print-address=1 --print-pid=1)
	bus_address=$(printf '%s\n' "$bus" | sed -n 1p)
	bus_pid=$(printf '%s\n' "$bus" | sed -n 2p)
	trap 'kill "$http" "$xvfb" 2>/dev/null; sudo kill "$bus_pid" 2>/dev/null; [ -n "${dunst_pid:-}" ] && sudo kill "$dunst_pid" 2>/dev/null' EXIT
	# As the user, in the desktop session.
	asd() { sudo -u gu -H env -i HOME="$uhome" PATH="$1" LANG=C.UTF-8 DISPLAY=:77 DBUS_SESSION_BUS_ADDRESS="$bus_address" XDG_CURRENT_DESKTOP= /bin/sh -c "$2"; }
	asd /usr/bin:/bin 'dunst >"$HOME/dunst.log" 2>&1 & echo $! >"$HOME/dunst.pid"'
	sleep 1
	dunst_pid=$(cat "$uhome/dunst.pid")
	say "X server :77 pid $xvfb; session bus $bus_address pid $bus_pid; dunst pid $dunst_pid, the server says: $(asd /usr/bin:/bin 'gdbus call --session --dest org.freedesktop.Notifications --object-path /org/freedesktop/Notifications --method org.freedesktop.Notifications.GetServerInformation' 2>&1)"
	# The browser: the handler of http, as an application of the user.
	sudo -u gu mkdir -p "$uhome/probe" "$uhome/.local/share/applications"
	sudo -u gu tee "$uhome/probe/browser" >/dev/null <<'BROWSER'
#!/bin/sh
title=$(curl -s -m 10 -A probe-browser "$1" | sed -n 's:.*<title>\(.*\)</title>.*:\1:p' | head -1)
echo "$1 $title" >>"$HOME/probe/browser.log"
BROWSER
	sudo chmod 755 "$uhome/probe/browser"
	printf '[Desktop Entry]\nType=Application\nName=Probe browser\nExec=%s %%u\nMimeType=x-scheme-handler/http;x-scheme-handler/https;\nNoDisplay=true\n' "$uhome/probe/browser" | sudo -u gu tee "$uhome/.local/share/applications/probe-browser.desktop" >/dev/null
	asd /usr/bin:/bin 'xdg-mime default probe-browser.desktop x-scheme-handler/http x-scheme-handler/https'
	say "the handler of http: $(asd /usr/bin:/bin 'xdg-mime query default x-scheme-handler/http')"
	# A PATH with no xdg-open: the tools the tell needs, and no more.
	sudo -u gu mkdir -p "$uhome/probe/no-opener"
	sudo -u gu ln -sf "$(command -v gdbus)" "$uhome/probe/no-opener/gdbus"
	# A PATH with neither xdg-open nor gdbus: a desktop where the tell reaches no server.
	sudo -u gu mkdir -p "$uhome/probe/no-tell"
	# The notices of goofi that the browser read (the title of the page of page::notice).
	notices() { local n; n=$(grep -c ' goofi did not start$' "$uhome/probe/browser.log" 2>/dev/null); echo "${n:-0}"; }
	# Another program holds port 8700 until `release`.
	mkdir -p "$work/empty"
	hold() {
		python3 -m http.server --bind 127.0.0.1 --directory "$work/empty" 8700 >/dev/null 2>&1 &
		holder=$!
		for _ in $(seq 1 100); do curl -s -m 1 -o /dev/null "$base8700" && break; sleep 0.1; done
	}
	release() { kill "$holder" 2>/dev/null; wait "$holder" 2>/dev/null; }
	# A click while another program holds the port: the notices that the browser read, and
	# whether a goofi of the user still runs once the notice was read or 60 s passed.
	refused_click() {
		local before n
		before=$(notices)
		hold
		click
		# goofi waits 10 s for the port. With no notice after 20 s and no goofi left, none comes.
		for i in $(seq 1 120); do
			if [ -z "$(ours goofi)$(ours goofi-app)" ]; then
				[ "$(notices)" -gt "$before" ] && break
				[ "$i" -ge 40 ] && break
			fi
			sleep 0.5
		done
		n=$(($(notices) - before))
		echo "notice read $n, goofi left $([ -z "$(ours goofi)$(ours goofi-app)" ] && echo none || echo "goofi=$(ours goofi) goofi-app=$(ours goofi-app)")"
		release
	}
	reads() { api GET /api/seen | python3 -c 'import json,sys
try: print(sum(1 for a in json.load(sys.stdin)["seen"] if a.startswith("probe-browser")))
except Exception: print(0)'; }
	# Wait until the browser read the page $1 times. Answers the count it saw.
	read_times() { local n=0; for _ in $(seq 1 120); do n=$(reads); [ "$n" -ge "$1" ] && break; sleep 0.25; done; echo "$n"; }
	ours() { pgrep -u gu -x "$1" | tr '\n' ' '; }
	# Wait until no process of goofi of the user runs and the port is free.
	gone() {
		for _ in $(seq 1 240); do
			if [ -z "$(ours goofi)$(ours goofi-app)" ] && ! curl -s -m 2 "$base8700" >/dev/null; then echo gone; return; fi
			sleep 0.25
		done
		echo "left: goofi=$(ours goofi) goofi-app=$(ours goofi-app)"
	}
	base8700=http://127.0.0.1:8700/
	click() { asd "${1:-/usr/bin:/bin}" "/usr/bin/setsid /usr/bin/gio launch '$entry' </dev/null >>\"\$HOME/probe/gio.log\" 2>&1"; }
	# Before each course, and after it whatever it did: no goofi of the user is left.
	sweep() { for p in $(ours goofi) $(ours goofi-app); do sudo kill -KILL "$p" 2>/dev/null; done; }
	icon() {
		local c n out
		sweep
		publish v1
		as "$plain" "curl -fsSL $base/install.sh | sh" >/dev/null 2>&1
		c="install exit=$?"
		out=$(desktop-file-validate "$entry" 2>&1)
		n=$?
		c="$c validate: ${out:+$(printf '%s' "$out" | tr '\n' ' ') }exit=$n $(grep -c '^Exec=".*/\.local/lib/goofi/goofi" open$' "$entry") Exec line, $(grep -c '^Terminal=false$' "$entry") Terminal=false, icon=$([ -f "$(sed -n 's/^Icon=//p' "$entry")" ] && echo file || echo missing)"
		click
		c="$c; click: serves $(serves 1.0.0) console=$(api GET /api/version | field console) page read $(read_times 1)"
		click
		n=$(read_times 2)
		for _ in $(seq 1 40); do [ "$(ours goofi | wc -w)" = 1 ] && break; sleep 0.25; done
		c="$c; second click: page read $n, launchers $(ours goofi | wc -w)"
		publish v2
		c="$c; button: check=$(api POST /api/update/check | field state) apply=$(api POST /api/update/apply | field ok), serves $(serves 2.0.0)"
		c="$c; rollback=$(api POST /api/update/rollback | field ok), serves $(serves 1.0.0)"
		c="$c; Quit from the page: $(api POST /api/quit | field ok), $(gone)"
		click
		c="$c; click: serves $(serves 1.0.0) page read $(read_times 1)"
		out=$(as "$withbin" 'goofi quit')
		c="$c; goofi quit: $(printf '%s' "$out" | field ok), $(gone)"
		asd /usr/bin:/bin 'dunstctl history-clear'
		click "$uhome/probe/no-opener"
		c="$c; click with no xdg-open: serves $(serves 1.0.0)"
		# A notice with no time limit stays on the screen; the history holds it once it is closed.
		for _ in $(seq 1 60); do [ "$(asd /usr/bin:/bin 'dunstctl count displayed')" -ge 1 ] 2>/dev/null && break; sleep 0.25; done
		c="$c, notices on the screen $(asd /usr/bin:/bin 'dunstctl count displayed')"
		asd /usr/bin:/bin 'dunstctl close-all'
		c="$c, $(asd /usr/bin:/bin 'dunstctl history' | python3 -c 'import json,sys
try: all=json.load(sys.stdin)["data"][0]
except Exception: print("no history"); sys.exit()
named=[n for n in all if "Open http://127.0.0.1:8700/ in your browser" in n.get("body",{}).get("data","")]
print("notices in the history %d, of them name the URL %d" % (len(all), len(named)))')"
		[ "$1" = 1 ] && sed 's/^/      goofi said: /' "$uhome/probe/gio.log" | tail -4 >&2
		c="$c; Quit: $(api POST /api/quit | field ok), $(gone)"
		c="$c; click while another program holds the port: $(refused_click)"
		as "$plain" "curl -fsSL $base/install.sh | sh -s -- --uninstall" >/dev/null 2>&1
		c="$c; uninstall exit=$? entry=$([ -e "$entry" ] && echo present || echo absent) icon=$([ -e "$uhome/.local/lib/goofi/goofi.svg" ] && echo present || echo absent)"
		sweep
		echo "$c"
	}
	five 'the icon of the application list: validate, click, a second click, update and back, Quit, goofi quit, no browser' icon
	must 'install exit=0 validate: exit=0 1 Exec line, 1 Terminal=false, icon=file; click: serves 1\.0\.0 console=none page read 1; second click: page read 2, launchers 1; button: check=available apply=True, serves 2\.0\.0; rollback=True, serves 1\.0\.0; Quit from the page: True, gone; click: serves 1\.0\.0 page read 1; goofi quit: True, gone; click with no xdg-open: serves 1\.0\.0, notices on the screen 1, notices in the history 1, of them name the URL 1; Quit: True, gone; click while another program holds the port: notice read 1, goofi left none; uninstall exit=0 entry=absent icon=absent$'
	# BROKEN: an entry that names a terminal value the specification does not know and a quote
	# that is not closed; an entry whose Exec has no `open` serves, but no page opens.
	bad_entry() {
		printf '[Desktop Entry]\nType=Application\nName=goofi\nExec="%s open\nTerminal=maybe\n' "$uhome/.local/lib/goofi/goofi" >"$work/bad.desktop"
		desktop-file-validate "$work/bad.desktop" >/dev/null 2>&1
		echo "BROKEN entry file: validate exit=$?"
	}
	five 'BROKEN: an entry file with an open quote and Terminal=maybe' bad_entry
	must 'validate exit=1$'
	no_open() {
		local c
		sweep
		publish v1
		as "$plain" "curl -fsSL $base/install.sh | sh" >/dev/null 2>&1
		sudo -u gu sed -i 's/" open$/"/' "$entry"
		click
		c="BROKEN Exec with no open: serves $(serves 1.0.0)"
		c="$c page read $(read_times 1)"
		c="$c; Quit: $(api POST /api/quit | field ok), $(gone)"
		c="$c; click while another program holds the port: $(refused_click)"
		as "$plain" "curl -fsSL $base/install.sh | sh -s -- --uninstall" >/dev/null 2>&1
		sweep
		echo "$c"
	}
	five 'BROKEN: the entry runs `goofi` with no `open`' no_open
	must 'serves 1\.0\.0 page read 0; Quit: True, gone; click while another program holds the port: notice read 0, goofi left none$'
	# BROKEN: a desktop where the tell reaches no notification server (no gdbus on the PATH,
	# and no xdg-open). goofi serves, and the user sees no notice: what such a desktop shows.
	no_tell() {
		local c
		sweep
		publish v1
		as "$plain" "curl -fsSL $base/install.sh | sh" >/dev/null 2>&1
		asd /usr/bin:/bin 'dunstctl history-clear'
		: | sudo -u gu tee "$uhome/probe/gio.log" >/dev/null
		click "$uhome/probe/no-tell"
		c="BROKEN no gdbus: serves $(serves 1.0.0)"
		for _ in $(seq 1 40); do grep -q 'the message to the user' "$uhome/probe/gio.log" && break; sleep 0.25; done
		c="$c, goofi said: $(grep -o 'the message to the user: gdbus Notify: [^(]*' "$uhome/probe/gio.log" | head -1)"
		c="$c, notices on the screen $(asd /usr/bin:/bin 'dunstctl count displayed')"
		c="$c; Quit: $(api POST /api/quit | field ok), $(gone)"
		as "$plain" "curl -fsSL $base/install.sh | sh -s -- --uninstall" >/dev/null 2>&1
		sweep
		echo "$c"
	}
	five 'BROKEN: a desktop with no gdbus and no xdg-open' no_tell
	must 'serves 1\.0\.0, goofi said: the message to the user: gdbus Notify: No such file or directory , notices on the screen 0; Quit: True, gone$'
	# One real browser: Google Chrome of the runner image as the handler of http, under the same
	# X server. The page is read when its server saw a reader whose User-Agent names Chrome.
	# Round 15 saw no read in 10 of 10 with a new profile. Round 16 shows the cause with two
	# controls: the same click with a profile whose first run is done (the file `First Run` in
	# Chrome's folder, as Chrome writes it after its first start), and Chrome that the user
	# starts with the page and `--no-first-run`. The names of the X windows tell what Chrome shows.
	if [ -f /usr/share/applications/google-chrome.desktop ]; then
		chrome_pids() { ps -u gu -o pid=,comm= | awk '$2 ~ /^chrome/ { print $1 }'; }
		chrome_seen() {
			local n=0
			for _ in $(seq 1 120); do n=$(api GET /api/seen | python3 -c 'import json,sys
try: print(sum(1 for a in json.load(sys.stdin)["seen"] if "Chrome/" in a))
except Exception: print(0)'); [ "$n" -ge 1 ] && break; sleep 0.5; done
			echo "$n"
		}
		# The names of the windows on the X screen, each once (to the log, not to the line).
		windows() { asd /usr/bin:/bin 'xwininfo -root -tree' 2>&1 | grep -o '"[^"]*"' | sort -u | tr '\n' ' ' | cut -c1-400; }
		profile() { # new | done
			asd /usr/bin:/bin 'rm -rf "$HOME/.config/google-chrome"'
			[ "$1" = done ] && asd /usr/bin:/bin 'mkdir -p "$HOME/.config/google-chrome" && : >"$HOME/.config/google-chrome/First Run"'
			return 0
		}
		real() { # new | done
			local c n
			sweep
			publish v1
			as "$plain" "curl -fsSL $base/install.sh | sh" >/dev/null 2>&1
			profile "$2"
			asd /usr/bin:/bin 'xdg-mime default google-chrome.desktop x-scheme-handler/http x-scheme-handler/https'
			click
			c="$(asd /usr/bin:/bin 'xdg-mime query default x-scheme-handler/http'), profile $2: serves $(serves 1.0.0)"
			n=$(chrome_seen)
			c="$c, readers that name Chrome: $([ "$n" -ge 1 ] && echo some || echo 0)"
			echo "      round $1 ($2): readers $n; Chrome processes $(chrome_pids | wc -l); windows: $(windows)" >&2
			c="$c; Quit: $(api POST /api/quit | field ok), $(gone)"
			for p in $(chrome_pids); do sudo kill -KILL "$p" 2>/dev/null; done
			asd /usr/bin:/bin 'xdg-mime default probe-browser.desktop x-scheme-handler/http x-scheme-handler/https'
			as "$plain" "curl -fsSL $base/install.sh | sh -s -- --uninstall" >/dev/null 2>&1
			sweep
			echo "$c"
		}
		real_new() { real "$1" new; }
		real_done() { real "$1" done; }
		five 'Google Chrome as the browser of the desktop, a new profile' real_new
		must 'google-chrome.desktop, profile new: serves 1\.0\.0, readers that name Chrome: 0; Quit: True, gone$'
		five 'CONTROL: Google Chrome as the browser of the desktop, its first run done' real_done
		must 'google-chrome.desktop, profile done: serves 1\.0\.0, readers that name Chrome: some; Quit: True, gone$'
		# Chrome with no goofi in between: the user starts it with the page, a new profile and
		# `--no-first-run`. The page of the probe server stands for any page.
		direct() {
			local n
			sweep
			publish v1
			as "$plain" "curl -fsSL $base/install.sh | sh" >/dev/null 2>&1
			(as_exec "$withbin" "exec goofi --port 8700") >>"$work/log/goofi.log" 2>&1 &
			serves 1.0.0 >/dev/null
			profile new
			asd /usr/bin:/bin 'setsid google-chrome-stable --no-first-run http://127.0.0.1:8700/ </dev/null >>"$HOME/probe/chrome.log" 2>&1 &'
			n=$(chrome_seen)
			echo "      round $1 (user start): readers $n; windows: $(windows)" >&2
			echo "Chrome started by the user with the page: readers that name Chrome: $([ "$n" -ge 1 ] && echo some || echo 0); Quit: $(api POST /api/quit | field ok), $(gone)"
			for p in $(chrome_pids); do sudo kill -KILL "$p" 2>/dev/null; done
			as "$plain" "curl -fsSL $base/install.sh | sh -s -- --uninstall" >/dev/null 2>&1
			sweep
		}
		five 'CONTROL: Google Chrome started by the user with the page and --no-first-run' direct
		must 'readers that name Chrome: some; Quit: True, gone$'
		say "      Chrome's own output in the last control: $(tail -3 "$uhome/probe/chrome.log" 2>/dev/null | tr '\n' ' ' | cut -c1-300)"
		for p in $(chrome_pids); do sudo kill -KILL "$p" 2>/dev/null; done
	else
		say "an observation: Google Chrome: not in this runner image"
	fi
	sudo rm -rf "$uhome/probe" "$uhome/dunst.pid" "$uhome/dunst.log"
fi
exit "$bad"
