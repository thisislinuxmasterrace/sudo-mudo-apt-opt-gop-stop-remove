#!/usr/bin/env bash
set -euo pipefail

if (( $# > 1 )) || { (( $# == 1 )) && [[ $1 != performance && $1 != interrupts ]]; }; then
    echo 'usage: run.sh [performance|interrupts]' >&2
    exit 2
fi

matrix_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
cd -- "$matrix_dir/../.."

if [[ ! -c /dev/kvm ]]; then
    echo 'fs-matrix: /dev/kvm is required' >&2
    exit 1
fi

target=x86_64-unknown-linux-musl
CARGO_TARGET_DIR="$PWD/target" cargo build --release --locked --target "$target" --bin mudo

fixture=$(mktemp -d /var/tmp/mudo-fs-matrix.XXXXXXXXXX)
image="mudo-fs-matrix:${fixture##*.}"
image_built=false

cleanup() {
    local status=$?
    if [[ -s "$fixture/container.id" ]]; then
        docker container rm -f "$(<"$fixture/container.id")" >/dev/null 2>&1 || true
    fi
    if "$image_built"; then
        docker image rm "$image" >/dev/null || status=1
    fi
    rm -rf -- "$fixture" || status=1
    return "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

base=noble-server-cloudimg-amd64.img
source=https://cloud-images.ubuntu.com/noble/current
mkdir -- "$fixture/payload"
cp -- "target/$target/release/mudo" "$matrix_dir/"{guest.sh,formats.sh,marker.py} "$fixture/payload/"
case ${1:-} in
    performance) cp -- tests/performance/free-space.sh "$fixture/payload/guest.sh" ;;
    interrupts)
        iterations=${MUDO_INTERRUPT_ITERATIONS:-2100}
        seed=${MUDO_INTERRUPT_SEED:-9357}
        [[ $iterations =~ ^[1-9][0-9]{0,3}$ && $seed =~ ^[0-9]{1,10}$ ]]
        test_bin=$(cargo test --locked --target "$target" --bin mudo --no-run --message-format=json |
            jq -er 'select(.reason == "compiler-artifact" and .target.name == "mudo" and
                .profile.test and .executable != null) | .executable')
        cp -- "$test_bin" "$fixture/payload/interrupt-unit"
        cp -- tests/interrupts/linux.py "$fixture/payload/"
        cp -- tests/interrupts/guest.sh "$fixture/payload/guest.sh"
        cp -- tests/interrupts/user-data "$fixture/user-data"
        printf '%s %s\n' "$iterations" "$seed" >"$fixture/payload/interrupt-campaign"
        ;;
esac
cp -- "$matrix_dir/"{host-run.sh,meta-data} "$fixture/"
if [[ ! -f "$fixture/user-data" ]]; then
    cp -- "$matrix_dir/user-data" "$fixture/"
fi
cd -- "$fixture"

curl --fail --silent --show-error --location --proto '=https' --output SHA256SUMS "$source/SHA256SUMS"
curl --fail --silent --show-error --location --proto '=https' --output "$base" "$source/$base"
awk -v name="$base" '
    $2 == name || $2 == "*" name { print $1 "  " name; matches++ }
    END { if (matches != 1) exit 1 }
' SHA256SUMS > base.sha256
sha256sum --check --strict base.sha256

docker build --tag "$image" - < "$matrix_dir/Dockerfile"
image_built=true
docker run --rm --cidfile "$fixture/container.id" --network bridge \
    --device /dev/kvm --user "$(id -u):$(id -g)" --group-add "$(stat -c %g /dev/kvm)" \
    --mount "type=bind,source=$fixture,target=/fixtures" "$image"
