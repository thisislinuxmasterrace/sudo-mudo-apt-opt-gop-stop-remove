#!/usr/bin/env bash
# run all writes inside a disposable qemu guest on the dedicated scratch disk.
set -euo pipefail
export LC_ALL=C

binary=$(realpath -- "${1:?pass the mudo binary}")
payload=$(realpath -- "${2:?pass the mounted fixture payload}")
scratch=/mnt/fs-matrix-scratch
disk=/dev/disk/by-id/virtio-mudo-fs-matrix
cases=(file/payload tree/nested/payload verify/payload wipe-free/payload)
rows=(ext4-ordered ext4-journal xfs btrfs btrfs-snapshot f2fs zfs vfat exfat ntfs3 overlayfs)

[[ $EUID == 0 && $(systemd-detect-virt) =~ ^(kvm|qemu)$ ]]
[[ $(findmnt -rn -o LABEL,FSTYPE --mountpoint "$payload") == 'MUDO_FS_MATRIX iso9660' ]]
payload_options=$(findmnt -n -o OPTIONS --mountpoint "$payload")
[[ ,$payload_options, == *,ro,* ]]
[[ $binary == "$payload/mudo" && -x $binary && -b $disk ]]
[[ $(lsblk -dn -o SERIAL "$disk") == mudo-fs-matrix ]]
mudo=(sudo -n -- "$binary" apt opt gop stop remove)

seed_case() {
    local label=$1 path=$2
    mkdir -p -- "${path%/*}"
    python3 "$payload/marker.py" write "$label" "$path"
}

if [[ $# == 3 ]]; then
    name=$3
    [[ " ${rows[*]} " == *" $name "* ]]
    [[ $(findmnt -n -o SOURCE --mountpoint "$scratch") == "$(readlink -f "$disk")" ]]
    # shellcheck source=tests/fs-matrix/formats.sh
    source "$payload/formats.sh"
    row_root=$(mktemp -d "$scratch/$name.XXXXXX")
    cleanup_row() {
        if matrix_cleanup; then
            rm -r -- "$row_root"
        else
            return 1
        fi
    }
    trap cleanup_row EXIT
    matrix_open "$name" "$row_root"
    retained_dir=
    case $name in
        overlayfs)
            for item in "${cases[@]}"; do
                seed_case "$name:${item%%/*}" "$matrix_seed/case-$item"
            done
            matrix_activate_overlay
            retained_dir=$matrix_seed
            ;;
        btrfs-snapshot) retained_dir=$matrix_snapshot_path ;;
    esac
    [[ $(findmnt -n -o FSTYPE --target "$matrix_mount") == "$matrix_fstype" ]]
    if [[ $name == ext4-* ]]; then
        options=$(findmnt -n -o OPTIONS --target "$matrix_mount")
        printf 'fs-matrix: mount %s %s\n' "$name" "$options"
        [[ ",$options," == *",data=${name#ext4-},"* ]]
    fi
    printf '%s\n' 'keep this file' >"$matrix_mount/sentinel"
    printf 'fs-matrix: filesystem %s %s %s\n' "$name" "$matrix_fstype" "$matrix_version"
    failed=0
    for item in "${cases[@]}"; do
        scenario=${item%%/*}
        label=$name:$scenario
        target=$matrix_mount/case-$scenario
        file=$matrix_mount/case-$item
        if [[ $name != overlayfs ]]; then
            seed_case "$label" "$file"
        fi
        if [[ -n $retained_dir ]]; then
            original=$(sha256sum -- "$file")
        fi
        matrix_snapshot
        matrix_sync
        live=$(python3 "$payload/marker.py" count "$label" "$matrix_image")
        if (( live == 0 )); then
            printf 'fs-matrix: no live marker visible for %s\n' "$label" >&2
            exit 1
        fi
        before=$live
        args=(-fq)
        gone=$file
        case $scenario in
            file) args+=("$gone") ;;
            tree) args+=(-r "$target"); gone=$target ;;
            verify) args+=(--read-back "$gone") ;;
            wipe-free)
                rm -- "$gone"
                matrix_sync
                before=$(python3 "$payload/marker.py" count "$label" "$matrix_image")
                # the mode word comes first after the five words.
                args=(free-space "${args[@]}" "$target")
                ;;
        esac
        code=0
        if [[ $(findmnt -n -o FSTYPE --target "$target") != "$matrix_fstype" ]]; then
            printf 'fs-matrix: incorrect filesystem for %s\n' "$label" >&2
            exit 1
        fi
        output=$(timeout --kill-after=10s 120 "${mudo[@]}" "${args[@]}" 2>&1) || code=$?
        matrix_sync
        after=$(python3 "$payload/marker.py" count "$label" "$matrix_image")
        printf 'fs-matrix: result %s %s %d %d %d %d\n' "$name" "$scenario" "$code" "$live" "$before" "$after"
        if [[ $name == overlayfs && $scenario == tree ]]; then
            # with redirects disabled, renaming a lower directory returns exdev; the emptied
            # directories are removed by name instead, and the lower layer keeps its tree.
            if [[ $code != 0 || $output == *'cross-device link'* || -e $target || -L $target
                || ! -d $retained_dir/case-tree/nested || ! -f $retained_dir/case-$item ]]; then
                printf 'fs-matrix: unexpected overlay tree result\n%s\n' "$output" >&2
                failed=1
            fi
        elif [[ $code != 0 ]]; then
            printf '%s\n' "$output" >&2
            failed=1
        elif [[ -e $gone || -L $gone ]]; then
            printf 'fs-matrix: erased path still exists for %s\n' "$label" >&2
            failed=1
        fi
        if [[ $(cat "$matrix_mount/sentinel") != 'keep this file' ]]; then
            printf 'fs-matrix: sentinel changed for %s\n' "$label" >&2
            exit 1
        fi
        if [[ -n $retained_dir ]]; then
            retained=$(sha256sum -- "$retained_dir/case-$item")
            if [[ ${original%% *} != "${retained%% *}" ]]; then
                printf 'fs-matrix: retained content changed for %s\n' "$label" >&2
                exit 1
            fi
        fi
    done
    cleanup_row
    trap - EXIT
    exit "$failed"
fi

[[ $# == 2 ]]
[[ $(lsblk -rn -o TYPE "$disk") == disk ]]
mountpoints=$(lsblk -rn -o MOUNTPOINTS "$disk")
signatures=$(wipefs --no-act --noheadings "$disk")
[[ -z $mountpoints && -z $signatures ]]
mkdir "$scratch"
mkfs.ext4 -q "$disk"
mount "$disk" "$scratch"
trap 'umount "$scratch"' EXIT
printf 'fs-matrix: kernel %s\n' "$(uname -r)"
failed=0
for name in "${rows[@]}"; do
    if ! bash "$0" "$binary" "$payload" "$name"; then
        printf 'fs-matrix: fixture failed %s\n' "$name" >&2
        failed=1
    fi
done

memory=$scratch/memory
mkdir "$memory"
mount -t tmpfs -o size=16m tmpfs "$memory"
mkdir "$memory/target"
code=0
output=$(timeout --kill-after=10s 30 "${mudo[@]}" free-space -f "$memory/target" 2>&1) || code=$?
umount "$memory"
printf 'fs-matrix: result tmpfs refusal %d - - -\n' "$code"
[[ $code == 1 && $output == *'is on tmpfs'* ]]
[[ $failed == 0 ]]
