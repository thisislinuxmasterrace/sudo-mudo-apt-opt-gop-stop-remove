#!/usr/bin/env bash
# run only in a disposable qemu guest with three blank virtio fixture disks attached.
# the first disk needs at least 768 mib and the other two need at least 1536 mib each.
set -euo pipefail

binary=$(realpath -- "${1:?pass the linux mudo unit test binary}")
test -x "$binary"
[[ $(systemd-detect-virt) =~ ^(kvm|qemu)$ ]]
[[ $EUID == 0 ]]

prefix=/dev/disk/by-id/virtio-topology-fixture-
for side in a b c; do
    disk=${prefix}$side
    test -b "$disk"
    [[ $(lsblk -dn -o SERIAL "$disk") == "topology-fixture-$side" ]]
    [[ $(lsblk -rn -o TYPE "$disk") == disk ]]
    test -z "$(lsblk -rn -o MOUNTPOINTS "$disk")"
    test -z "$(wipefs --no-act --noheadings "$disk")"
done

printf 'label: gpt\nsize=256MiB\nsize=384MiB\n' | sfdisk "${prefix}a"
for side in b c; do
    printf 'label: gpt\nsize=192MiB\nsize=384MiB\nsize=768MiB\n' | sfdisk "${prefix}$side"
done
udevadm settle

root=/mnt/topology
mkdir -p "$root"/{files,loop,lvm,md,btrfs,btrfs-alias}

cleanup() {
    if zpool list -H -o name mudo_topology >/dev/null 2>&1; then
        zpool export mudo_topology
    fi
    for volume in btrfs-alias btrfs md lvm loop; do
        if mountpoint -q "$root/$volume"; then
            umount "$root/$volume"
        fi
    done
    if [[ -n ${loop:-} ]]; then
        losetup -d "$loop"
    fi
    if mountpoint -q "$root/files"; then
        umount "$root/files"
    fi
}
trap cleanup EXIT

mkfs.ext4 -q "${prefix}a-part1"
mount "${prefix}a-part1" "$root/files"
truncate -s 96M "$root/files/loop image"
loop=$(losetup --find --show "$root/files/loop image")
mkfs.ext4 -q "$loop"
mount "$loop" "$root/loop"

# these bytes are specific to this test and the guest is destroyed after the run.
printf 'fixture key\n' | cryptsetup luksFormat --batch-mode --key-file - "${prefix}a-part2"
printf 'fixture key\n' | cryptsetup open --key-file - "${prefix}a-part2" topology-crypt
pvcreate /dev/mapper/topology-crypt
vgcreate mudo_topology /dev/mapper/topology-crypt
lvcreate --size 96M --name data mudo_topology
mkfs.ext4 -q /dev/mudo_topology/data
mount /dev/mudo_topology/data "$root/lvm"

mdadm --create /dev/md/mudo-topology --run --assume-clean --level=1 --raid-devices=2 \
    "${prefix}b-part1" "${prefix}c-part1"
udevadm settle
mkfs.ext4 -q /dev/md/mudo-topology
mount /dev/md/mudo-topology "$root/md"

mkfs.btrfs -f -d raid1 -m raid1 "${prefix}b-part2" "${prefix}c-part2"
mount "${prefix}b-part2" "$root/btrfs"
mount --bind "$root/btrfs" "$root/btrfs-alias"

zpool create -f -m "$root/zfs" mudo_topology mirror "${prefix}b-part3" "${prefix}c-part3"
zpool status -P mudo_topology
lsblk -o NAME,MAJ:MIN,TYPE,MOUNTPOINTS
"$binary" --ignored --exact device::linux::topology::tests::resolves_native_guest_stack
