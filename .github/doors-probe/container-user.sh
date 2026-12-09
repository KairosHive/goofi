#!/bin/sh
# Inside a container, as the user: the install line, a start, an update through the button's
# HTTP call, a step back by the op, an uninstall. One line: the course.
base=$1
port=$2
dl=$3
$dl "$base/install.sh" | sh >"$HOME/install.log" 2>&1
code=$?
c="install exit=$code"
if [ "$code" != 0 ]; then
	c="$c says: $(tail -1 "$HOME/install.log")"
	if [ -e "/lib/ld-musl-$(uname -m).so.1" ]; then
		mkdir -p "$HOME/x" && $dl "$base/goofi-launcher-linux-x86_64.tar.gz" | tar -xz -C "$HOME/x"
		"$HOME/x/goofi" --launcher-version >"$HOME/x.log" 2>&1
		c="$c; the glibc launcher run directly: exit=$? $(head -c 120 "$HOME/x.log" | tr '\n' ' ')"
		rm -rf "$HOME/x"
	fi
	echo "$c"
	exit 0
fi
version() { curl -s -m 5 "http://127.0.0.1:$port/api/version" | grep -o '"version":"[^"]*"' | cut -d '"' -f 4; }
wait_for() {
	i=0
	while [ $i -lt 90 ]; do
		[ "$(version)" = "$1" ] && [ "$(cat "$HOME/.local/lib/goofi/current" 2>/dev/null)" = "$1" ] && [ ! -e "$HOME/.local/lib/goofi/next.json" ] && { echo "$1"; return; }
		sleep 1
		i=$((i + 1))
	done
	echo "none($(version))"
}
GOOFI_UPDATE_URL="$base/dist2/manifest.json" "$HOME/.local/bin/goofi" --port "$port" >"$HOME/goofi.log" 2>&1 &
pid=$!
c="$c; serves $(wait_for 1.0.0)"
c="$c; apply $(curl -s -m 60 -X POST "http://127.0.0.1:$port/api/update/apply" | grep -o '"ok":[a-z]*')"
c="$c, serves $(wait_for 2.0.0)"
c="$c; rollback $(curl -s -m 60 -X POST "http://127.0.0.1:$port/api/update/rollback" | grep -o '"ok":[a-z]*'), serves $(wait_for 1.0.0) previous=$(cat "$HOME/.local/lib/goofi/previous" 2>/dev/null)"
kill "$pid"
wait "$pid" 2>/dev/null
$dl "$base/install.sh" | sh -s -- --uninstall >"$HOME/uninstall.log" 2>&1
c="$c; uninstall exit=$? root=$([ -e "$HOME/.local/lib/goofi" ] && echo present || echo absent) link=$([ -L "$HOME/.local/bin/goofi" ] && echo present || echo absent)"
rm -f "$HOME/install.log" "$HOME/uninstall.log" "$HOME/goofi.log"
echo "$c"
