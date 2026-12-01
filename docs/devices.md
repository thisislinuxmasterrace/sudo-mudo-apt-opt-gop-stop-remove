# devices

overwrite a whole disk or partition. this mode is experimental. linux only: on macos and windows a device path is refused with exit code 1. this code has not been tested on real disks, usb drives or partitions (see [guarantees and limits](guarantees-and-limits.md#what-is-not-verified)).

```sh
sudo mudo apt opt gop stop remove --dry-run /dev/sdb   # facts and refusals, writes nothing
sudo mudo apt opt gop stop remove -n -v /dev/sdb       # advice too; existing refusals still apply
sudo mudo apt opt gop stop remove /dev/sdb             # asks you to type /dev/sdb
```

## targets

name a block device such as `/dev/sdb` or `/dev/sdb1`. symlinks are refused except `/dev/disk/` links resolving to a block device; `.` and `..` under `/dev/disk/` are refused, and so is a `/dev/disk/` link that cannot be resolved. character devices, mixing devices with files, `-r`, and overlapping targets are refused with code 1. two partitions of one disk are allowed. checks use the device number and kernel name from sysfs.

## refusals

before anything is written, with exit code 1, the tool refuses a device that:

- is mounted, or has a partition that is. a partition also checks the mounts, swap and holders of its whole disk.
- is used as swap.
- has holders (sysfs `holders`: device-mapper, md or lvm on top of it).
- is not a known hard disk: ssds and devices whose type is unknown are refused (sysfs `queue/rotational`). usb, removable and virtual disks count as unknown even when they report rotational.
- has zero size (no medium).
- is virtual: device-mapper, md or loop (`/sys/devices/virtual/`).
- is checked while a btrfs, zfs or bcachefs filesystem is mounted anywhere on the system: these can span several devices and the mount table shows only one of them, so any such mount refuses the device.

if sysfs (`queue/rotational`, `holders`, `size`, `dev`), `/proc/swaps` or the mount table cannot be read, or a `holders` or `slaves` entry is missing, the device is refused (fail closed).

after checks, the device is opened with `O_EXCL`; a busy device is refused with code 1. `--dry-run` does not open it and can pass when a real run would be refused.

`--i-know-what-i-am-doing` lifts the mounted, swap, holders, not-a-hard-disk and btrfs/zfs/bcachefs refusals, with a warning for each, and opens the device without `O_EXCL`. it never lifts the virtual-device refusal, the zero size or the confirmation.

## confirmation

type the exact device path as named. `-y` cannot skip this question. stdin or stderr that is not a terminal stops the run with code 2, a wrong path (`the device path did not match; nothing was erased`) with code 3, both before writing. `-n` needs no terminal.

## how it writes

- writes go through `O_DIRECT`, from an aligned buffer, in 1 MiB chunks: one pass of random data, as for files, then `fdatasync`.
- after confirmation the device node is checked through a handle that does not open the device, then opened through that handle; a replaced node is refused. the facts are compared again, including the disk sequence number and partition offsets.
- right before the pass the tool checks again that the open descriptor still points at the same device (`rdev`), and that the sysfs state and the size are unchanged. a change or check failure stops the erase.
- an interrupt leaves the device partly erased. nothing can restore it.

## flags

| flag | with a device |
| --- | --- |
| `-v` | also prints the overwrite, firmware erase and luks advice, before the typed confirmation or with `-n`. commands are printed, never executed; support is not assumed. `--explain` was removed in 0.4: see [removed options](reference.md#removed-options) |
| `-y` | no effect on the confirmation (a note says so) |
| `-n`, `--dry-run` | prints the facts and refusals |
| `--json` | one [document](reference.md#json-document) with `mode: "device"`: each device's path, kind (`device` or `partition`) and size, and after the write its result. refusals have the codes `device` and `devices_mixed`. the typed confirmation is still asked on the terminal, also with `-y` |
| `--read-back` | refused, exit code 1, also with `-n` |
| `--log <file>` | a `target` record and one `entry` per device, `kind` `device` or `partition`, between `start` and `end` (see [log format](reference.md#log-format)). the log must not be on the device being erased, and its filesystem must be on plain disks or partitions. the device number names that device; btrfs reports an anonymous one, so every member that sysfs lists for the btrfs filesystem of the log's mount source is checked, and one member on the device being erased refuses the log. tmpfs, overlay, nfs, zfs, loop and other virtual devices, device-mapper and md are refused. it is checked again through the open file once created |
| `-r` | refused, exit code 1 |

## not covered

macos and windows devices (not implemented; windows would need dismounted volumes and administrator rights), the drive's own commands (ata secure erase, nvme format) and `blkdiscard`, which is not counted as an erase. checking a target against the members of a multi-device btrfs or zfs (any such mount refuses it instead), and the backing file of a loop device, is not done.
