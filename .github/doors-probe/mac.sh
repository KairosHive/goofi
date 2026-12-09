#!/usr/bin/env bash
# The macOS door, round 10: Goofi.app whose bundle is never written. The bundle holds a fixed
# Mach-O program (mac-stub.c), the launcher and version 1 as a seed; the install root is
# ~/Library/Application Support/goofi. Measured against the round 9 layout (the install root
# inside the bundle).
#
#   MAC_PART=app  bash mac.sh   `open`, the update, the seal, a standard user, hardened runtime
#   MAC_PART=cask bash mac.sh   the Homebrew cask: brew upgrade after the button's update
#
# CARGO_TARGET_DIR holds the built prototype; RUNNER_TEMP is set. UPDATE_SRC names the source
# of the prototype that was built (its keys), else ../sac-probe/update.
# Round 12: each cycle also goes back one version by the op and removes the install. A `must`
# line names what each of the five courses has to be; the script ends with 1 when one is not.
# MAC_SECTIONS=update leaves out what the update protocol does not touch (the open variants of
# section 1, the quarantine cause, the hardened runtime), which round 10 measured.

set -u
here=$(cd "$(dirname "$0")" && pwd)
proto=$(cd "${UPDATE_SRC:-$here/../sac-probe/update}" && pwd)
[ "${GITHUB_ACTIONS:-}" = true ] && [ -n "${RUNNER_TEMP:-}" ] || { echo "refused: this script runs on a CI runner only" >&2; exit 2; }
part=${MAC_PART:?MAC_PART is app or cask}
work=$RUNNER_TEMP/doors
target=${CARGO_TARGET_DIR:?}
port=28800
base="http://127.0.0.1:$port"
uroot="$HOME/Library/Application Support/goofi"
export HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_INSTALL_CLEANUP=1 HOMEBREW_NO_ANALYTICS=1 HOMEBREW_NO_ENV_HINTS=1
export GIT_AUTHOR_NAME=probe GIT_AUTHOR_EMAIL=probe@localhost GIT_COMMITTER_NAME=probe GIT_COMMITTER_EMAIL=probe@localhost

say() { printf '%s\n' "$*"; }
bad=0
# The five courses of the last block (`five` keeps them in $last) are one line with the pattern.
must() {
	if [ "$(printf '%s\n' "$last" | wc -l | tr -d ' ')" = 1 ] && printf '%s\n' "$last" | grep -Eq "^ *x5 .*$1"; then return; fi
	say "    NOT AS IT MUST BE: five times a line with: $1"
	bad=1
}
step() { printf '%s %s\n' "$(date +%T)" "$*" >&2; }
# An external command with a time limit: exit 124 when the limit ends it.
tmo() { perl -e 'my $s = shift; my $p = fork; if ($p == 0) { exec @ARGV or exit 127 } $SIG{ALRM} = sub { kill "KILL", $p; print STDERR "TIMEOUT after $s s: @ARGV\n"; exit 124 }; alarm $s; waitpid($p, 0); exit($? >> 8)' "$@"; }
one_line() { tr '\n' ' ' | sed -e 's/  */ /g' -e "s|$work|W|g" -e "s|$HOME|~|g" | cut -c1-"${1:-200}"; }
rm -rf "$work" "$uroot"
mkdir -p "$work/www/dist" "$work/rel" "$work/log" "$work/bin"

say "==== inventory ===="
say "system: $(sw_vers -productName) $(sw_vers -productVersion) ($(sw_vers -buildVersion)), $(uname -m); user $(id -un), admin: $(dseditgroup -o checkmember -m "$(id -un)" admin 2>&1 | cut -d ' ' -f 1-4)"
say "Gatekeeper: $(spctl --status 2>&1); SIP: $(csrutil status 2>&1 | head -1); boot-args: $(nvram boot-args 2>&1 | cut -f 2-)"

mk=$target/release/mkrelease
platform=$("$mk" platform)
for v in 1.0.0 2.0.0 3.0.0; do
	t=$work/tree-$v
	mkdir -p "$t"
	cp "$target/release/goofi-app" "$t/goofi-app"
	echo "asset of $v" >"$t/asset.txt"
	"$mk" release --key "$proto/keys/release.key" --dist "$work/rel/v$v" --version "$v" --tree "$t" >/dev/null || exit 1
done
publish() { rm -f "$work/www/dist/"*; cp "$work/rel/$1/"* "$work/www/dist/"; }
receipt() { printf '{"manager": "self", "channel": "stable", "manifest_url": "%s/dist/manifest.json"}\n' "$base"; }

for c in stub shim exec; do
	out=$(clang -O2 -Wall -Werror -o "$work/bin/$c" "$here/mac-$c.c" 2>&1) || { say "clang mac-$c.c: $out"; exit 1; }
done
out=$(clang -O2 -Wall -Werror -DEXEC_OPEN -o "$work/bin/stub-exec-open" "$here/mac-stub.c" 2>&1) || { say "clang -DEXEC_OPEN mac-stub.c: $out"; exit 1; }
say "built: the stub (Mach-O, $(stat -f %z "$work/bin/stub") bytes), the shim, the exec helper with clang $(clang --version | head -1 | sed 's/.*version //')"

plist() { # version executable
	cat <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>${2:-goofi}</string>
<key>CFBundleIdentifier</key><string>org.goofi.standin</string>
<key>CFBundleName</key><string>goofi</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$1</string>
<key>CFBundleVersion</key><string>$1</string>
<key>LSMinimumSystemVersion</key><string>11.0</string>
</dict></plist>
EOF
}
# The layouts. old: round 9 (script main executable, install root in Contents/Resources/goofi).
# shim: the same with a Mach-O main executable. new: the stub; version 1 as a read-only seed.
make_app() { # layout version
	local out=$work/app-$1-$2 c r
	c=$out/Goofi.app/Contents
	rm -rf "$out"
	mkdir -p "$c/MacOS" "$c/Resources"
	case $1 in new) plist "$2" goofi-open ;; *) plist "$2" ;; esac >"$c/Info.plist"
	case $1 in
	old | shim)
		r=$c/Resources/goofi
		mkdir -p "$r/versions/$2"
		cp "$target/release/goofi" "$r/goofi"
		tar -xzf "$work/rel/v$2/goofi-$2-$platform.tar.gz" -C "$r/versions/$2"
		receipt >"$r/install.json"
		echo "$2" >"$r/current"
		if [ "$1" = old ]; then
			printf '#!/bin/sh\nexec "${0%%/MacOS/*}/Resources/goofi/goofi" "$@"\n' >"$c/MacOS/goofi"
			chmod 755 "$c/MacOS/goofi"
		else
			cp "$work/bin/shim" "$c/MacOS/goofi"
		fi
		codesign --force -s - "$r/goofi" "$r/versions/$2/goofi-app" >/dev/null 2>&1
		;;
	new)
		r=$c/Resources/seed
		mkdir -p "$r/tree"
		cp "$work/bin/stub" "$c/MacOS/goofi"
		# The main executable: the icon's entry, which runs the stub as `goofi open` and ends.
		cp "$target/release/goofi-open" "$c/MacOS/goofi-open"
		codesign --force --options runtime -s - "$c/MacOS/goofi" >/dev/null 2>&1
		mkdir -p "$c/Helpers"
		cp "$target/release/goofi" "$c/Helpers/goofi-launcher"
		tar -xzf "$work/rel/v$2/goofi-$2-$platform.tar.gz" -C "$r/tree"
		receipt >"$r/install.json"
		echo "$2" >"$r/VERSION"
		# The fixed programs carry the hardened runtime, as a notarized app must.
		codesign --force --options runtime -s - "$c/Helpers/goofi-launcher" >/dev/null 2>&1
		;;
	esac
	if [ "$1" = new ]; then codesign --force --options runtime -s - "$out/Goofi.app" >/dev/null 2>&1; else codesign --force -s - "$out/Goofi.app" >/dev/null 2>&1; fi
	say "app $1 $2: verify --deep --strict exit=$(codesign --verify --deep --strict "$out/Goofi.app" >/dev/null 2>&1; echo $?); flags $(codesign -dv "$out/Goofi.app" 2>&1 | grep -o 'flags=[^ ]*')"
}
seal() { codesign --verify --deep --strict "$1" >/dev/null 2>&1 && echo valid || echo INVALID; }
# A digest of every file of a bundle and its mode: changes when anything in it is written.
bundle_digest() { (cd "$1" && find . -type f -exec stat -f '%N %p %z' {} + | sort | shasum | cut -c1-12); }

python3 -m http.server --bind 127.0.0.1 --directory "$work/www" "$port" >"$work/log/http.log" 2>&1 &
http=$!
trap 'kill "$http" 2>/dev/null' EXIT
for _ in $(seq 1 100); do curl -fs "$base/dist/" >/dev/null && break; sleep 0.1; done

api() { curl -s -m 60 -X "$1" "http://127.0.0.1:$3$2"; }
field() { python3 -c 'import json,sys
try: v=json.load(sys.stdin)
except Exception: print("no-answer"); sys.exit()
print(v.get(sys.argv[1]) if isinstance(v,dict) else None)' "$1"; }
# serves VERSION PORT ROOT [quarter seconds] [reader]: the server answers VERSION, the root names
# it current and no switch is pending. The reader reads a file of the root (sudo for another user).
serves() {
	local seen=none rd=${5:-cat}
	for _ in $(seq 1 "${4:-120}"); do
		seen=$(api GET /api/version "$2" | field version)
		if [ "$seen" = "$1" ] && [ "$($rd "$3/current" 2>/dev/null)" = "$1" ] && ! $rd "$3/next.json" >/dev/null 2>&1; then
			echo "$1"
			return
		fi
		sleep 0.25
	done
	echo "$seen(current=$($rd "$3/current" 2>/dev/null))"
}
# The processes this script started from a bundle or a root, found by path, ended by pid.
stop_paths() {
	local p
	for p in "$@"; do
		ps -axo pid=,command= | awk -v r="$p" 'index($0, r) > 0 && $0 !~ /awk/ { print $1 }'
	done | sort -u | while read -r pid; do sudo kill -TERM "$pid" 2>/dev/null; done
	sleep 1
}

if [ "$part" = app ]; then
	for v in 1.0.0 2.0.0; do make_app new "$v"; done
	make_app old 1.0.0
	make_app shim 1.0.0

	say "==== 1. open: the round 9 app against the new layout (fresh copies, no quarantine) ===="
	inst=$HOME/Applications/Goofi.app
	mkdir -p "$HOME/Applications"
	open_run() { # layout args...
		local lay=$1 c code r since
		shift
		stop_paths "$inst" "$uroot"
		rm -rf "$inst" "$uroot"
		ditto "$work/app-$lay-1.0.0/Goofi.app" "$inst"
		case $lay in new) r=$uroot ;; *) r=$inst/Contents/Resources/goofi ;; esac
		c="seal before=$(seal "$inst") quarantine=$(xattr -p com.apple.quarantine "$inst" >/dev/null 2>&1 && echo set || echo absent)"
		since=$(date '+%Y-%m-%d %H:%M:%S')
		tmo 20 open -a "$inst" "$@" >"$work/log/open.out" 2>&1
		code=$?
		c="$c; open exit=$code"
		local p=8700
		[ "${2:-}" = --port ] && p=$3
		c="$c serves $(serves 1.0.0 "$p" "$r" 40)"
		local key=$lay$#
		if [ ! -e "$work/log/open-$key.said" ]; then
		cp "$work/log/open.out" "$work/log/open-$key.said"
		tmo 60 log show --style compact --start "$since" --predicate 'subsystem == "com.apple.launchservices" OR process == "syspolicyd" OR process == "amfid" OR process == "kernel" OR eventMessage CONTAINS[c] "goofi"' 2>/dev/null |
			grep -iE 'goofi|refus|denied|error|fail|launch' | grep -v 'log show' | tail -8 >"$work/log/open-$key.log"
		fi
		stop_paths "$inst" "$uroot"
		c="$c; seal after=$(seal "$inst")"
		echo "$c"
	}
	five() { # label command args...
		local all="" one i label=$1
		shift
		say "---- $label ----"
		for i in 1 2 3 4 5; do
			one=$("$@")
			printf '    [%s %s] %s\n' "$label" "$i" "$one" >&2
			all="$all$one"$'\n'
		done
		last=$(printf '%s' "$all" | sort | uniq -c | sed 's/^ */    x/')
		say "$last"
	}
	said() { # key: the layout and the count of open's arguments
		say "    open said (run 1): $(one_line 300 <"$work/log/open-$1.said")"
		sed "s|$HOME|~|g" "$work/log/open-$1.log" | cut -c1-260 | sed 's/^/    log: /'
	}
	if [ "${MAC_SECTIONS:-all}" = all ]; then
	five 'BROKEN round 9 app, script main executable, open -a (no arguments)' open_run old
	said old0
	five 'BROKEN round 9 app, open -a --args --port 28741' open_run old --args --port 28741
	said old3
	five 'round 9 layout with a Mach-O main executable (the shim), open -a' open_run shim
	said shim0
	five 'new layout (stub, root outside the bundle), open -a' open_run new
	said new0
	five 'new layout, open -a --args --port 28741' open_run new --args --port 28741
	fi

	say "==== 1b. the cause: a refused open of a quarantined app, then open without the attribute ===="
	qmark() { xattr -w com.apple.quarantine "0081;$(printf '%x' "$(date +%s)");Safari;" "$1"; }
	q_run() { # mode: never | before | after
		local c code since
		stop_paths "$inst" "$uroot"
		rm -rf "$inst" "$uroot"
		ditto "$work/app-new-1.0.0/Goofi.app" "$inst"
		c="mode $1"
		if [ "$1" != never ]; then qmark "$inst"; fi
		if [ "$1" = after ]; then
			since=$(date '+%Y-%m-%d %H:%M:%S')
			tmo 20 open -a "$inst" >"$work/log/q1.out" 2>&1
			code=$?
			c="$c; quarantined: open exit=$code serves $(serves 1.0.0 8700 "$uroot" 20) said: $(one_line 120 <"$work/log/q1.out")"
			[ -e "$work/log/q-gk.log" ] || tmo 60 log show --style compact --start "$since" --predicate 'process == "syspolicyd" OR subsystem == "com.apple.launchservices"' 2>/dev/null | grep -iE 'goofi|deny|reject|assess|evaluat|gatekeeper|malware|notari' | tail -8 >"$work/log/q-gk.log"
			stop_paths "$inst" "$uroot"
		fi
		if [ "$1" != never ]; then xattr -dr com.apple.quarantine "$inst"; fi
		c="$c; attribute now: $(xattr -p com.apple.quarantine "$inst" >/dev/null 2>&1 && echo set || echo absent)"
		since=$(date '+%Y-%m-%d %H:%M:%S')
		tmo 20 open -a "$inst" >"$work/log/q2.out" 2>&1
		code=$?
		c="$c; open exit=$code serves $(serves 1.0.0 8700 "$uroot" 40) said: $(one_line 120 <"$work/log/q2.out")"
		if [ "$code" != 0 ] && [ ! -e "$work/log/q-after.log" ]; then
			tmo 60 log show --style compact --start "$since" --predicate 'process == "syspolicyd" OR subsystem == "com.apple.launchservices" OR process == "amfid"' 2>/dev/null | grep -iE 'goofi|deny|reject|assess|evaluat|gatekeeper|malware|notari|fail' | tail -10 >"$work/log/q-after.log"
		fi
		stop_paths "$inst" "$uroot"
		echo "$c"
	}
	if [ "${MAC_SECTIONS:-all}" = all ]; then
	five 'new layout, never quarantined' q_run never
	five 'new layout, quarantine set and removed before any open' q_run before
	five 'BROKEN: new layout, quarantined open refused, then the attribute removed' q_run after
	for l in q-gk q-after; do [ -e "$work/log/$l.log" ] && sed "s|$HOME|~|g" "$work/log/$l.log" | cut -c1-300 | sed "s/^/    log ($l): /"; done
	fi

	say "==== 2. the button update with the new layout, the user who installed (admin) ===="
	# open starts version 1; the button applies 2.0.0; the next open starts 2.0.0.
	update_run() {
		local c d0 code
		stop_paths "$inst" "$uroot"
		rm -rf "$inst" "$uroot"
		ditto "$work/app-new-1.0.0/Goofi.app" "$inst"
		d0=$(bundle_digest "$inst")
		publish v1.0.0
		tmo 20 open -a "$inst" >/dev/null 2>&1
		c="open exit=$? serves $(serves 1.0.0 8700 "$uroot" 80)"
		publish v2.0.0
		c="$c; button: check=$(api POST /api/update/check 8700 | field state) apply=$(api POST /api/update/apply 8700 | field ok)"
		stop_paths "$inst" "$uroot"
		tmo 20 open -a "$inst" >/dev/null 2>&1
		code=$?
		c="$c; open again exit=$code serves $(serves 2.0.0 8700 "$uroot" 120) previous=$(cat "$uroot/previous" 2>/dev/null || echo none) trees=$(ls "$uroot/versions" | tr '\n' ',')"
		c="$c; seal=$(seal "$inst") bundle-unchanged=$([ "$(bundle_digest "$inst")" = "$d0" ] && echo yes || echo NO) quarantine on the new tree: $(xattr -p com.apple.quarantine "$uroot/versions/2.0.0/goofi-app" >/dev/null 2>&1 && echo set || echo absent)"
		c="$c; rollback=$(api POST /api/update/rollback 8700 | field ok)"
		stop_paths "$inst" "$uroot"
		tmo 20 open -a "$inst" >/dev/null 2>&1
		code=$?
		c="$c open exit=$code serves $(serves 1.0.0 8700 "$uroot" 120) previous=$(cat "$uroot/previous" 2>/dev/null || echo none) seal=$(seal "$inst") bundle-unchanged=$([ "$(bundle_digest "$inst")" = "$d0" ] && echo yes || echo NO)"
		stop_paths "$inst" "$uroot"
		# The uninstall of this door: the op of the launcher empties the root, the user removes the app.
		GOOFI_INSTALL_ROOT="$uroot" "$inst/Contents/Helpers/goofi-launcher" --uninstall >"$work/log/uninstall.out" 2>&1
		code=$?
		rm -rf "$inst"
		c="$c; uninstall exit=$code root=$([ -e "$uroot" ] && echo "present: $(ls -A "$uroot" | tr '\n' ',')" || echo absent)"
		echo "$c"
	}
	five 'new layout: open, button update, open again, one version back, uninstall' update_run
	must 'open exit=0 serves 1\.0\.0; button: check=available apply=True; open again exit=0 serves 2\.0\.0 previous=1\.0\.0 trees=1\.0\.0,2\.0\.0,; seal=valid bundle-unchanged=yes quarantine on the new tree: absent; rollback=True open exit=0 serves 1\.0\.0 previous=2\.0\.0 seal=valid bundle-unchanged=yes; uninstall exit=0 root=absent$'
	# A version waits: the page staged it while goofi serves the version before. A second start
	# on the port is refused and judges nothing, and the cancel from the page removes the version
	# that waits.
	waiting_run() {
		local c code
		waits() { if [ -e "$uroot/next.json" ]; then field version <"$uroot/next.json"; else echo none; fi; }
		stop_paths "$inst" "$uroot"
		rm -rf "$inst" "$uroot"
		ditto "$work/app-new-1.0.0/Goofi.app" "$inst"
		publish v1.0.0
		tmo 20 open -a "$inst" >/dev/null 2>&1
		c="open exit=$? serves $(serves 1.0.0 8700 "$uroot" 80)"
		publish v2.0.0
		c="$c; download=$(api POST /api/update/download 8700 | field ok) waits=$(waits)"
		GOOFI_INSTALL_ROOT="$uroot" tmo 60 "$inst/Contents/Helpers/goofi-launcher" --port 8700 >"$work/log/second.out" 2>&1
		code=$?
		c="$c; a second start on the port: exit=$code, $(grep -c 'already runs there' "$work/log/second.out") line says that goofi runs there, waits=$(waits)"
		c="$c; cancel=$(api POST /api/update/cancel 8700 | field ok) waits=$(waits) tree=$([ -e "$uroot/versions/2.0.0" ] && echo present || echo absent) reason=$(field kind <"$uroot/update-error.json") serves $(serves 1.0.0 8700 "$uroot" 40)"
		stop_paths "$inst" "$uroot"
		GOOFI_INSTALL_ROOT="$uroot" "$inst/Contents/Helpers/goofi-launcher" --uninstall >"$work/log/uninstall.out" 2>&1
		code=$?
		rm -rf "$inst"
		c="$c; uninstall exit=$code root=$([ -e "$uroot" ] && echo "present: $(ls -A "$uroot" | tr '\n' ',')" || echo absent)"
		echo "$c"
	}
	five 'new layout: a version waits, a second start, the cancel from the page' waiting_run
	must 'open exit=0 serves 1\.0\.0; download=True waits=2\.0\.0; a second start on the port: exit=69, 1 line says that goofi runs there, waits=2\.0\.0; cancel=True waits=none tree=absent reason=cancelled serves 1\.0\.0; uninstall exit=0 root=absent$'
	# BROKEN control: the round 9 layout writes the update into the bundle.
	old_update() {
		local c r=$inst/Contents/Resources/goofi
		stop_paths "$inst" "$uroot"
		rm -rf "$inst"
		ditto "$work/app-shim-1.0.0/Goofi.app" "$inst"
		publish v1.0.0
		"$inst/Contents/MacOS/goofi" --port 28742 >>"$work/log/old.log" 2>&1 &
		c="serves $(serves 1.0.0 28742 "$r" 80)"
		publish v2.0.0
		c="$c; apply=$(api POST /api/update/apply 28742 | field ok)"
		stop_paths "$inst"
		"$inst/Contents/MacOS/goofi" --port 28742 >>"$work/log/old.log" 2>&1 &
		c="$c; serves $(serves 2.0.0 28742 "$r" 120); seal=$(seal "$inst")"
		stop_paths "$inst"
		echo "BROKEN round 9 layout: $c"
	}
	five 'BROKEN control: the round 9 layout (root in the bundle)' old_update

	say "==== 3. a standard user (not admin): from ~/Applications and from /Applications ===="
	sudo sysadminctl -addUser gu -password 'goofi-probe-1' >/dev/null 2>&1
	say "user gu: $(id gu 2>&1); $(dseditgroup -o checkmember -m gu admin 2>&1 | head -1)"
	gu_root="/Users/gu/Library/Application Support/goofi"
	as_gu() { sudo -u gu -H env -i HOME=/Users/gu PATH=/usr/bin:/bin:/usr/sbin:/sbin sh -c "$1"; }
	sread() { sudo cat "$1"; }
	gu_run() { # where: home or system
		local c app d0 p=28743
		stop_paths "/Users/gu/Applications/Goofi.app" "/Applications/Goofi.app" "$gu_root"
		sudo rm -rf "$gu_root" /Users/gu/Applications/Goofi.app /Users/gu/dl
		sudo rm -rf /Applications/Goofi.app
		publish v1.0.0
		if [ "$1" = home ]; then
			app=/Users/gu/Applications/Goofi.app
			as_gu "mkdir -p ~/Applications ~/dl && curl -fsSL $base/Goofi-new-1.0.0.dmg -o ~/dl/Goofi.dmg && hdiutil attach -quiet -nobrowse -mountpoint ~/dl/mnt ~/dl/Goofi.dmg && cp -R ~/dl/mnt/Goofi.app ~/Applications/ && hdiutil detach -quiet ~/dl/mnt" >"$work/log/gu.log" 2>&1
			c="gu copies the disk image to ~/Applications: exit=$?"
		else
			app=/Applications/Goofi.app
			ditto "$work/app-new-1.0.0/Goofi.app" "$app"
			c="admin put it in /Applications; gu can write the bundle: $(as_gu "test -w '$app/Contents' && echo yes || echo no")"
		fi
		d0=$(sudo sh -c "cd '$app' && find . -type f -exec stat -f '%N %p %z' {} + | sort | shasum | cut -c1-12")
		as_gu "'$app/Contents/MacOS/goofi' --port $p >/dev/null 2>&1 &"
		c="$c; gu starts it: serves $(serves 1.0.0 $p "$gu_root" 80 sread)"
		publish v2.0.0
		c="$c; button: apply=$(api POST /api/update/apply $p | field ok)"
		stop_paths "$app" "$gu_root"
		as_gu "'$app/Contents/MacOS/goofi' --port $p >/dev/null 2>&1 &"
		c="$c; again: serves $(serves 2.0.0 $p "$gu_root" 120 sread) previous=$(sudo cat "$gu_root/previous" 2>/dev/null || echo none) trees=$(sudo ls "$gu_root/versions" | tr '\n' ',')"
		c="$c; seal=$(seal "$app") bundle-unchanged=$([ "$(sudo sh -c "cd '$app' && find . -type f -exec stat -f '%N %p %z' {} + | sort | shasum | cut -c1-12")" = "$d0" ] && echo yes || echo NO) owner of the root: $(sudo stat -f %Su "$gu_root")"
		c="$c; rollback=$(api POST /api/update/rollback $p | field ok)"
		stop_paths "$app" "$gu_root"
		as_gu "'$app/Contents/MacOS/goofi' --port $p >/dev/null 2>&1 &"
		c="$c serves $(serves 1.0.0 $p "$gu_root" 120 sread) previous=$(sudo cat "$gu_root/previous" 2>/dev/null || echo none)"
		stop_paths "$app" "$gu_root"
		as_gu "GOOFI_INSTALL_ROOT='$gu_root' '$app/Contents/Helpers/goofi-launcher' --uninstall" >"$work/log/uninstall-gu.out" 2>&1
		c="$c; uninstall as gu exit=$? root=$(sudo test -e "$gu_root" && echo present || echo absent)"
		echo "$c"
	}
	for v in 1.0.0; do hdiutil create -quiet -volname goofi -srcfolder "$work/app-new-$v" -ov -format UDZO "$work/www/Goofi-new-$v.dmg"; done
	five 'standard user, the disk image into ~/Applications' gu_run home
	must 'exit=0; gu starts it: serves 1\.0\.0; button: apply=True; again: serves 2\.0\.0 previous=1\.0\.0 trees=1\.0\.0,2\.0\.0,; seal=valid bundle-unchanged=yes owner of the root: gu; rollback=True serves 1\.0\.0 previous=2\.0\.0; uninstall as gu exit=0 root=absent$'
	five 'standard user, the app that an admin put in /Applications' gu_run system
	must 'gu can write the bundle: no; gu starts it: serves 1\.0\.0; button: apply=True; again: serves 2\.0\.0 previous=1\.0\.0 trees=1\.0\.0,2\.0\.0,; seal=valid bundle-unchanged=yes owner of the root: gu; rollback=True serves 1\.0\.0 previous=2\.0\.0; uninstall as gu exit=0 root=absent$'
	sudo rm -rf /Applications/Goofi.app
	sudo sysadminctl -deleteUser gu >/dev/null 2>&1

	say "==== 4. the icon (round 14): the page, a second click, Quit, the update and one version back ===="
	# The chain from the click to the page: the Dock or the Finder asks LaunchServices to open the
	# bundle; it runs the main executable, Contents/MacOS/goofi-open; that runs the stub as
	# `goofi open` in a new session and ends; the stub places the seed and execs the launcher; the
	# version serves and runs `open URL`; Safari reads the page. `open -a` is the same request to
	# LaunchServices. BROKEN: the round 13 form, the stub as the main executable that becomes the
	# launcher of `goofi open` in the app's own process (built with -DEXEC_OPEN).
	say "the declaration in the SDK: $(grep -h -A3 'CFUserNotificationDisplayAlert(' "$(xcrun --show-sdk-path)/System/Library/Frameworks/CoreFoundation.framework/Headers/CFUserNotification.h" | tr -s ' \n' ' ')"
	# A copy of the new layout with another main executable and Info.plist keys, signed again.
	variant() { # name form(entry|exec) [plist key]
		local out=$work/app-$1-1.0.0 c
		rm -rf "$out"
		mkdir -p "$out"
		ditto "$work/app-new-1.0.0/Goofi.app" "$out/Goofi.app"
		c=$out/Goofi.app/Contents
		[ "$2" = exec ] && cp "$work/bin/stub-exec-open" "$c/MacOS/goofi-open"
		[ -n "${3:-}" ] && plutil -insert "$3" -bool true "$c/Info.plist"
		codesign --force --options runtime -s - "$out/Goofi.app" >/dev/null 2>&1
		say "app $1: main executable $(plutil -extract CFBundleExecutable raw "$c/Info.plist") ($2), ${3:-no key}; verify --deep --strict exit=$(codesign --verify --deep --strict "$out/Goofi.app" >/dev/null 2>&1; echo $?)"
	}
	variant exec exec
	for k in LSUIElement LSBackgroundOnly; do variant "entry-$k" entry "$k"; variant "exec-$k" exec "$k"; done
	reads() { api GET /api/seen 8700 | python3 -c 'import json,sys
try: print(len(json.load(sys.stdin)["seen"]))
except Exception: print(0)'; }
	read_times() { local n=0 i; for i in $(seq 1 "${2:-120}"); do n=$(reads); [ "$n" -ge "$1" ] && break; sleep 0.25; done; echo "$n"; }
	ours() { ps -axo pid=,command= | awk -v a="$inst" -v r="$uroot" '(index($0, a) > 0 || index($0, r) > 0) && $0 !~ /awk/ { print $1 }' | tr '\n' ' '; }
	gone() { local i; for i in $(seq 1 240); do if [ -z "$(ours)" ] && ! curl -s -m 2 http://127.0.0.1:8700/ >/dev/null; then echo gone; return; fi; sleep 0.25; done; echo "left: $(ours)"; }
	# What LaunchServices holds for the bundle: ten looks, half a second apart.
	ls_watch() {
		local i asn seen=""
		for i in 1 2 3 4 5 6 7 8 9 10; do
			asn=$(lsappinfo find bundleid=org.goofi.standin 2>/dev/null | head -1)
			if [ -n "$asn" ]; then seen="$seen $(lsappinfo info -only ApplicationType "$asn" 2>/dev/null | sed -n 's/.*"ApplicationType"="\([^"]*\)".*/\1/p' | head -1)"; else seen="$seen -"; fi
			sleep 0.5
		done
		printf '%s\n' "$seen" | tr ' ' '\n' | grep . | sort | uniq -c | awk '{ printf "%s%s x%s", (NR > 1 ? ", " : ""), $2, $1 }'
	}
	icon_run() {
		local c
		stop_paths "$inst" "$uroot"
		rm -rf "$inst" "$uroot"
		ditto "$work/app-new-1.0.0/Goofi.app" "$inst"
		publish v1.0.0
		tmo 20 open -a "$inst" >/dev/null 2>&1
		c="open exit=$? serves $(serves 1.0.0 8700 "$uroot" 80) console=$(api GET /api/version 8700 | field console) page read $(read_times 1)"
		c="$c; LaunchServices after: $(ls_watch)"
		tmo 20 open -a "$inst" >/dev/null 2>&1
		c="$c; second open exit=$? page read $(read_times 2)"
		publish v2.0.0
		c="$c; button: check=$(api POST /api/update/check 8700 | field state) apply=$(api POST /api/update/apply 8700 | field ok), serves $(serves 2.0.0 8700 "$uroot" 120)"
		c="$c; rollback=$(api POST /api/update/rollback 8700 | field ok), serves $(serves 1.0.0 8700 "$uroot" 120)"
		c="$c; Quit from the page: $(api POST /api/quit 8700 | field ok), $(gone)"
		tmo 20 open -a "$inst" >/dev/null 2>&1
		c="$c; open exit=$? serves $(serves 1.0.0 8700 "$uroot" 80) page read $(read_times 1)"
		c="$c; goofi quit: $(tmo 60 "$inst/Contents/MacOS/goofi" quit | field ok), $(gone)"
		stop_paths "$inst" "$uroot"
		GOOFI_INSTALL_ROOT="$uroot" "$inst/Contents/Helpers/goofi-launcher" --uninstall >"$work/log/uninstall.out" 2>&1
		c="$c; uninstall exit=$? seal=$(seal "$inst")"
		rm -rf "$inst"
		echo "$c"
	}
	five 'the icon: open, a second open, the button update and back, Quit from the page, goofi quit' icon_run
	must 'open exit=0 serves 1\.0\.0 console=none page read 1; LaunchServices after: - x10; second open exit=0 page read 2; button: check=available apply=True, serves 2\.0\.0; rollback=True, serves 1\.0\.0; Quit from the page: True, gone; open exit=0 serves 1\.0\.0 page read 1; goofi quit: True, gone; uninstall exit=0 seal=valid$'
	broken_icon() {
		local c
		stop_paths "$inst" "$uroot"
		rm -rf "$inst" "$uroot"
		ditto "$work/app-exec-1.0.0/Goofi.app" "$inst"
		publish v1.0.0
		tmo 20 open -a "$inst" >/dev/null 2>&1
		c="open exit=$? serves $(serves 1.0.0 8700 "$uroot" 80) page read $(read_times 1)"
		c="$c; LaunchServices after: $(ls_watch)"
		tmo 20 open -a "$inst" >/dev/null 2>&1
		c="$c; second open exit=$? page read $(read_times 2)"
		c="$c; Quit from the page: $(api POST /api/quit 8700 | field ok), $(gone)"
		stop_paths "$inst" "$uroot"
		GOOFI_INSTALL_ROOT="$uroot" "$inst/Contents/Helpers/goofi-launcher" --uninstall >/dev/null 2>&1
		rm -rf "$inst"
		echo "BROKEN exec form: $c"
	}
	five 'BROKEN: the stub as the main executable becomes the launcher of goofi open' broken_icon
	must 'second open exit=0 page read 1;'
	# Observations, once each: what LaunchServices shows from the open on, a second open, and
	# what a quit Apple event (the Quit of the Dock menu) does.
	observe() { # app name
		local c
		stop_paths "$inst" "$uroot"
		rm -rf "$inst" "$uroot"
		ditto "$work/app-$1-1.0.0/Goofi.app" "$inst"
		publish v1.0.0
		tmo 20 open -a "$inst" >/dev/null 2>&1
		c="open exit=$?; LaunchServices from the open: $(ls_watch)"
		c="$c; serves $(serves 1.0.0 8700 "$uroot" 80) page read $(read_times 1)"
		tmo 20 open -a "$inst" >/dev/null 2>&1
		c="$c; second open exit=$? page read $(read_times 2 60)"
		c="$c; quit Apple event: $(tmo 15 osascript -e 'if application id "org.goofi.standin" is running then' -e 'tell application id "org.goofi.standin" to quit' -e 'return "sent"' -e 'else' -e 'return "not running"' -e 'end if' 2>&1 | one_line 120) exit=$?"
		sleep 3
		c="$c; then serves $(api GET /api/version 8700 | field version)"
		c="$c; Quit from the page: $(api POST /api/quit 8700 | field ok), $(gone)"
		stop_paths "$inst" "$uroot"
		GOOFI_INSTALL_ROOT="$uroot" "$inst/Contents/Helpers/goofi-launcher" --uninstall >/dev/null 2>&1
		rm -rf "$inst"
		say "    [observe $1] $c"
	}
	for a in new exec entry-LSUIElement exec-LSUIElement entry-LSBackgroundOnly exec-LSBackgroundOnly; do observe "$a"; done

	if [ "${MAC_SECTIONS:-all}" = all ]; then
	say "==== 4. hardened runtime: a program outside the bundle, and a library ===="
	child=$work/rt
	mkdir -p "$child"
	tar -xzf "$work/rel/v2.0.0/goofi-2.0.0-$platform.tar.gz" -C "$child"
	cp "$child/goofi-app" "$child/linker-signed"
	cp "$child/goofi-app" "$child/adhoc"
	codesign --force -s - "$child/adhoc" >/dev/null 2>&1
	cp "$child/goofi-app" "$child/unsigned"
	codesign --remove-signature "$child/unsigned" >/dev/null 2>&1
	say "children: linker-signed: $(codesign -dv "$child/linker-signed" 2>&1 | grep -o 'flags=[^ ]*' | head -1); adhoc: $(codesign -dv "$child/adhoc" 2>&1 | grep -o 'flags=[^ ]*' | head -1); unsigned: $(codesign -dv "$child/unsigned" 2>&1 | tail -1)"
	cp "$work/bin/exec" "$work/bin/exec-plain"
	codesign --force -s - "$work/bin/exec-plain" >/dev/null 2>&1
	cp "$work/bin/exec" "$work/bin/exec-runtime"
	codesign --force --options runtime -s - "$work/bin/exec-runtime" >/dev/null 2>&1
	printf '<?xml version="1.0" encoding="UTF-8"?>\n<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">\n<plist version="1.0"><dict><key>com.apple.security.cs.disable-library-validation</key><true/></dict></plist>\n' >"$work/dlv.plist"
	cp "$work/bin/exec" "$work/bin/exec-runtime-nolv"
	codesign --force --options runtime --entitlements "$work/dlv.plist" -s - "$work/bin/exec-runtime-nolv" >/dev/null 2>&1
	clang -dynamiclib -o "$child/lib-adhoc.dylib" "$here/mac-lib.c" && codesign --force -s - "$child/lib-adhoc.dylib" >/dev/null 2>&1
	say "parents: exec-plain $(codesign -dv "$work/bin/exec-plain" 2>&1 | grep -o 'flags=[^ ]*'); exec-runtime $(codesign -dv "$work/bin/exec-runtime" 2>&1 | grep -o 'flags=[^ ]*')"
	rt() { # parent child
		echo "$1 starts $2 --probe: $(tmo 30 "$work/bin/$1" "$child/$2" --probe 2>&1 | tail -1 | cut -c1-80)"
	}
	for parent in exec-plain exec-runtime; do
		for c in linker-signed adhoc unsigned; do five "$parent, $c child" rt "$parent" "$c"; done
	done
	lv() { echo "$1 dlopen of an ad hoc library: $("$work/bin/$1" -l "$child/lib-adhoc.dylib" 2>&1 | one_line 180)"; }
	for parent in exec-plain exec-runtime exec-runtime-nolv; do five "$parent, library" lv "$parent"; done
	fi
fi

if [ "$part" = cask ]; then
	for v in 1.0.0 2.0.0 3.0.0; do
		make_app new "$v"
		hdiutil create -quiet -volname goofi -srcfolder "$work/app-new-$v" -ov -format UDZO "$work/www/Goofi-new-$v.dmg"
	done
	make_app shim 1.0.0
	hdiutil create -quiet -volname goofi -srcfolder "$work/app-shim-1.0.0" -ov -format UDZO "$work/www/Goofi-shim-1.0.0.dmg"
	BREW=$(command -v brew)
	brew() { tmo 300 "$BREW" "$@"; }
	say "Homebrew: $(brew --version | head -1)"
	brew untap doors/probe >/dev/null 2>&1
	brew tap-new doors/probe >"$work/log/tap.log" 2>&1
	tap=$(brew --repository doors/probe)
	mkdir -p "$tap/Casks"
	app=/Applications/Goofi.app
	cask() { # version layout
		local sha bin
		sha=$(shasum -a 256 "$work/www/Goofi-$2-$1.dmg" | cut -d ' ' -f 1)
		case $2 in new) bin="#{appdir}/Goofi.app/Contents/MacOS/goofi" ;; *) bin="#{appdir}/Goofi.app/Contents/Resources/goofi/goofi" ;; esac
		cat >"$tap/Casks/goofi.rb" <<EOF
cask "goofi" do
  version "$1"
  sha256 "$sha"

  url "$base/Goofi-$2-#{version}.dmg"
  name "goofi"
  desc "Real-time node-based platform for biosignals, audio and graphics"
  homepage "https://github.com/KairosHive/goofi"

  auto_updates true
  depends_on macos: :big_sur

  app "Goofi.app"
  binary "$bin"

  zap trash: [
    "~/Library/Application Support/goofi",
    "~/Library/Caches/goofi",
  ]
end
EOF
	}
	cask 1.0.0 new
	say "---- the cask (new layout) ----"
	sed 's/^/    | /' "$tap/Casks/goofi.rb"
	say "brew trust --cask doors/probe/goofi: exit=$(brew trust --cask doors/probe/goofi >/dev/null 2>&1; echo $?); brew style: exit=$(brew style --cask doors/probe/goofi >"$work/log/style.log" 2>&1; echo $?) $(grep -m1 -E ' [CW]: ' "$work/log/style.log" | sed "s|$tap|TAP|")"
	p=28744
	ident() { stat -f '%i' "$app/Contents/MacOS/goofi" 2>/dev/null; }
	# TEST ONLY: brew sets the quarantine attribute and Gatekeeper rejects an app with no
	# Developer ID (round 9); the attribute is taken off to measure the rest.
	unq() { xattr -dr com.apple.quarantine "$app" 2>/dev/null; }
	run_app() { "$app/Contents/MacOS/goofi" --port $p >>"$work/log/cask.log" 2>&1 & }
	cask_cycle() {
		local c before
		stop_paths "$app" "$uroot"
		tmo 120 brew uninstall --cask --force --zap goofi >/dev/null 2>&1
		rm -rf "$uroot"
		publish v1.0.0
		cask 1.0.0 new
		brew install --cask doors/probe/goofi >/dev/null 2>&1
		c="install exit=$? quarantine=$(xattr -p com.apple.quarantine "$app" >/dev/null 2>&1 && echo set || echo absent)"
		unq
		run_app
		c="$c; serves $(serves 1.0.0 $p "$uroot" 80)"
		publish v2.0.0
		c="$c; button apply=$(api POST /api/update/apply $p | field ok)"
		stop_paths "$app" "$uroot"
		run_app
		c="$c, serves $(serves 2.0.0 $p "$uroot" 120)"
		stop_paths "$app" "$uroot"
		before=$(ident)
		cask 2.0.0 new
		brew upgrade --cask goofi >/dev/null 2>&1
		c="$c; cask 2.0.0: brew upgrade exit=$? app-replaced=$([ "$(ident)" = "$before" ] && echo no || echo yes)"
		unq
		run_app
		c="$c serves $(serves 2.0.0 $p "$uroot" 80) previous=$(cat "$uroot/previous" 2>/dev/null || echo none)"
		stop_paths "$app" "$uroot"
		# An older app put back over it (a 1.x bundle, as an old disk image or cask gives it).
		rm -rf "$app"
		ditto "$work/app-new-1.0.0/Goofi.app" "$app"
		run_app
		c="$c; the 1.0.0 app put back: serves $(serves 2.0.0 $p "$uroot" 80)"
		stop_paths "$app" "$uroot"
		publish v3.0.0
		cask 3.0.0 new
		brew upgrade --cask goofi >/dev/null 2>&1
		c="$c; cask 3.0.0: brew upgrade exit=$?"
		unq
		run_app
		c="$c serves $(serves 3.0.0 $p "$uroot" 120) previous=$(cat "$uroot/previous" 2>/dev/null || echo none) seal=$(seal "$app")"
		c="$c; rollback=$(api POST /api/update/rollback $p | field ok)"
		stop_paths "$app" "$uroot"
		run_app
		c="$c serves $(serves 2.0.0 $p "$uroot" 120) previous=$(cat "$uroot/previous" 2>/dev/null || echo none) seal=$(seal "$app")"
		stop_paths "$app" "$uroot"
		brew uninstall --cask --zap goofi >/dev/null 2>&1
		c="$c; uninstall --zap exit=$? app=$([ -e "$app" ] && echo present || echo absent) root=$([ -e "$uroot" ] && echo kept || echo removed)"
		echo "$c"
	}
	five() {
		local all="" one i label=$1
		shift
		say "---- $label ----"
		for i in 1 2 3 4 5; do
			one=$("$@")
			printf '    [%s %s] %s\n' "$label" "$i" "$one" >&2
			all="$all$one"$'\n'
		done
		last=$(printf '%s' "$all" | sort | uniq -c | sed 's/^ */    x/')
		say "$last"
	}
	five 'new layout: brew install, button update, brew upgrade, an older app back, brew upgrade, one version back, zap' cask_cycle
	must 'install exit=0 quarantine=set; serves 1\.0\.0; button apply=True, serves 2\.0\.0; cask 2\.0\.0: brew upgrade exit=0 app-replaced=yes serves 2\.0\.0 previous=1\.0\.0; the 1\.0\.0 app put back: serves 2\.0\.0; cask 3\.0\.0: brew upgrade exit=0 serves 3\.0\.0 previous=2\.0\.0 seal=valid; rollback=True serves 2\.0\.0 previous=3\.0\.0 seal=valid; uninstall --zap exit=0 app=absent root=removed$'
	# BROKEN control: the round 9 layout (root in the bundle) loses the update when the cask
	# puts its app back.
	old_cycle() {
		local c r=$app/Contents/Resources/goofi
		stop_paths "$app" "$uroot"
		tmo 120 brew uninstall --cask --force --zap goofi >/dev/null 2>&1
		publish v1.0.0
		cask 1.0.0 shim
		brew install --cask doors/probe/goofi >/dev/null 2>&1
		unq
		"$r/goofi" --port $p >>"$work/log/cask.log" 2>&1 &
		c="serves $(serves 1.0.0 $p "$r" 80)"
		publish v2.0.0
		c="$c; apply=$(api POST /api/update/apply $p | field ok)"
		stop_paths "$app"
		"$r/goofi" --port $p >>"$work/log/cask.log" 2>&1 &
		c="$c, serves $(serves 2.0.0 $p "$r" 120)"
		stop_paths "$app"
		brew reinstall --cask doors/probe/goofi >/dev/null 2>&1
		unq
		"$r/goofi" --port $p >>"$work/log/cask.log" 2>&1 &
		c="$c; brew reinstall of the cask: serves $(serves 2.0.0 $p "$r" 40)"
		stop_paths "$app"
		brew uninstall --cask --zap goofi >/dev/null 2>&1
		echo "BROKEN round 9 layout: $c"
	}
	five 'BROKEN control: the round 9 layout, brew reinstall after the button update' old_cycle
	brew untap doors/probe >/dev/null 2>&1
fi
exit "$bad"
