#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C

[[ $# == 2 ]]
binary=$(realpath -e -- "$1")
payload=$(realpath -e -- "$2")
disk=/dev/disk/by-id/virtio-mudo-fs-matrix

[[ $EUID == 0 && $(systemd-detect-virt) =~ ^(kvm|qemu)$ ]]
[[ $(findmnt -rn -o LABEL,FSTYPE --mountpoint "$payload") == 'MUDO_FS_MATRIX iso9660' ]]
payload_options=$(findmnt -n -o OPTIONS --mountpoint "$payload")
[[ ,$payload_options, == *,ro,* ]]
[[ $binary == "$payload/mudo" && -x $binary && -b $disk ]]
[[ $(lsblk -dn -o SERIAL "$disk") == mudo-fs-matrix ]]
disk_type=$(lsblk -rn -o TYPE "$disk")
mountpoints=$(lsblk -rn -o MOUNTPOINTS "$disk")
signatures=$(wipefs --no-act --noheadings "$disk")
[[ $disk_type == disk && -z $mountpoints && -z $signatures ]]

if ! command -v strace >/dev/null; then
    DEBIAN_FRONTEND=noninteractive apt-get install -y strace
fi

# shellcheck source=tests/fs-matrix/formats.sh
source "$payload/formats.sh"
scratch=$(mktemp -d /mnt/fs-perf-scratch.XXXXXXXXXX)
scratch_mounted=false
cleanup() {
    local status=$?
    matrix_cleanup || exit 1
    if "$scratch_mounted"; then
        umount -- "$scratch" || exit 1
    fi
    rmdir -- "$scratch" || exit 1
    exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

mkfs.ext4 -q "$disk"
mount -- "$disk" "$scratch"
scratch_mounted=true
[[ $(findmnt -n -o SOURCE --mountpoint "$scratch") == "$(realpath -e -- "$disk")" ]]
matrix_open ext4-ordered "$scratch/ext4-ordered"

mount_info=$(findmnt -rn -o SOURCE,FSTYPE,OPTIONS --mountpoint "$matrix_mount")
[[ $mount_info == "$matrix_loop ext4 "* && ,${mount_info##* }, == *,data=ordered,* ]]
target=$matrix_mount/target
mkdir -- "$target"
printf '%s\n' 'keep this file' >"$matrix_mount/sentinel"
printf '%s\n' 'retained fixture' >"$matrix_mount/fixture"
retained=$(sha256sum -- "$matrix_mount/sentinel" "$matrix_mount/fixture")
mudo=(sudo -n -- "$binary" apt opt gop stop remove -fq -n 1 --wipe-free "$target")

check_fixture() {
    local entries current
    [[ -f $matrix_image && -d $target && ! -L $target ]] || return 1
    [[ $(findmnt -n -o TARGET --target "$target") == "$matrix_mount" ]] || return 1
    entries=$(find "$target" -mindepth 1 -maxdepth 1 -printf x -quit) || return 1
    current=$(sha256sum -- "$matrix_mount/sentinel" "$matrix_mount/fixture") || return 1
    [[ -z $entries && $current == "$retained" ]]
}

TIMEFORMAT=%3R
check_fixture
for pass in 1 2 3; do
    { elapsed=$({ time "${mudo[@]}" >&3 2>&3; } 2>&1); } 3>&2
    printf 'fs-perf: untraced pass %d elapsed %s s\n' "$pass" "$elapsed"
    check_fixture
done

strace -f -c -o "$scratch/counts" "${mudo[@]}"
awk '{ print "fs-perf: strace counts " $0 }' "$scratch/counts"
check_fixture

strace -f -qq -yy -s 0 -o "$scratch/write-sync" \
    -e trace=write,writev,pwrite64,pwritev,pwritev2,fsync,fdatasync,sync,syncfs,sync_file_range \
    "${mudo[@]}"
awk -v target="$target/" '
    $2 ~ /^(write|writev|pwrite64|pwritev|pwritev2)\(/ && index($0, "<" target) { last_write = NR }
    $2 ~ /^(fsync|fdatasync|sync|syncfs|sync_file_range)\(/ { syncs[++count] = NR }
    END {
        if (!last_write) {
            print "fs-perf: no fill writes found in trace" > "/dev/stderr"
            exit 1
        }
        before = after = 0
        for (i = 1; i <= count; i++) {
            if (syncs[i] < last_write) before++
            else after++
        }
        printf "fs-perf: sync calls relative to final fill write attempt: %d before, %d after\n", before, after
    }
' "$scratch/write-sync"
check_fixture
