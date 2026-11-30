#!/usr/bin/env bash
# shellcheck disable=SC2034 # the caller reads the matrix result variables.

matrix_open() {
    local name=$1 row_root=$2 size=${3:-640M} base device expected options=defaults version
    case "$name" in
        ext4-ordered|overlayfs) expected=ext4; options=data=ordered ;;
        ext4-journal) expected=ext4; options=data=journal ;;
        btrfs-snapshot) expected=btrfs ;;
        xfs|btrfs|f2fs|zfs|vfat|exfat|ntfs3) expected=$name ;;
        *) printf 'unknown filesystem matrix row: %s\n' "$name" >&2; return 1 ;;
    esac

    if [[ -n ${matrix_loop:-}${matrix_base_mounted:-}${matrix_overlay_mounted:-}${matrix_pool:-} ]]; then
        printf 'clean up the active filesystem matrix row first\n' >&2
        return 1
    fi

    mkdir -p -- "$row_root" || return
    row_root=$(realpath -e -- "$row_root") || return
    matrix_image=$row_root/image
    matrix_mount=$row_root/mount
    matrix_seed=$matrix_mount
    matrix_fstype=
    matrix_version=
    matrix_snapshot_path=
    base=$matrix_mount

    if [[ $name == overlayfs ]]; then
        case "$row_root" in
            *,*|*:*|*\\*) printf 'unsupported overlayfs scratch path: %s\n' "$row_root" >&2; return 1 ;;
        esac
        base=$row_root/backing
        matrix_seed=$base/lower
        mkdir -- "$base" || return
    fi
    mkdir -- "$matrix_mount" || return
    (set -o noclobber; : > "$matrix_image") || return
    truncate -s "$size" -- "$matrix_image" || return

    if [[ $name == zfs ]]; then
        version=$(zfs version) || return
        zpool create -o cachefile=none -m legacy -O compression=off mudo_matrix "$matrix_image" || return
        matrix_pool=mudo_matrix
        device=$matrix_pool
    else
        matrix_loop=$(losetup --find --show -- "$matrix_image") || return
        device=$matrix_loop
        case "$expected" in
            ext4)
                version=$(mke2fs -V 2>&1) || return
                mkfs.ext4 "$device" || return
                ;;
            xfs)
                version=$(mkfs.xfs -V) || return
                mkfs.xfs "$device" || return
                ;;
            btrfs)
                version=$(mkfs.btrfs --version) || return
                mkfs.btrfs "$device" || return
                ;;
            f2fs)
                version=$(mkfs.f2fs -V) || return
                mkfs.f2fs "$device" || return
                ;;
            vfat)
                version=$(mkfs.fat "$device") || return
                printf '%s\n' "$version"
                ;;
            exfat)
                version=$(dpkg-query -W -f='exfatprogs ${Version}' exfatprogs) || return
                mkfs.exfat "$device" || return
                ;;
            ntfs3)
                version=$(dpkg-query -W -f='ntfs-3g ${Version}' ntfs-3g) || return
                mkfs.ntfs -F -Q "$device" || return
                ;;
        esac
    fi

    mount -t "$expected" -o "$options" -- "$device" "$base" || return
    matrix_base_mounted=$base
    case "$name" in
        overlayfs)
            mkdir -- "$matrix_seed" "$base/upper" "$base/work" || return
            matrix_fstype=overlay
            matrix_version="overlayfs $(uname -r) redirect_dir=off, ${version%%$'\n'*}"
            return
            ;;
        btrfs-snapshot)
            matrix_mount=$base/live
            matrix_seed=$matrix_mount
            btrfs subvolume create "$matrix_mount" || return
            matrix_snapshot_path=$base/snapshot
            ;;
    esac

    matrix_fstype=$(findmnt -n -o FSTYPE --target "$matrix_mount") || return
    if [[ $matrix_fstype != "$expected" ]]; then
        printf 'filesystem at %s is %s, expected %s\n' "$matrix_mount" "$matrix_fstype" "$expected" >&2
        return 1
    fi
    matrix_version=${version%%$'\n'*}
}

matrix_activate_overlay() {
    local options="lowerdir=$matrix_seed,upperdir=$matrix_base_mounted/upper,workdir=$matrix_base_mounted/work,redirect_dir=off"
    mount -t overlay -o "$options" -- overlay "$matrix_mount" || return
    matrix_overlay_mounted=$matrix_mount
}

matrix_sync() {
    sync || return
    if [[ -n ${matrix_pool:-} ]]; then
        zpool sync "$matrix_pool" || return
    fi
}

matrix_snapshot() {
    [[ -n ${matrix_snapshot_path:-} ]] || return 0
    if [[ -e $matrix_snapshot_path ]]; then
        btrfs subvolume delete "$matrix_snapshot_path" || return
    fi
    btrfs subvolume snapshot -r "$matrix_mount" "$matrix_snapshot_path"
}

matrix_cleanup() {
    local associated
    if [[ -n ${matrix_overlay_mounted:-} ]]; then
        umount -- "$matrix_overlay_mounted" || return
        matrix_overlay_mounted=
    fi
    if [[ -n ${matrix_base_mounted:-} ]]; then
        umount -- "$matrix_base_mounted" || return
        matrix_base_mounted=
        matrix_snapshot_path=
    fi
    if [[ -n ${matrix_pool:-} ]]; then
        zpool destroy "$matrix_pool" || return
        matrix_pool=
    fi
    if [[ -n ${matrix_loop:-} ]]; then
        associated=$(losetup --list --noheadings --raw --output NAME --associated "$matrix_image") || return
        if [[ $associated != "$matrix_loop" ]]; then
            printf 'loop %s is no longer the sole mapping for %s\n' "$matrix_loop" "$matrix_image" >&2
            return 1
        fi
        losetup --detach "$matrix_loop" || return
        matrix_loop=
    fi
}
