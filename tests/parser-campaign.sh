#!/usr/bin/env bash
# repeat a parser property with fresh inputs for a measured interval.
set -euo pipefail

binary=${1:?pass the mudo unit test binary}
property=${2:?pass one full test name}
duration=${3:-600}
[[ $duration =~ ^[1-9][0-9]*$ ]]
"$binary" --list --exact "$property" | grep -Fx "$property: test" >/dev/null

export PROPTEST_CASES=${PROPTEST_CASES:-4096}
start=$SECONDS
batches=0
while (( SECONDS - start < duration )); do
    if ! output=$("$binary" --exact "$property" --quiet 2>&1); then
        printf '%s\n' "$output" >&2
        exit 1
    fi
    batches=$((batches + 1))
done
printf '%s: %d seconds, %d batches of %s cases\n' \
    "$property" "$((SECONDS - start))" "$batches" "$PROPTEST_CASES"
