#!/usr/bin/env bash
# r16/I: the situation binary of ci.yml five times, each run's result line and its failed tests.
set -uo pipefail
for run in 1 2 3 4 5; do
    cargo test --workspace --no-fail-fast --test all -- --test-threads=4 > "all-$run.log" 2>&1
    echo "run $run: $(grep -E '^test result' "all-$run.log")"
    grep -E '^test .* FAILED$' "all-$run.log" | sed "s/^/run $run: /"
done
exit 0
