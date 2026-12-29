# devices

device mode overwrites a whole disk or partition with one pass of random data, for example an old hard disk you want to reuse or hand on. name the device, such as `/dev/sdb`, instead of a file.

this mode is experimental and linux only. on macos and windows a device path is refused with exit code 1, and the refusal names that system's own way to erase a drive ([below](#macos-and-windows)). the code has not been tested on real disks, usb drives or partitions (see [what is not verified](guarantees-and-limits.md#what-is-not-verified)).

**only hard disks are accepted by default.** ssds, nvme drives, usb sticks, sd cards, the disks of a virtual machine and anything whose type the tool cannot trust are refused unless you add `--i-know-what-i-am-doing`. the reason is what an overwrite can reach:

- an overwrite reaches every block the drive lets the system address, and nothing else.
- an ssd or other flash drive keeps spare and remapped blocks in reserve, which the system cannot address, so old data can survive there.
- a drive can also hide parts of itself from the system: the host protected area (hpa) and the device configuration overlay (dco). an overwrite never sees them, on any drive.

the drive's own erase (nvme sanitize or format, ata security erase) is built into the drive and can reach spare and remapped blocks. the tool names it when the drive's facts point to it, with a read-only command to check support, and never runs it. see [before selling or giving away a device](guarantees-and-limits.md#before-selling-or-giving-away-a-device).

```sh
sudo mudo apt opt gop stop remove --dry-run /dev/sdb   # the card or the refusals, writes nothing
sudo mudo apt opt gop stop remove -n -v /dev/sdb       # the same with the details
sudo mudo apt opt gop stop remove /dev/sdb             # the card, then asks you to type /dev/sdb
```

## the card

the card is the preview screen (see [reading the screen](usage.md#reading-the-screen)). for a device it is printed before anything is written, the same for `-n`, the question and `-y`:

```
  /dev/sdb  whole disk, 2.0 tib
    · model WDC WD20EZRZ, serial WD-WCC4M1234567
    · 2 partitions, none mounted

  · overwrite writes in place: reported rotational
  to erase a whole disk, check the device name first, then:
    → nwipe, or boot shredos (it runs nwipe) to erase the system disk
  none of these is run from here; each destroys everything on the whole drive and cannot be undone.
  blkdiscard and trim are not an erase.
  not checked: spare and remapped blocks, hidden areas (hpa, dco), backup tools

erase 1 whole disk (2.0 tib)? type /dev/sdb to confirm [?]:
```

line by line:

- **the device:** its path and size, `whole disk` or `partition of /dev/sdb`. under it: the node a `/dev/disk/` link resolved to (`resolved to /dev/sdb`), the model and serial number when sysfs knows them, and for a whole disk its partitions (`no partitions`, `2 partitions, none mounted`). if a mounted filesystem can span several disks and mudo cannot identify every member, the mount information is incomplete. check the devices before typing a path.
- **the [verdict](guarantees-and-limits.md#the-verdict-line):** whether the overwrite reaches the old blocks, in the words of the file card. no verdict says the old data is gone.
  - `· overwrite writes in place: reported rotational`: the disk reports itself rotational and nothing speaks against it. this is still the disk's report, not proof.
  - `! overwrite may miss old blocks: ssd (<disk>)`: the disk reports no rotation.
  - `? cannot tell if overwrite reaches old blocks: ...`: the report is unknown or cannot be trusted, for example behind usb.

  the last two appear only with `--i-know-what-i-am-doing`, because such a device is refused otherwise.
- **the other ways to erase the drive:** chosen from facts read without writing: the kernel name, `queue/rotational` and whether the disk is behind usb, removable or virtual.
  - always: `nwipe, or boot shredos (it runs nwipe) to erase the system disk`. nwipe is a separate whole-disk wiping tool, and shredos is a boot stick that runs it. the tool points to them because they can erase the disk the system runs from, which no erase from inside that system can.
  - an nvme drive: `nvme ssd: the drive's sanitize or format erases data. this command only checks support:` with [`sudo nvme id-ctrl /dev/nvme0`](https://manpages.debian.org/unstable/nvme-cli/nvme-id-ctrl.1.en.html) for its controller. this reads drive information. the warning about losing data applies to the erase methods.
  - a sata disk that reports no rotation and is not behind usb: `sata ssd: ata security erase, following the drive maker's procedure;` with `look first: sudo hdparm -I /dev/sdb`.

  only these read-only commands name the real device and are colored for copying. a command that destroys data is named only by its tool, or as a template such as `/dev/<namespace>` in the details, so that copying a command from the card cannot by itself destroy a real disk.
- **a partition:** when a device of the run is a partition, the advice ends with `each destroys everything on the whole drive, other partitions included, and cannot be undone.`, and the details start with `a partition: firmware commands erase the whole drive, including other partitions; never put a partition path into one`.
- **`not checked:`** what an overwrite of a device never reaches or sees: spare and remapped blocks, the hidden areas, and copies in backup tools.
- **notes:** a dry run with `--log` adds `--log is not written in a dry run`. `-y` adds `-y does not skip the question: a device is erased only after its path is typed`.
- **the details:** `?` at the question and `-v` add the block size, the medium as the kernel reports it, each partition with its size and mount points, what the overwrite reaches, and how nvme sanitize and format, ata security erase, the psid reset of a self-encrypting drive and `cryptsetup luksErase` work and where they stop, with the read-only looks that go with them: `nvme sanitize-log`, `hdparm -I` for a frozen drive and `hdparm -N` with no value for a hidden area at the end of the disk (with a value it changes the size the drive shows and can lose data). commands there are printed, never run, and support is not assumed.

## targets

name a block device such as `/dev/sdb` (a whole disk) or `/dev/sdb1` (a partition).

- a symlink to a device is refused: `error: <link> is a symbolic link to a device, which is not followed` with `help: name the device path itself, for example /dev/sdb`.
- the exception is a link under `/dev/disk/` (such as `/dev/disk/by-id/...`) that resolves to a block device. the card then shows the node it resolved to. such a link named with `.` or `..` is refused, and so is one that cannot be resolved.
- character devices are refused (`is not a block device`).
- `-r` is refused, because a device is erased as a whole.
- mudo refuses a repeated device and a disk named together with one of its partitions. two partitions on the same disk must have known, disjoint ranges.
- devices named together with files refuse the whole run, also with `-n`:

```
error: devices cannot be mixed with files
  help: erase the devices and the files in separate runs
to erase a whole disk, check the device name first, then:
  → nwipe, or boot shredos (it runs nwipe) to erase the system disk
none of these is run from here; each destroys everything on the whole drive and cannot be undone.
blkdiscard and trim are not an erase.
nothing was erased
```

each of these ends with exit code 1. the tool identifies a device by its device number and its kernel name in sysfs, not by the spelling of the path.

## refusals

a device in use, or one an overwrite cannot fully reach, is refused before anything is written. every refusal has the `error:`, `note:`, `help:` shape, ends with `nothing was erased` and exit code 1. the tool refuses a device that:

- **is mounted, or has a partition that is.** for a partition, the whole disk is checked too: its mounts, its swap and anything built on top of it. when you name a mounted partition, the help suggests a [free-space preview](free-space.md).

  ```
  error: /dev/sdb1 is a partition of /dev/sdb, mounted at /mnt/usb
    note: firmware commands erase the whole drive, including other partitions
    help: if this is a supported local volume, change to a folder on it in your terminal to preview unused space only:
      sudo mudo apt opt gop stop remove free-space -n .
  ```
- **is used as swap.**
- **has something built on top of it**, such as lvm, software raid (md) or device-mapper encryption (the sysfs `holders` directory lists them).
- **is not known to be a hard disk.** ssds and devices of unknown type are refused (sysfs `queue/rotational`). usb, removable and virtual machine disks count as unknown even when they report rotational, because a usb bridge or a hypervisor can make that value up.

  ```
  error: /dev/nvme0n1 is not known to be a hard disk (queue/rotational is 0)
    note: an overwrite does not reach the spare blocks of a flash drive; the drive's own erase can
    help: add --i-know-what-i-am-doing to erase it anyway
  ```

  a usb or removable drive that reports no rotation, such as a usb stick or a memory card, gets no hint to override the refusal, since nothing this tool does reaches all of it:

  ```
  error: /dev/sdc is a usb stick, memory card or other removable flash drive (queue/rotational is 0)
    note: an overwrite does not reach its spare blocks, and such drives rarely have an erase of their own
    help: if the data is sensitive, destroy the drive, and encrypt the next one before use
  ```
- **has zero size** (no medium), a logical block size that is not a power of two from 512 b to 1 mib, or a size that is not a multiple of that block size.
- **is a virtual device:** device-mapper, md or loop (`/sys/devices/virtual/`). erase the disk or partition under it instead.
- **may be part of a multi-device filesystem.** while a btrfs, zfs or bcachefs filesystem is mounted anywhere on the system, every device is refused, and the error names the first such mount: `error: /dev/sdb: btrfs is mounted at /home, and btrfs can span several devices`. these filesystems can span several devices, and the mount table shows only one of them, so the tool cannot tell which disks they use.

when the problem is a partition of the named disk, or the disk of the named partition, the error names it after the device: `error: /dev/sdb: /dev/sdb1 is mounted at /mnt`. every refusal that `--i-know-what-i-am-doing` lifts ends with `help: add --i-know-what-i-am-doing to erase it anyway`, except a device that is itself mounted and a removable flash drive, though the flag lifts those two as well. for btrfs and zfs the note names the command that lists the filesystem's devices (`sudo btrfs filesystem show <mount>`, `zpool status`), so you can check whether the device is one of them first.

after the refusals of a whole disk for something in use, a shared filesystem or the medium, the other ways to erase the refused disks follow, as on the card:

```
error: /dev/nvme0n1 is not known to be a hard disk (queue/rotational is 0)
  note: an overwrite does not reach the spare blocks of a flash drive; the drive's own erase can
  help: add --i-know-what-i-am-doing to erase it anyway
to erase a whole disk, check the device name first, then:
  → nwipe, or boot shredos (it runs nwipe) to erase the system disk
  → nvme ssd: the drive's sanitize or format erases data. this command only checks support:
    sudo nvme id-ctrl /dev/nvme0
none of these is run from here; each destroys everything on the whole drive and cannot be undone.
blkdiscard and trim are not an erase.
nothing was erased
```

a refused partition gets no such advice, because each of those ways erases the whole drive. its refusal ends with its `help:` line and `nothing was erased`, and a partition refused for its medium says so in its note: `the drive's own erase can, but it erases the whole drive, including other partitions`.

mudo refuses the device if it cannot read the necessary sysfs values, `/proc/swaps` or the mount table. it checks each partition's start and size against the disk. it refuses missing, zero, overflowing or overlapping ranges, including a possible extended partition containing another partition. the override cannot lift these checks.

a real run then opens the device exclusively, so the kernel refuses the open if the device is mounted or claimed by anything else. a busy device is refused with code 1 (`is busy (mounted or claimed by the kernel or another program)`). `--dry-run` does not open the device, so a dry run can pass where a real run is refused.

`--i-know-what-i-am-doing` lifts the mounted, swap, built-on-top, not-a-hard-disk and btrfs/zfs/bcachefs refusals, prints a `warning:` for each, and opens the device without the exclusive flag. it never lifts the virtual-device refusal, the zero size, an unusable block size or the typed confirmation.

## macos and windows

a device is refused by its name alone, and nothing is opened:

```
error: /dev/disk4 is a whole disk
  note: only files, trees and free space are erased here
to erase a whole disk, check the device name first, then:
  → this mac: erase all content and settings (apple silicon or t2, macos 12 or later)
    older macs: disk utility in macos recovery; external disks: disk utility
none of these is run from here; each destroys everything on the whole drive and cannot be undone.
trim is not an erase.
nothing was erased
```

- apple offers erase all content and settings only on a mac with apple silicon or the t2 chip, from macos 12. an older mac is erased with disk utility from macos recovery.
- windows calls `\\.\PhysicalDrive1` a whole disk and points to `→ this pc: settings › system › recovery › reset this pc › remove everything, with clean data`, then says to keep the bitlocker recovery key at hand (an encrypted drive may ask for it during the reset) and quotes microsoft: the reset does not meet government and industry data erasure standards. check [which drives windows will reset](https://learn.microsoft.com/en-us/windows-hardware/manufacture/desktop/how-push-button-reset-features-work?view=windows-11) before confirming. you may have a choice between just the windows volume and all accessible volumes. for a separate disk, diskpart's `clean all` writes zeros to every sector the disk exposes. in diskpart, disk `<n>` is `\\.\PhysicalDrive<n>`; `list disk` shows each disk's number and size. on an ssd or a usb stick, zeros written through the drive may not reach the copies in its spare area.
- a partition (`/dev/disk4s1`, `\\.\Harddisk1Partition2`) requires a mounted volume for a free-space preview. on macos, look for the volume's mount point with `diskutil info /dev/disk4s1` or [disk utility](https://support.apple.com/guide/disk-utility/get-detailed-information-about-a-disk-dskutl1005/mac). quote names with spaces, for example `sudo mudo apt opt gop stop remove free-space -n '/Volumes/usb drive'`. on windows, check the drive letter with [`Get-Partition -DiskNumber 1 -PartitionNumber 2`](https://learn.microsoft.com/en-us/powershell/module/storage/get-partition) in powershell. use your own disk and partition numbers. if you cannot identify the volume, stop.
- a windows volume (`\\.\D:`) needs a folder on that drive. for example, if `D:\photos` exists, use `sudo mudo apt opt gop stop remove free-space -n 'D:\photos'` in powershell. the drive root itself is refused.
- any other device name, such as `/dev/null` on macos, is refused as `a device, not a file`.

## confirmation

a device is erased only after you type its path, because a habitual `y` must never wipe a disk. the card is printed once, then each device is asked for by its path, as you named it:

```
erase 1 whole disk (2.0 tib)? type /dev/sdb to confirm [?]:
```

- `?` prints the details and asks again.
- `-y` cannot skip this question.
- stdin or stderr that is not a terminal stops the run with code 2, with or without `-y`, and `help: run it from a terminal: a device is erased only after its path is typed, and -y does not skip that`.
- type the path exactly as shown, including case. a wrong answer or extra spaces stop the run with code 3. mudo refuses a path it cannot display unambiguously, including a name that looks like a yes or no answer.
- both happen before anything is written. `-n` needs no terminal.

while the devices are written, one [progress bar](reference.md#progress) covers all of them. each device written ends with one line such as `erased /dev/sdb (whole disk, 2.0 tib) in 41 min 12 s`, with no time under a second and no line with `-q`.

an interrupt before the first write attempt leaves every device untouched and returns 3. after a write attempt or a completed device the exit code is 4. the message distinguishes a skipped device from one that may be partly overwritten. completed writes cannot be undone.

## --json and --log

`--json` prints the [`--json` output](reference.md#json-document) with `mode: "device"`: each device's path, kind (`device` or `partition`) and size, and after the write its result.

- a dry run that passes is `previewed`, with exit code 0.
- refusals have the code `device`. a run that mixes devices with files has `devices_mixed`, also with `mode: "device"`.
- the typed confirmation is still asked on the terminal, with the card on stderr, also with `-y`.

`--log <file>` writes `start`, then a `target` record and one `entry` per device, with `kind` `device` or `partition`, then `end` (see [log format](reference.md#log-format)). the log is checked before the question, so that it does not end up on a disk being erased:

- it must not be on a device being erased, and its filesystem must sit on plain disks or partitions. a disk with a device stacked under it (sysfs `slaves`), or whose `slaves` entry cannot be read, refuses the log.
- the device number of the log's filesystem names that device. btrfs reports an anonymous number instead, so every member that sysfs lists for the btrfs filesystem of the log's mount source is checked, and one member on a device being erased refuses the log.
- tmpfs, overlay, nfs, zfs, loop and other virtual devices, device-mapper and md are refused.
- it is checked again through the open file once it is created.

## how it writes

these details are for reviewers. they do not change what you type.

- before the card is shown for the question, the device node is checked through a handle that does not open the device, then opened through that handle with `O_DIRECT` (and `O_EXCL` unless `--i-know-what-i-am-doing`). a replaced node is refused.
- right before the pass, mudo checks that the original path still resolves to the same node. it reads the facts again and compares them with what the card showed, including the disk sequence number and partition offsets, and checks that the open descriptor still points at the same device (`rdev`) and the size is unchanged. a change or a failed check stops the erase: before the first device with exit code 1 and `nothing was erased`, after it with exit code 4.
- writes go from an aligned buffer, in 1 mib chunks: one pass of random data, as for files, then `fdatasync`.

## flags

| flag | with a device |
| --- | --- |
| `-n`, `--dry-run` | prints the card on stdout and `dry run: nothing was erased`, or the refusals |
| `-v` | adds the details to the card, with `-n`, at the question and with `-y` |
| `-y` | no effect on the typed confirmation (the card says so) |
| `--i-know-what-i-am-doing` | lifts some [refusals](#refusals), never the typed confirmation |
| `--json` | see [--json and --log](#--json-and---log) |
| `--log <file>` | see [--json and --log](#--json-and---log) |
| `--read-back` | refused, exit code 1, also with `-n` |
| `-r` | refused, exit code 1 |

## not covered

- erasing devices on macos and windows (windows would need dismounted volumes and administrator rights).
- running the drive's own erase (ata security erase, nvme sanitize or format), and running `blkdiscard`, which does not count as an erase.
- checking a target against the members of a multi-device btrfs or zfs: any such mount refuses every device instead.
- the backing file of a loop device.
