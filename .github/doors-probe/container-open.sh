#!/bin/sh
# Inside a container, as the user: `goofi open` where no xdg-open is on the PATH. goofi serves
# and says the URL. One line: the course.
base=$1
port=$2
dl=$3
$dl "$base/install.sh" | sh >"$HOME/install.log" 2>&1
c="install exit=$?, xdg-open: $(command -v xdg-open || echo absent)"
"$HOME/.local/bin/goofi" open --port "$port" >"$HOME/open.log" 2>&1 &
pid=$!
i=0
while [ $i -lt 90 ]; do
	grep -q 'in your browser' "$HOME/open.log" && curl -s -m 5 "http://127.0.0.1:$port/api/version" | grep -q '"version":"1.0.0"' && break
	sleep 1
	i=$((i + 1))
done
c="$c; serves $(curl -s -m 5 "http://127.0.0.1:$port/api/version" | grep -o '"version":"[^"]*"' | cut -d '"' -f 4)"
c="$c; says: $(grep 'in your browser' "$HOME/open.log" | head -1 | sed 's/^goofi[^:]*: //')"
c="$c; quit: $("$HOME/.local/bin/goofi" quit | grep -o '"ok":[a-z]*')"
wait "$pid" 2>/dev/null
c="$c, the launcher ended with $?"
$dl "$base/install.sh" | sh -s -- --uninstall >/dev/null 2>&1
c="$c; uninstall exit=$?"
rm -f "$HOME/install.log" "$HOME/open.log"
echo "$c"
