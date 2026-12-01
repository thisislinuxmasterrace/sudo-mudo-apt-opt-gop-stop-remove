#!/usr/bin/env bash
# builds the release binaries twice from two clean copies of HEAD and compares their sha256.
#
#   tests/repro/run.sh [target...]   (default: x86_64-unknown-linux-gnu x86_64-unknown-linux-musl)
#
# both builds go through .github/scripts/release-build.sh, as the release workflow does. the copies
# sit in different directories with separate target dirs, and the second build uses a fresh
# CARGO_HOME (fetched from crates.io), so the checkout, target and registry paths all differ.
# MUDO_REPRO_DIR (default /var/tmp) holds the copies; they are removed on exit.
set -euo pipefail

targets=("$@")
if (( ${#targets[@]} == 0 )); then
    targets=(x86_64-unknown-linux-gnu x86_64-unknown-linux-musl)
fi

repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
work=$(mktemp -d "${MUDO_REPRO_DIR:-/var/tmp}/mudo-repro.XXXXXXXXXX")
trap 'rm -rf -- "$work"' EXIT

git -C "$repo" archive -o "$work/tree.tar" HEAD
for copy in a b; do
    mkdir -p "$work/$copy/src"
    tar -xf "$work/tree.tar" -C "$work/$copy/src"
done

build() {
    local copy=$1 target
    for target in "${targets[@]}"; do
        (cd "$work/$copy/src" && CARGO_TARGET_DIR="$work/$copy/target" \
            .github/scripts/release-build.sh "$target")
    done
}

build a
(
    export CARGO_HOME="$work/b/cargo-home"
    mkdir "$CARGO_HOME"
    (cd "$work/b/src" && cargo fetch --locked)
    build b
)

status=0
for target in "${targets[@]}"; do
    a=$(sha256sum "$work/a/target/$target/release/mudo" | cut -d' ' -f1)
    b=$(sha256sum "$work/b/target/$target/release/mudo" | cut -d' ' -f1)
    size=$(stat -c %s "$work/a/target/$target/release/mudo")
    if [[ $a == "$b" ]]; then
        echo "same      $target $a $size bytes"
    else
        echo "DIFFERENT $target $a $b"
        status=1
    fi
done
exit "$status"
