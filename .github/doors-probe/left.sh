#!/usr/bin/env bash
# Count the processes of the update prototype that a job left on its runner: there must be none.
set -u
if [ "${RUNNER_OS:-}" = Windows ]; then
	left=$(tasklist //FO CSV //NH | grep -i -E '^"(goofi|goofi-open|goofi-app|update-matrix)\.exe"' || true)
else
	left=$(ps -axo pid=,comm= | grep -E '(/| )(goofi|goofi-open|goofi-app|update-matrix)$' || true)
fi
count=$(printf '%s' "$left" | grep -c . || true)
echo "processes of the prototype left on the runner: $count"
[ "$count" = 0 ] || { printf '%s\n' "$left"; exit 1; }
