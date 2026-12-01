#!/usr/bin/env bash
# writes a cyclonedx sbom (json) of the dependency graph for each release target.
#
#   sbom.sh [OUT_DIR]
#
# needs cargo-cyclonedx (`cargo install --locked cargo-cyclonedx`). writes
# <name>_<target>.cdx.json into OUT_DIR (default: ./sbom-out). the timestamp is the commit time
# unless SOURCE_DATE_EPOCH is set, so the same commit gives the same files.
set -euo pipefail

out="${1:-sbom-out}"
name="sudo-mudo-apt-opt-gop-stop-remove"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
targets=(
  aarch64-apple-darwin x86_64-apple-darwin
  aarch64-unknown-linux-gnu x86_64-unknown-linux-gnu
  aarch64-unknown-linux-musl x86_64-unknown-linux-musl
  x86_64-pc-windows-msvc
)

if ! cargo cyclonedx --version >/dev/null 2>&1; then
  echo "error: cargo-cyclonedx is not installed" >&2
  exit 1
fi

if [[ -z "${SOURCE_DATE_EPOCH:-}" ]]; then
  SOURCE_DATE_EPOCH="$(git -C "$root" log -1 --format=%ct)"
  export SOURCE_DATE_EPOCH
fi

mkdir -p "$out"
for target in "${targets[@]}"; do
  # cargo-cyclonedx writes next to Cargo.toml; move each file out at once.
  cargo cyclonedx --manifest-path "$root/Cargo.toml" --format json --spec-version 1.5 \
    --target "$target" --target-in-filename -q
  mv "$root/${name}_${target}.cdx.json" "$out/"
done
ls -l "$out"
