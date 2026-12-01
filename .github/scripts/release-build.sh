#!/usr/bin/env bash
# builds the release binary for one target, as the release workflow does.
#
#   release-build.sh <target>
#
# rustc embeds absolute source paths (panic locations), so the binary would change with the build
# user and machine. dependency sources live under CARGO_HOME: they become /cargo. std comes with
# its paths remapped to /rustc/<commit>, but with the rust-src component installed rustc points
# them at the local copy in the sysroot; mapping that back gives the same binary with or without
# rust-src. the crate's own paths are already relative.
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
sysroot="$(rustc --print sysroot)"
commit="$(rustc -vV | sed -n 's/^commit-hash: //p')"
if [[ -z "$sysroot" || -z "$commit" ]]; then
  echo "error: rustc reports no sysroot or commit hash" >&2
  exit 1
fi
rust_src="$sysroot/lib/rustlib/src/rust"
if [[ "$sysroot" == *\\* ]]; then rust_src="$sysroot\\lib\\rustlib\\src\\rust"; fi

# target.'cfg(all())' adds to the per-target rustflags in .cargo/config.toml instead of replacing
# them; toml literal strings keep windows backslashes as they are.
cargo build --release --locked --target "$target" \
  --config "target.'cfg(all())'.rustflags=['--remap-path-prefix=${cargo_home}=/cargo', '--remap-path-prefix=${rust_src}=/rustc/${commit}']"
