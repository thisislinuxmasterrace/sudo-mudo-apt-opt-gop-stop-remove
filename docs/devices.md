# devices

overwrite a whole disk or partition with one pass of random data. this mode is experimental and linux only: on macos and windows a device path is refused with exit code 1, and the refusal names that system's own way to erase a drive. this code has not been tested on real disks, usb drives or partitions (see [guarantees and limits](guarantees-and-limits.md#what-is-not-verified)).

an overwrite reaches every block the drive lets the system address. it does not reach the spare and remapped blocks an ssd keeps in reserve, or hidden areas (hpa, dco). the drive's own erase (nvme sanitize or format, ata security erase) can reach them, so the card names it when the drive's facts point to it. nothing here runs those commands.

```sh
sudo mudo apt opt gop stop remove --dry-run /dev/sdb   # the card and the refusals, writes nothing
sudo mudo apt opt gop stop remove -n -v /dev/sdb       # the details too
sudo mudo apt opt gop stop remove /dev/sdb             # the card, then asks you to type /dev/sdb
```

## the card

before anything is written, and the same for `-n`, the question and `-y`:

```
  /dev/sdb  whole disk, 2.0 tib
    · model WDC WD20EZRZ, serial WD-WCC4M1234567
    · 2 partitions, none mounted

  · overwrite writes in place: reported rotational
  to erase a whole disk, check the device name first, then:
    → nwipe, or boot shredos (it runs nwipe) to erase the system disk
  none of these is run from here; each erases the whole drive for good.
  blkdiscard and trim are not an erase.
  not checked: spare and remapped blocks, hidden areas (hpa, dco), backup tools

erase 1 whole disk (2.0 tib)? type /dev/sdb to confirm [?]:
```

- under each device: the node a `/dev/disk/` link resolved to, the model and serial number when sysfs knows them, and for a whole disk its partitions. a partition says `partition of /dev/sdb` instead of `whole disk`.
- the verdict uses the words of the [file card](usage.md#before-anything-is-erased): `· overwrite writes in place: reported rotational` for a disk that reports rotational and nothing speaks against it, `! overwrite may miss old blocks: ssd (<disk>)` for one that reports no rotation, `? cannot tell if overwrite reaches old blocks: ...` when the report cannot be trusted or is unknown. the last two appear only with `--i-know-what-i-am-doing`, since such a device is refused otherwise. no verdict says the old data is gone.
- the other ways come from facts read without writing (the kernel name, `queue/rotational`, the usb, removable and virtual checks):
  - always: `nwipe, or boot shredos (it runs nwipe) to erase the system disk`;
  - an nvme drive: `nvme ssd: the drive's sanitize or format (nvme-cli); check support:` and the read-only `sudo nvme id-ctrl /dev/nvme0` for its controller;
  - a sata disk that reports no rotation (not behind usb): `sata ssd: ata security erase, following the drive maker's procedure;` and the read-only `look first: sudo hdparm -I /dev/sdb`.

  only these read-only commands name the real device and are colored for copying. a command that destroys data is named by its tool, or as a template such as `/dev/<namespace>` in the details.
- when a device of the run is a partition, the advice ends with `each erases the whole drive for good, other partitions included.`, and the details start with `a partition: firmware commands erase the whole drive, including other partitions; never put a partition path into one`.
- a dry run with `--log` adds `--log is not written in a dry run`; `-y` adds `-y does not skip the question: a device is erased only after its path is typed`.
- `?` at the question and `-v` add the details: the block size, the medium as the kernel reports it, each partition with its size and mount points, what the overwrite reaches, how nvme sanitize and format, ata security erase and `cryptsetup luksErase` work and where they stop.

## targets

name a block device such as `/dev/sdb` or `/dev/sdb1`. symlinks to a device are refused (`error: <link> is a symbolic link to a device, which is not followed` with `help: name the device path itself, for example /dev/sdb`) except `/dev/disk/` links resolving to a block device; `.` and `..` under `/dev/disk/` are refused, and so is a `/dev/disk/` link that cannot be resolved. character devices, mixing devices with files, `-r`, and overlapping targets are refused with code 1. two partitions of one disk are allowed. checks use the device number and kernel name from sysfs.

devices named together with files refuse the whole run, also with `-n`:

```
error: devices cannot be mixed with files
  help: erase the devices and the files in separate runs
to erase a whole disk, check the device name first, then:
  → nwipe, or boot shredos (it runs nwipe) to erase the system disk
none of these is run from here; each erases the whole drive for good.
blkdiscard and trim are not an erase.
nothing was erased
```

## refusals

every refusal has the `error:`, `note:`, `help:` shape and ends with `nothing was erased`, exit code 1. before anything is written, the tool refuses a device that:

- is mounted, or has a partition that is. a partition also checks the mounts, swap and holders of its whole disk. a mounted partition named itself points to its files and free space:

  ```
  error: /dev/sdb1 is a partition of /dev/sdb, mounted at /mnt/usb
    note: firmware commands erase the whole drive, including other partitions
    help: erase its files, or its free space:
      sudo mudo apt opt gop stop remove --wipe-free /mnt/usb
  ```
- is used as swap.
- has holders (sysfs `holders`: device-mapper, md or lvm on top of it).
- is not a known hard disk: ssds and devices whose type is unknown are refused (sysfs `queue/rotational`). usb, removable and virtual disks count as unknown even when they report rotational.

  ```
  error: /dev/nvme0n1 is not known to be a hard disk (queue/rotational is 0)
    note: an overwrite does not reach the spare blocks of a flash drive; the drive's own erase can
    help: add --i-know-what-i-am-doing to erase it anyway
  ```
- has zero size (no medium).
- is virtual: device-mapper, md or loop (`/sys/devices/virtual/`).
- is checked while a btrfs, zfs or bcachefs filesystem is mounted anywhere on the system: these can span several devices and the mount table shows only one of them, so any such mount refuses the device.

when a partition or the disk of the named device is what is in use, the error names it after the device: `error: /dev/sdb: /dev/sdb1 is mounted at /mnt`. every refusal that `--i-know-what-i-am-doing` lifts ends with `help: add --i-know-what-i-am-doing to erase it anyway`, except a mounted device named itself. after the refusals of a whole disk for something in use, a shared filesystem or the medium, the other ways to erase the refused disks follow, as on the card. a refused partition gets none, since each of them erases the whole drive: its refusal ends with its `help:` line and `nothing was erased`, and a partition refused for its medium says so in its note (`the drive's own erase can, but it erases the whole drive, including other partitions`).

if sysfs (`queue/rotational`, `holders`, `size`, `dev`), `/proc/swaps` or the mount table cannot be read, or a `holders` or `slaves` entry is missing, the device is refused (fail closed).

after checks, the device is opened with `O_EXCL`; a busy device is refused with code 1. `--dry-run` does not open it and can pass when a real run would be refused.

`--i-know-what-i-am-doing` lifts the mounted, swap, holders, not-a-hard-disk and btrfs/zfs/bcachefs refusals, with a `warning:` for each, and opens the device without `O_EXCL`. it never lifts the virtual-device refusal, the zero size or the confirmation.

## macos and windows

a device is refused by its name alone, nothing is opened:

```
error: /dev/disk4 is a whole disk
  note: only files, trees and free space are erased here
to erase a whole disk, check the device name first, then:
  → this mac: erase all content and settings; disk utility for external disks
none of these is run from here; each erases the whole drive for good.
trim is not an erase.
nothing was erased
```

windows names `\\.\PhysicalDrive1` a whole disk with `→ this pc: settings › system › recovery › reset this pc › remove everything, with clean data`. a partition (`/dev/disk4s1`, `\\.\Harddisk1Partition2`) points to `mount it and erase its files, or erase its free space:` with the free-space command, a windows volume (`\\.\D:`) to its files and the free space of `D:\`, and any other device name, such as `/dev/null` on macos, is refused as `a device, not a file`.

## confirmation

the card is printed once, then each device is asked for by its path, as named: `erase 1 whole disk (2.0 tib)? type /dev/sdb to confirm [?]:`. `?` prints the details and asks again. `-y` cannot skip this question. stdin or stderr that is not a terminal stops the run with code 2, with or without `-y`, and `help: run it from a terminal: a device is erased only after its path is typed, and -y does not skip that`; a wrong path (`the device path did not match; nothing was erased`) stops it with code 3, both before writing. `-n` needs no terminal. one [progress bar](reference.md#progress) covers every device of the run, and each device written ends with one line such as `erased /dev/sdb (whole disk, 2.0 tib) in 41 min 12 s` (no time under a second; nothing with `-q`).

## how it writes

- writes go through `O_DIRECT`, from an aligned buffer, in 1 MiB chunks: one pass of random data, as for files, then `fdatasync`.
- after confirmation the device node is checked through a handle that does not open the device, then opened through that handle; a replaced node is refused. the facts are compared again, including the disk sequence number and partition offsets.
- right before the pass the tool checks again that the open descriptor still points at the same device (`rdev`), and that the sysfs state and the size are unchanged. a change or check failure stops the erase: before the first device with exit code 1 and `nothing was erased`, after it with exit code 4.
- an interrupt leaves the device partly erased. nothing can restore it.

## flags

| flag | with a device |
| --- | --- |
| `-v` | adds the details to the card, with `-n`, at the question and with `-y`. commands are printed, never executed; support is not assumed. `--explain` was removed in 0.4: see [removed options](reference.md#removed-options) |
| `-y` | no effect on the confirmation (the card says so) |
| `-n`, `--dry-run` | prints the card on stdout and `dry run: nothing was erased`, or the refusals |
| `--json` | one [document](reference.md#json-document) with `mode: "device"`: each device's path, kind (`device` or `partition`) and size, and after the write its result. a dry run that passes is `previewed` with exit code 0. refusals have the code `device`; a run that mixes devices with files has `devices_mixed`, also with `mode: "device"`. the typed confirmation is still asked on the terminal with the card on stderr, also with `-y` |
| `--read-back` | refused, exit code 1, also with `-n` |
| `--log <file>` | a `target` record and one `entry` per device, `kind` `device` or `partition`, between `start` and `end` (see [log format](reference.md#log-format)). the log must not be on the device being erased, and its filesystem must be on plain disks or partitions. the device number names that device; btrfs reports an anonymous one, so every member that sysfs lists for the btrfs filesystem of the log's mount source is checked, and one member on the device being erased refuses the log. tmpfs, overlay, nfs, zfs, loop and other virtual devices, device-mapper and md are refused. it is checked again through the open file once created |
| `-r` | refused, exit code 1 |

## not covered

erasing devices on macos and windows (windows would need dismounted volumes and administrator rights), running the drive's own commands (ata security erase, nvme sanitize or format) and `blkdiscard`, which is not counted as an erase. checking a target against the members of a multi-device btrfs or zfs (any such mount refuses it instead), and the backing file of a loop device, is not done.
