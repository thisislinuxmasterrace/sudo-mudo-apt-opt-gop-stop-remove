#!/usr/bin/env bash
# builds the release binary for one target, as the release workflow does.
#
#   release-build.sh <target>
#
# rustc embeds the absolute paths of dependency sources (panic locations), and those live under
# CARGO_HOME, so the binary would change with the build user and machine. remapping that prefix to
# /cargo keeps it reproducible. the crate's own paths are already relative, and std comes with its
# paths remapped to /rustc/<commit>.
set -euo pipefail

target="${1:?usage: release-build.sh <target>}"

# either variable replaces every rustflags config, the remap and .cargo/config.toml alike.
if [[ -n "${RUSTFLAGS:-}${CARGO_ENCODED_RUSTFLAGS:-}" ]]; then
  echo "error: unset RUSTFLAGS and CARGO_ENCODED_RUSTFLAGS for a release build" >&2
  exit 2
fi

cargo_home="${CARGO_HOME:-$HOME/.cargo}"
if command -v cygpath >/dev/null; then
  # git bash on windows: rustc sees windows paths.
  cargo_home="$(cygpath -w "$cargo_home")"
fi

# target.'cfg(all())' adds to the per-target rustflags in .cargo/config.toml instead of replacing
# them; the toml literal string keeps windows backslashes as they are.
cargo build --release --locked --target "$target" \
  --config "target.'cfg(all())'.rustflags=['--remap-path-prefix=${cargo_home}=/cargo']"
