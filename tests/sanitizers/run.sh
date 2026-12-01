#!/usr/bin/env bash
# the nightly sanitizer campaign on linux: miri, addresssanitizer, threadsanitizer and randomized layouts.
#
#   tests/sanitizers/run.sh [miri|asan|tsan|layout]...   (default: all four)
#
# - miri: the unit tests that miri can interpret, through `cargo miri nextest run`; the `default-miri`
#   profile in .config/nextest.toml selects them and says why the others are left out. proptest runs
#   PROPTEST_CASES (default 4) cases per property.
# - asan, tsan: every unit and integration test, with the standard library rebuilt under the sanitizer
#   (-Zbuild-std). the binary that the integration tests start through sudo is instrumented too.
# - layout: every test with -Zrandomize-layout, once per seed in MUDO_LAYOUT_SEEDS (default "1 2").
#
# needs the nightly toolchain (MUDO_NIGHTLY, default nightly) with the miri and rust-src components,
# cargo-nextest for miri, and passwordless sudo: the tests run as root, as in ci, so use a throwaway vm.
# builds go to MUDO_SANITIZER_TARGET_DIR (default target/sanitizers). the exit code is 0 when every
# selected mode passed; a failed mode does not stop the next one.
set -uo pipefail

cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." || exit 1
toolchain=${MUDO_NIGHTLY:-nightly}
host=$(rustc +"$toolchain" -vV | sed -n 's/^host: //p')
target_dir=${MUDO_SANITIZER_TARGET_DIR:-target/sanitizers}
runner="target.$host.runner=['sudo','-n','TMPDIR=/var/tmp','CI=1']"

# --target keeps the flags off build scripts and proc macros, which run on the host.
suite() {
    local dir=$1 flags=$2
    RUSTFLAGS=$flags RUSTDOCFLAGS=$flags CARGO_TARGET_DIR="$target_dir/$dir" \
        cargo +"$toolchain" --config "$runner" test -Zbuild-std --target "$host" \
        --all-targets --locked --no-fail-fast
}

miri() {
    PROPTEST_CASES=${PROPTEST_CASES:-4} MIRIFLAGS="-Zmiri-disable-isolation ${MIRIFLAGS:-}" \
        CARGO_TARGET_DIR="$target_dir/miri" cargo +"$toolchain" miri nextest run --bin mudo --locked
}

modes=("$@")
if (( ${#modes[@]} == 0 )); then
    modes=(miri asan tsan layout)
fi

failed=()
for mode in "${modes[@]}"; do
    echo "== $mode"
    case $mode in
        miri) miri || failed+=(miri) ;;
        asan) suite asan "-Zsanitizer=address" || failed+=(asan) ;;
        tsan) suite tsan "-Zsanitizer=thread" || failed+=(tsan) ;;
        layout)
            for seed in ${MUDO_LAYOUT_SEEDS:-1 2}; do
                suite layout "-Zrandomize-layout -Zlayout-seed=$seed" || failed+=("layout seed $seed")
            done
            ;;
        *)
            echo "unknown mode: $mode (miri, asan, tsan or layout)" >&2
            exit 2
            ;;
    esac
done

if (( ${#failed[@]} > 0 )); then
    printf 'failed: %s\n' "${failed[@]}" >&2
    exit 1
fi
echo "all passed: ${modes[*]}"
