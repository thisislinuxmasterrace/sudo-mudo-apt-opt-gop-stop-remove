#!/usr/bin/env bash
set -euo pipefail

if (( $# > 1 )) || { (( $# == 1 )) && [[ $1 != performance ]]; }; then
    echo 'usage: run.sh [performance]' >&2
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
if [[ ${1:-} == performance ]]; then
    cp -- tests/performance/free-space.sh "$fixture/payload/guest.sh"
fi
cp -- "$matrix_dir/"{host-run.sh,user-data,meta-data} "$fixture/"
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
