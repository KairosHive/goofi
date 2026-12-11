#!/usr/bin/env bash
# Task 6: goofi's Python tier with a uv of another version. goofi runs two uv commands whose
# answers it reads: `uv sync --locked` on a plugin's uv.lock (goofi-bridge plugins.rs), and the
# listing of `uv pip install --dry-run` (goofi-init python.rs, the lines that start with " + ").
# A lock and a venv made by the pinned uv; then each uv minor line runs both, five rounds each.
#
#   bash pytier.sh <work> <pinned uv>
set -u
work=$1 pinned=$2
rm -rf "$work"
mkdir -p "$work/proj"
export UV_CACHE_DIR=$work/cache UV_PYTHON_INSTALL_DIR=$work/python UV_NO_CONFIG=1 UV_NO_PROGRESS=1 NO_COLOR=1
cd "$work/proj" || exit 1
cat >pyproject.toml <<'EOF'
[project]
name = "plugin-probe"
version = "0.1.0"
requires-python = ">=3.11"
dependencies = ["iniconfig==2.0.0"]
EOF
"$pinned" lock -q --python 3.12 || exit 1
echo "the lock of the pinned uv ($("$pinned" --version)): $(head -3 uv.lock | tr '\n' ' ')"
"$pinned" venv -q --python 3.12 "$work/venv" || exit 1
py=$work/venv/bin/python
echo "what goofi parses, from the pinned uv: $("$pinned" pip install --dry-run --python "$py" iniconfig==2.0.0 2>&1 | grep '^ + ')"
for spec in '>=0.4,<0.5' '>=0.5,<0.6' '>=0.6,<0.7' '>=0.7,<0.8' '>=0.8,<0.9' '>=0.9,<0.10' '>=0.10,<0.11' '>=0.11,<0.12' '>=0.11.32,<0.11.33' '>=0'; do
	"$pinned" tool run -q --from "uv$spec" uv --version >"$work/version" 2>&1 || { echo "uv$spec: $(tail -1 "$work/version")"; continue; }
	version=$(cut -d ' ' -f 2 "$work/version")
	for _ in 1 2 3 4 5; do
		rm -rf "$work/env"
		sync=$(UV_PROJECT_ENVIRONMENT=$work/env "$pinned" tool run -q --from "uv==$version" uv sync --locked --no-install-project --python 3.12 2>&1)
		c1=$?
		dry=$("$pinned" tool run -q --from "uv==$version" uv pip install --dry-run --python "$py" iniconfig==2.0.0 2>&1)
		c2=$?
		echo "sync --locked exit=$c1 ($(printf '%s' "$sync" | grep -v '^ *$' | tail -1 | cut -c1-140)); dry-run exit=$c2, lines with ' + ': $(printf '%s\n' "$dry" | grep -c '^ + ') ($(printf '%s\n' "$dry" | grep '^ + ' | head -1))"
	done | sort | uniq -c | sed "s|^ *|    uv $version: x|"
done
echo "the lock after every run, unchanged: $(head -3 uv.lock | tr '\n' ' ')"
