#!/usr/bin/env bash
# The macOS door, measured: Goofi.app in a disk image, a Homebrew cask in a local tap
# (auto_updates true), brew install, start, the update through the button's HTTP call, brew
# upgrade with and without --greedy, brew uninstall and --zap; five cycles; broken variants;
# the quarantine attribute and Gatekeeper's assessment of an app with no Developer ID.
#
#   bash mac.sh      (CARGO_TARGET_DIR holds the built prototype; RUNNER_TEMP is set)

set -u
here=$(cd "$(dirname "$0")" && pwd)
proto=$(cd "$here/../sac-probe/update" && pwd)
[ "${GITHUB_ACTIONS:-}" = true ] && [ -n "${RUNNER_TEMP:-}" ] || { echo "refused: this script runs on a CI runner only" >&2; exit 2; }
work=$RUNNER_TEMP/doors
target=${CARGO_TARGET_DIR:?}
port=28800
gport=28731
base="http://127.0.0.1:$port"
app=/Applications/Goofi.app
root=$app/Contents/Resources/goofi
export HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_INSTALL_CLEANUP=1 HOMEBREW_NO_ANALYTICS=1 HOMEBREW_NO_ENV_HINTS=1
export GIT_AUTHOR_NAME=probe GIT_AUTHOR_EMAIL=probe@localhost GIT_COMMITTER_NAME=probe GIT_COMMITTER_EMAIL=probe@localhost

say() { printf '%s\n' "$*"; }
# Progress, on stderr: where a step that hangs is.
step() { printf '%s %s\n' "$(date +%T)" "$*" >&2; }
# An external command with a time limit: exit 124 when the limit ends it.
tmo() { perl -e 'my $s = shift; my $p = fork; if ($p == 0) { exec @ARGV or exit 127 } $SIG{ALRM} = sub { kill "KILL", $p; print STDERR "TIMEOUT after $s s: @ARGV\n"; exit 124 }; alarm $s; waitpid($p, 0); exit($? >> 8)' "$@"; }
rm -rf "$work"
mkdir -p "$work/www/dist" "$work/rel" "$work/log"

BREW=$(command -v brew)
# Every brew call has a time limit: a prompt nobody answers ends as exit 124.
brew() { tmo 300 "$BREW" "$@"; }
say "==== inventory ===="
say "system: $(sw_vers -productName) $(sw_vers -productVersion) ($(sw_vers -buildVersion)), $(uname -m)"
say "user: $(id -un), groups: $(id -Gn | tr ' ' ',')"
say "Gatekeeper: $(spctl --status 2>&1); SIP: $(csrutil status 2>&1 | head -1)"
say "Homebrew: $(brew --version | head -1), prefix $(brew --prefix), owner of the prefix: $(stat -f %Su "$(brew --prefix)")"
say "/Applications: $(stat -f '%Su:%Sg %Sp' /Applications)"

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

plist() { # version
	cat <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>goofi</string>
<key>CFBundleIdentifier</key><string>org.goofi.standin</string>
<key>CFBundleName</key><string>goofi</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$1</string>
<key>CFBundleVersion</key><string>$1</string>
<key>LSMinimumSystemVersion</key><string>11.0</string>
</dict></plist>
EOF
}
# BROKEN layout: the prototype's install root in Contents/MacOS (launcher, receipt, versions/).
broken_app() { # version
	local c=$work/broken-$1/Goofi.app/Contents out code
	mkdir -p "$c/MacOS/versions/$1"
	cp "$target/release/goofi" "$c/MacOS/goofi"
	tar -xzf "$work/rel/v$1/goofi-$1-$platform.tar.gz" -C "$c/MacOS/versions/$1"
	echo '{}' >"$c/MacOS/install.json"
	plist "$1" >"$c/Info.plist"
	out=$(codesign --force --deep -s - "$work/broken-$1/Goofi.app" 2>&1)
	code=$?
	say "BROKEN layout (root in Contents/MacOS) $1: codesign exit=$code $(printf '%s' "$out" | tail -1 | sed "s|$work|W|g"); verify exit=$(codesign --verify --deep --strict "$work/broken-$1/Goofi.app" >/dev/null 2>&1; echo $?)"
}
# Goofi.app: the install root of the prototype is Contents/Resources/goofi (launcher, receipt,
# versions/); the bundle's program is a two-line script that starts the launcher.
make_app() { # version
	local out=$work/app-$1 c r o1 c1
	c=$out/Goofi.app/Contents
	r=$c/Resources/goofi
	mkdir -p "$c/MacOS" "$r/versions/$1"
	cp "$target/release/goofi" "$r/goofi"
	tar -xzf "$work/rel/v$1/goofi-$1-$platform.tar.gz" -C "$r/versions/$1"
	printf '{"manager": "self", "channel": "stable", "manifest_url": "%s/dist/manifest.json"}\n' "$base" >"$r/install.json"
	# The pointer an installer's `--adopt` writes elsewhere: a cask runs no program at install.
	echo "$1" >"$r/current"
	printf '#!/bin/sh\nexec "${0%%/MacOS/*}/Resources/goofi/goofi" "$@"\n' >"$c/MacOS/goofi"
	chmod 755 "$c/MacOS/goofi"
	plist "$1" >"$c/Info.plist"
	codesign --force -s - "$r/goofi" "$r/versions/$1/goofi-app" >/dev/null 2>&1
	o1=$(codesign --force -s - "$out/Goofi.app" 2>&1)
	c1=$?
	say "app $1: codesign ad hoc exit=$c1 $(printf '%s' "$o1" | tail -1 | sed "s|$work|W|g"); verify --deep --strict exit=$(codesign --verify --deep --strict "$out/Goofi.app" >/dev/null 2>&1; echo $?)"
	hdiutil create -quiet -volname goofi -srcfolder "$out" -ov -format UDZO "$work/www/Goofi-$1.dmg"
	say "Goofi-$1.dmg: $(stat -f %z "$work/www/Goofi-$1.dmg") bytes"
}
for v in 1.0.0 2.0.0 3.0.0; do broken_app "$v"; done
for v in 1.0.0 2.0.0 3.0.0; do make_app "$v"; done

python3 -m http.server --bind 127.0.0.1 --directory "$work/www" "$port" >"$work/log/http.log" 2>&1 &
http=$!
trap 'kill "$http" 2>/dev/null' EXIT
for _ in $(seq 1 100); do curl -fs "$base/dist/" >/dev/null && break; sleep 0.1; done

say "==== the local tap ===="
brew untap doors/probe >/dev/null 2>&1
brew tap-new doors/probe >"$work/log/tap.log" 2>&1
say "brew tap-new doors/probe: exit=$? $(tail -1 "$work/log/tap.log")"
tap=$(brew --repository doors/probe)
mkdir -p "$tap/Casks"
cask() { # version [auto_updates] [sha]
	local sha=${3:-$(shasum -a 256 "$work/www/Goofi-$1.dmg" | cut -d ' ' -f 1)} auto=""
	[ "${2:-yes}" = yes ] && auto="
  auto_updates true"
	cat >"$tap/Casks/goofi.rb" <<EOF
cask "goofi" do
  version "$1"
  sha256 "$sha"

  url "$base/Goofi-#{version}.dmg"
  name "goofi"
  desc "Real-time node-based platform for biosignals, audio and graphics"
  homepage "https://github.com/KairosHive/goofi"
$auto
  depends_on macos: ">= :big_sur"

  app "Goofi.app"
  binary "#{appdir}/Goofi.app/Contents/Resources/goofi/goofi"

  uninstall quit: "org.goofi.standin"

  zap trash: [
    "~/Library/Application Support/goofi",
    "~/Library/Caches/goofi",
  ]
end
EOF
}
cask 1.0.0
say "---- the cask ----"
sed 's/^/    | /' "$tap/Casks/goofi.rb"
report() { # label, command...
	local label=$1 out code
	shift
	out=$(tmo 300 "$@" 2>&1)
	code=$?
	say "$label: exit=$code"
	printf '%s\n' "$out" | sed -e 's/\x1b\[[0-9;]*m//g' -e "s|$tap|TAP|g" | grep -v '^$' | tail -15 | sed 's/^/    | /'
}
report 'brew audit, before any trust' brew audit --cask --strict doors/probe/goofi
report 'brew trust --cask doors/probe/goofi' brew trust --cask doors/probe/goofi
report 'brew style' brew style --cask doors/probe/goofi
report 'brew audit --cask --strict' brew audit --cask --strict doors/probe/goofi
report 'brew audit --cask --new --strict --online' brew audit --cask --new --strict --online doors/probe/goofi

api() { curl -s -m 60 -X "$1" "http://127.0.0.1:${3:-$gport}$2"; }
field() { python3 -c 'import json,sys
try: v=json.load(sys.stdin)
except Exception: print("no-answer"); sys.exit()
print(v.get(sys.argv[1]) if isinstance(v,dict) else None)' "$1"; }
serves() { # version [port] [quarter seconds]
	local seen=none
	for _ in $(seq 1 "${3:-240}"); do
		seen=$(api GET /api/version "${2:-$gport}" | field version)
		if [ "$seen" = "$1" ] && [ "$(cat "$root/current" 2>/dev/null)" = "$1" ] && [ ! -e "$root/next.json" ]; then
			echo "$1"
			return
		fi
		sleep 0.25
	done
	echo "$seen(current=$(cat "$root/current" 2>/dev/null))"
}
start() { "$root/goofi" --port "$gport" >>"$work/log/goofi.log" 2>&1 & gpid=$!; }
stop() { kill -TERM "$gpid" 2>/dev/null; wait "$gpid" 2>/dev/null; }
# The processes of the installed app that this script started through `open`: by path, then by pid.
stop_app() { ps -axo pid=,comm= | awk -v r="$root" 'index($2, r) == 1 { print $1 }' | while read -r p; do kill -TERM "$p" 2>/dev/null; done; sleep 1; }
ident() { stat -f '%i' "$root/goofi" 2>/dev/null; }
apps() { ls -d /Applications/Goofi*.app "$HOME"/Applications/Goofi*.app 2>/dev/null | wc -l | tr -d ' '; }
caskver() { brew list --cask --versions goofi 2>/dev/null | cut -d ' ' -f 2-; }

cycle() {
	local c out code before
	step "cycle $1: clean, install"
	tmo 120 brew uninstall --cask --force goofi >/dev/null 2>&1
	publish v1.0.0
	cask 1.0.0
	out=$(tmo 300 brew install --cask doors/probe/goofi 2>&1)
	code=$?
	[ "$1" = 1 ] && printf '%s\n' "$out" | sed 's/\x1b\[[0-9;]*m//g' | tail -6 | sed 's/^/      | /' >&2
	c="install exit=$code apps=$(apps) cask=$(caskver)"
	c="$c quarantine=$(xattr -p com.apple.quarantine "$app" >/dev/null 2>&1 && echo set || echo absent)"
	step "cycle $1: spctl"
	out=$(tmo 60 spctl --assess --type execute "$app" 2>&1)
	code=$?
	c="$c spctl exit=$code \"$(printf '%s' "$out" | tr '\n' ' ' | sed "s|$app|APP|g" | cut -c1-60)\""
	step "cycle $1: the linked command"
	out=$(tmo 30 "$(brew --prefix)/bin/goofi" --launcher-version 2>&1)
	code=$?
	c="$c cli exit=$code says=$(printf '%s' "$out" | tail -1 | cut -c1-60)"
	# Through Launch Services, as a click starts it.
	step "cycle $1: open"
	tmo 20 open -g -a "$app" --args --port "$((gport + 1))" 2>"$work/log/open.err"
	code=$?
	c="$c; open exit=$code serves $(serves 1.0.0 "$((gport + 1))" 60)"
	[ "$1" = 1 ] && say "      | open said: $(cat "$work/log/open.err")" >&2
	stop_app
	# TEST ONLY, the stand-in for a notarized app: Gatekeeper passes a notarized app; this run
	# has no Developer ID, so the quarantine attribute is taken off to measure the rest.
	xattr -dr com.apple.quarantine "$app"
	out=$(tmo 30 "$(brew --prefix)/bin/goofi" --launcher-version 2>&1)
	code=$?
	c="$c; WITHOUT quarantine: cli exit=$code says=$(printf '%s' "$out" | tail -1 | cut -c1-40)"
	tmo 20 open -g -a "$app" --args --port "$((gport + 1))" 2>"$work/log/open.err"
	code=$?
	c="$c open exit=$code serves $(serves 1.0.0 "$((gport + 1))" 80)"
	stop_app
	step "cycle $1: start, update"
	start
	c="$c; serves $(serves 1.0.0)"
	[ "$1" = 1 ] && tail -5 "$work/log/goofi.log" | sed 's/^/      | goofi: /' >&2
	publish v2.0.0
	c="$c; button: check=$(api POST /api/update/check | field state) apply=$(api POST /api/update/apply | field ok), serves $(serves 2.0.0)"
	stop
	c="$c, seal after the update: $(codesign --verify --deep --strict "$app" >/dev/null 2>&1 && echo valid || echo INVALID), quarantine on the new tree: $(xattr -p com.apple.quarantine "$root/versions/2.0.0/goofi-app" >/dev/null 2>&1 && echo set || echo absent)"
	step "cycle $1: open after the update"
	tmo 20 open -g -a "$app" --args --port "$((gport + 2))" 2>"$work/log/open2.err"
	code=$?
	c="$c, open exit=$code serves $(serves 2.0.0 "$((gport + 2))" 80)"
	stop_app
	before=$(ident)
	step "cycle $1: brew upgrade"
	cask 2.0.0
	c="$c; cask 2.0.0: outdated=$(tmo 120 brew outdated --cask 2>/dev/null | grep -c goofi) greedy-outdated=$(tmo 120 brew outdated --cask --greedy 2>/dev/null | grep -c goofi)"
	tmo 300 brew upgrade --cask >/dev/null 2>&1
	code=$?
	c="$c, brew upgrade exit=$code app-replaced=$([ "$(ident)" = "$before" ] && echo no || echo yes) current=$(cat "$root/current" 2>/dev/null) apps=$(apps) cask=$(caskver)"
	cask 3.0.0
	tmo 300 brew upgrade --cask >/dev/null 2>&1
	code=$?
	c="$c; cask 3.0.0: brew upgrade exit=$code app-replaced=$([ "$(ident)" = "$before" ] && echo no || echo yes)"
	tmo 300 brew upgrade --cask --greedy goofi >/dev/null 2>&1
	code=$?
	c="$c, --greedy exit=$code app-replaced=$([ "$(ident)" = "$before" ] && echo no || echo yes) apps=$(apps) cask=$(caskver) trees=$(ls "$root/versions" 2>/dev/null | tr '\n' ',') previous=$(cat "$root/previous" 2>/dev/null || echo none)"
	xattr -dr com.apple.quarantine "$app"
	start
	c="$c serves $(serves 3.0.0)"
	stop
	step "cycle $1: uninstall, zap"
	mkdir -p "$HOME/Library/Application Support/goofi" "$HOME/.goofi"
	echo runtime >"$HOME/Library/Application Support/goofi/marker"
	echo mine >"$HOME/.goofi/patch.gfi"
	tmo 120 brew uninstall --cask goofi >/dev/null 2>&1
	code=$?
	c="$c; uninstall exit=$code app=$([ -e "$app" ] && echo present || echo absent) cli-link=$([ -L "$(brew --prefix)/bin/goofi" ] && echo present || echo absent) runtime=$([ -e "$HOME/Library/Application Support/goofi" ] && echo kept || echo removed)"
	tmo 300 brew install --cask doors/probe/goofi >/dev/null 2>&1
	tmo 120 brew uninstall --cask --zap goofi >/dev/null 2>&1
	code=$?
	c="$c; reinstall and --zap exit=$code app=$([ -e "$app" ] && echo present || echo absent) runtime=$([ -e "$HOME/Library/Application Support/goofi" ] && echo kept || echo removed) ~/.goofi=$(cat "$HOME/.goofi/patch.gfi" 2>/dev/null)"
	rm -rf "$HOME/.goofi"
	echo "$c"
}
# Five runs; each line on stderr when it is known, then each distinct line with its count.
five() {
	local all="" one i
	say "---- $1 ----"
	for i in 1 2 3 4 5; do
		one=$("$2" "$i")
		printf '    [%s %s] %s\n' "$2" "$i" "$one" >&2
		all="$all$one"$'\n'
	done
	printf '%s' "$all" | sort | uniq -c | sed 's/^ */    x/'
}

say "==== the door: brew install --cask, start, update, brew upgrade, uninstall (5 cycles) ===="
five 'the cask with auto_updates true' cycle

no_auto() {
	local before c
	brew uninstall --cask --force goofi >/dev/null 2>&1
	publish v1.0.0
	cask 1.0.0 no
	brew install --cask doors/probe/goofi >/dev/null 2>&1
	xattr -dr com.apple.quarantine "$app"
	start
	publish v2.0.0
	c="apply=$(api POST /api/update/apply | field ok) serves $(serves 2.0.0)"
	stop
	before=$(ident)
	cask 2.0.0 no
	c="$c; outdated=$(brew outdated --cask 2>/dev/null | grep -c goofi)"
	brew upgrade --cask >/dev/null 2>&1
	c="$c; brew upgrade exit=$? app-replaced=$([ "$(ident)" = "$before" ] && echo no || echo yes) previous=$(cat "$root/previous" 2>/dev/null || echo gone) trees=$(ls "$root/versions" | tr '\n' ',')"
	brew uninstall --cask goofi >/dev/null 2>&1
	echo "BROKEN no auto_updates: $c"
}
five 'BROKEN: the same cask without auto_updates' no_auto

bad_sha() {
	brew uninstall --cask --force goofi >/dev/null 2>&1
	cask 1.0.0 yes "$(shasum -a 256 "$work/www/Goofi-2.0.0.dmg" | cut -d ' ' -f 1)"
	local out
	out=$(brew install --cask doors/probe/goofi 2>&1)
	echo "BROKEN sha256: exit=$? app=$([ -e "$app" ] && echo present || echo absent) says: $(printf '%s' "$out" | grep -m1 -i 'sha256\|mismatch' | cut -c1-100)"
}
five 'BROKEN: a cask with the sha256 of another file' bad_sha

say "==== a standard user (not in the admin group) ===="
sudo sysadminctl -addUser gu -password 'goofi-probe-1' >/dev/null 2>&1
say "user gu: $(id gu 2>&1); admin: $(dseditgroup -o checkmember -m gu admin 2>&1 | head -1)"
as_gu() { tmo 300 sudo -u gu -H env -i HOME=/Users/gu PATH=/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin HOMEBREW_NO_AUTO_UPDATE=1 sh -c "$1"; }
gu_brew() {
	local out
	out=$(as_gu "brew install --cask doors/probe/goofi --appdir=/Users/gu/Applications" 2>&1)
	echo "brew as gu: exit=$? says: $(printf '%s' "$out" | grep -m1 -i 'error\|permission\|not writable\|denied' | cut -c1-140)"
}
cask 1.0.0
five 'brew install --cask as the standard user' gu_brew
gu_dmg() {
	local c
	as_gu "rm -rf ~/Applications/Goofi.app; mkdir -p ~/Applications ~/dl && curl -fsSL $base/Goofi-1.0.0.dmg -o ~/dl/Goofi.dmg && hdiutil attach -quiet -nobrowse -mountpoint ~/dl/mnt ~/dl/Goofi.dmg && cp -R ~/dl/mnt/Goofi.app ~/Applications/ && hdiutil detach -quiet ~/dl/mnt" >"$work/log/gu.log" 2>&1
	c="disk image to ~/Applications as gu: exit=$?"
	c="$c launcher=$(as_gu '~/Applications/Goofi.app/Contents/MacOS/goofi --launcher-version' 2>&1 | tail -1) quarantine=$(xattr -p com.apple.quarantine /Users/gu/Applications/Goofi.app >/dev/null 2>&1 && echo set || echo absent)"
	as_gu "rm -rf ~/Applications/Goofi.app ~/dl"
	echo "$c"
}
five 'the disk image by hand, as the standard user' gu_dmg
sudo sysadminctl -deleteUser gu >/dev/null 2>&1

say "==== quarantine and Gatekeeper, on the downloaded disk image ===="
curl -fsSL "$base/Goofi-1.0.0.dmg" -o "$work/dl.dmg"
xattr -w com.apple.quarantine "0081;$(printf '%x' "$(date +%s)");Safari;" "$work/dl.dmg"
say "dmg with a quarantine attribute as a browser sets it: spctl --assess --type open --context context:primary-signature: $(tmo 60 spctl --assess --type open --context context:primary-signature -vv "$work/dl.dmg" 2>&1 | tr '\n' ' ')"
say "the app on it: spctl --assess --type execute: $(tmo 60 spctl --assess --type execute -vv "$work/app-1.0.0/Goofi.app" 2>&1 | tr '\n' ' ')"
say "codesign -dv: $(codesign -dv "$work/app-1.0.0/Goofi.app" 2>&1 | grep -E 'Signature|TeamIdentifier|flags' | tr '\n' ' ')"
brew untap doors/probe >/dev/null 2>&1
