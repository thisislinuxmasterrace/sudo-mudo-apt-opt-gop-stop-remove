# free-space

after you delete a file, some of its data may stay in unused blocks. `free-space <dir>` writes temporary files on the filesystem that holds `<dir>` until it fills the available space. it then removes those files. other files stay in place.

use it after you have deleted sensitive files the ordinary way. a file you erase with this tool is overwritten before it is deleted, but earlier versions of it, left behind when an editor or the filesystem wrote a new copy, may still sit in free space; this mode is for those too. before you start, know three things:

- on a large disk it takes a long time.
- the volume is full while it runs, so other programs that write to it may fail. run it when the machine is quiet.
- on an ssd and on copy-on-write filesystems it cannot reach every old block. the preview says so before anything is written. encryption turned on later may leave older copies exposed. [before giving away a drive](guarantees-and-limits.md#before-selling-or-giving-away-a-device), check the options for that device.

these examples use `/home` on linux.

```sh
# preview: the free space, and whether the fill can reach old blocks; writes nothing
sudo mudo apt opt gop stop remove free-space -n /home

# the same with full details; writes nothing
sudo mudo apt opt gop stop remove free-space -n -v /home

# shows the preview, asks, then fills the free space once with random data
sudo mudo apt opt gop stop remove free-space /home
```

choose a folder on the volume you want to check. the filesystem root and protected system directories are [refused](#what-it-refuses). `.` means the current folder in your terminal. on windows, [enable inline sudo](usage.md#windows) and use an existing folder on the drive, for example `sudo mudo apt opt gop stop remove free-space -n 'D:\photos'` in powershell. check the path and drive in the preview. on windows, if the drive has no folders, mudo cannot preview it without someone creating a folder first.

`free-space` is a [mode](reference.md#flags): it counts only as the first word after `remove`. to erase a file named `free-space`, write `./free-space` or put it after `--`. when such a file exists in the current directory, the mode reminds you: `note: ./free-space exists; to erase that file, write ./free-space`.

## the card

before anything is written, the run shows one [card](usage.md#reading-the-screen), the preview screen. a dry run (`-n`) prints it on stdout and stops. otherwise it is printed on stderr, followed by the confirmation question unless `-y` is given:

```
  free space of /home  212.0 gib
    · ext4 on /dev/sda2, including 9.8 gib reserved for root
    · /home stays full while this runs: programs writing to it may fail

  · the fill writes free blocks in place: reported rotational, ext4
  not checked: blocks held by open files, backup tools, swap

erase the free space of /home (212.0 gib)? [y/N/?]
```

line by line:

- **the first line** names the directory and its free space. a relative directory is made absolute, and links are kept as written.
- **the `·` rows** say which filesystem gets filled and where it lives: the device on linux, the mount point on macos, the drive on windows. the first row also names the blocks reserved for root (ext4 reserves 5% by default): mudo runs with administrator privileges, so it can fill those blocks too and the free space figure includes them. the next row warns that the volume runs full. when snapshots hold blocks that are not free space, a row counts them, such as `6 local snapshots hold blocks that are not free space` (btrfs and zfs snapshots of the subvolume or dataset on linux, shadow copies on windows).
- **trash on this volume** (linux) counts top-level regular file names in the [user's trash](check.md#linux-trash-and-thumbnails) on this filesystem. the fill skips those files. the size counts each name separately even if two names point to the same data. it includes empty regions of files that take no disk space. it leaves out folders, their contents and the thumbnail cache. an incomplete count covers only the names mudo could check.
- **the verdict line** says whether the fill can reach the old blocks on this storage, on the same levels as the [verdict](guarantees-and-limits.md#the-verdict-line) of an erase. no verdict says the free space is clean. the possible lines are listed [below](#the-verdict).
- **`not checked:`** names what the fill does not look at: the blocks that open files hold, backup tools and swap (linux), the trash (macos) or the recycle bin (windows). an incomplete trash search or an unanswered snapshot query comes first.
- **the question** names the directory and the space. only `y` or `yes` starts the fill, whatever its size: there is no [typed confirmation](usage.md#typed-confirmation) here. `?` prints the details and asks again. any other answer erases nothing.

a dry run ends with `dry run: nothing was erased`. it writes nothing and asks nothing, also with `-y`, and the [refusals](#what-it-refuses) still apply. with `--log` it adds the line `--log is not written in a dry run`. `-y` skips the question but still prints the card; `-q` with `-y` leaves the card out too, except in a dry run. with `--json` and `-n` or `-y`, only the json is printed.

### the verdict

the verdict is about the old blocks of deleted files: whether the fill writes over the places where they physically sit. on a hard disk with a filesystem that writes in place, the fill can overwrite old data in the blocks it gets. on an ssd, and on copy-on-write or log-structured filesystems, old data can sit in blocks the fill never gets (see [by kind of storage](guarantees-and-limits.md#by-kind-of-storage)).

| line | when |
| --- | --- |
| `· the fill writes free blocks in place: reported rotational, ext4` | only on linux, for a filesystem that writes in place, on a disk that reports itself rotational, with no lvm or other layer below |
| `! the fill may miss old blocks: ssd keeps spare blocks it does not expose` | an ssd |
| `! the fill cannot reliably reach old blocks: apfs is copy-on-write` | apfs, btrfs, zfs and the other copy-on-write and log-structured filesystems, and an overlay, which fills only its upper layer |
| `? cannot tell if the fill reaches old blocks: / does not report its disk type` | the disk does not report its type, or the volume is on lvm (`lvm volume; its snapshots are not checked`) or another device layer |

on btrfs, for example, the fill can overwrite some old blocks if the filesystem reuses them. mudo cannot tell which ones. a block still in use by a snapshot or another file cannot be reused.

`reported rotational` means the disk reports itself as a spinning hard disk. `·` is a neutral fact, `!` a warning, `?` means the tool cannot tell. random data does not compress, so filesystem compression does not change the verdict. volume encryption that is on is named at the end of the line, such as `(luks encrypts them)`.

### details

`-v`, or `?` at the question, adds the [details](usage.md#details) under the card. here the disk under lvm does not report its type.

```
  free space of /home/ann  36.2 gib
    · ext4 on /dev/mapper/vg-root, including 5.6 gib reserved for root
    · / stays full while this runs: programs writing to it may fail

  ? cannot tell if the fill reaches old blocks: / does not report its disk type
  not checked: blocks held by open files, backup tools, swap

  details
    free space of /home/ann  36.2 gib
      · ext4 on /dev/mapper/vg-root, including 5.6 gib reserved for root
      · / stays full while this runs: programs writing to it may fail
    ext4 at / · disk type not reported · no compression · encryption: none detected · lvm
    ? cannot tell if the fill reaches old blocks: / does not report its disk type
    → what the disk reports: lsblk -d -o NAME,ROTA,TRAN,MODEL
    not checked: blocks held by open files; backup tools; swap; names and metadata of deleted files; the filesystem journal; spare blocks inside the drive; hibernation

dry run: nothing was erased
```

the details show:

- the card's facts again, and the commands that list the snapshots.
- one line with the filesystem, mount point, medium, compression and encryption.
- advice for the storage the verdict describes.
  - on an ssd: the drive's own erase, or destroying the key of encryption that was on before the data was written, with `sudo fstrim -v <mount>` or `Optimize-Volume -DriveLetter <letter> -ReTrim` to run after the fill ([trim](guarantees-and-limits.md#by-kind-of-storage) is not an erase).
  - on copy-on-write filesystems, snapshots and other files that share the data can keep blocks in use. deleting a snapshot loses a rollback point. it does not guarantee that the fill will reach those blocks.
  - under lvm: `sudo lvs`, which lists the lvm snapshots.
  - when the disk type is unknown: the command that shows what the disk reports.
- where plain data may remain if you turned on filevault later or used bitlocker to encrypt only the space in use. a fill can miss those blocks too.
- everything not checked, including what a fill never reaches: names and metadata of deleted files, the filesystem journal, spare blocks inside the drive and hibernation.

mudo only prints these commands. it leaves any fact it cannot determine marked as unknown.

## while it runs

a [progress bar](reference.md#progress) labelled `erasing free space` counts against the free space measured before the question. on windows the estimate reflects the space available to your account. without a terminal, a long fill instead prints a line each time another tenth of that space is written. `-v` also prints a line for every gigabyte written and the total. a finished fill ends with:

```
erased the free space of /home: 212.0 gib written in 23 min 18 s; temporary files removed
```

`-q` leaves out the bar and that line.

how a run can end:

| what happens | result | exit code |
| --- | --- | --- |
| the volume reports no space left after writing data | the fill finishes after the files are flushed and removed | 0 |
| ctrl+c, sigterm or sighup | the fill stops, the temporary files are removed: `interrupted: <dir>: free space was partly wiped, the temporary files are removed` | 4 |
| a disk quota, a failed flush or a cleanup error | the run stops. inspect any path reported by the error | 4 |
| the fill wrote more than the volume size | the run stops: the filesystem probably compresses or deduplicates the data, so free space may not be wiped | 4 |
| no space was available, even for the first temporary file | no fill data was written | 1 |

after the fill the run waits, up to 60 seconds, until the filesystem has freed that space again (zfs frees deleted blocks seconds later), so the volume does not look full when the run ends. if the space is not freed in time, a warning is printed and the filesystem frees it later by itself.

## what it refuses

these refusals come before anything is written. each prints an `error:` line, most with a `note:`, then `nothing was erased`, and exits 1:

```
error: /run/user/1000 is on tmpfs
  note: it has no disk blocks to erase, and filling it uses ram and swap
nothing was erased
```

- [protected locations](safety.md#protected-locations) and the filesystem root (`/` on unix): `error: / is a filesystem root`. the fill puts temporary files in the directory you name, so name another directory on the same filesystem instead. no option lifts this; `--i-know-what-i-am-doing` belongs to erasing paths and is an argument error here. a mounted folder such as `/mnt/usb` can work even when it has no subfolders. `sudo mudo apt opt gop stop remove free-space -n /mnt/usb` previews unused space there. erasing [the mount point itself](safety.md#mount-points) is a different operation.
- a path that is not a directory or a volume that reports it is read-only.
- tmpfs and ramfs, which have no disk blocks to erase.
- network filesystems and remote drives, whose free space belongs to the server and to other users.
- any fuse mount, where the program behind it decides where the data goes.
- any filesystem type the tool does not recognize or cannot read. (an erase of files goes ahead on these types, and its verdict names them.)
- bsd systems: the filesystem type is not determined there, so `free-space` is refused.

mudo allows a fill on apfs, btrfs, zfs, refs, bcachefs, overlay, f2fs, nilfs2 and ubifs. see [the verdict](#the-verdict) for what it can miss.

## limits

writing through the filesystem reaches only the blocks the filesystem gives to the temporary files. a full pass does not prove that every old copy is gone, even on a hard disk:

- ssd and nvme remapped blocks and spare (over-provisioned) space are never offered to the filesystem.
- copy-on-write may place the fill in new blocks, leaving old data where it was.
- snapshots, journals, backups and caches can keep copies outside free space.
- names and metadata are not reached: directory entries and journal records of deleted files may keep their names.

the general picture is in [guarantees and limits](guarantees-and-limits.md#by-kind-of-storage). see also [giving away a device](giving-away.md).

## flags

`free-space` takes one directory and these options: `-n` (`--dry-run`), `-y` (or `-f`), `-v`, `-q`, `--json`, `--log <file>` and `--color`. everything else is an argument error (exit code 2):

- an option of erasing paths (`-r`, `--exclude`, `--files-from`, `-0`, `--read-back`, `--i-know-what-i-am-doing`, `--kill-holders`), with its own line, such as `error: --read-back works only when erasing files`.
- any other unknown option, and a second directory.
- the [removed options](reference.md#removed-options).

with `--json` the [`--json` output](reference.md#json-document) names the directory, its free bytes and, after the fill, the bytes written.

mudo checks `--log <file>` before the question and creates it after confirmation. a dry run writes no log. `start` records `mode: "free_space"` and the directory as `volume`. `end` records the exit code and the number of bytes written, or `null` if the fill failed or was interrupted. a failed `end` after a completed fill gives exit code 4. see [log format](reference.md#log-format).

## how the fill works

- the fill writes one pass of random data into temporary files until the volume is full, then removes them. random, because zeros may not allocate blocks at all on a compressing filesystem.
- the temporary files stay open until the pass ends, so the filesystem cannot hand their blocks out again before the volume is full. reaching the limit of open files fails the run and releases them.
- on unix, when a file reaches the filesystem's size limit, the fill goes on in a new file. on windows fat32 it starts the next file one mib below 4 gib; other windows file-size limits are not handled separately.
- on linux the files are created without a name (`O_TMPFILE`) where the filesystem supports it, and on windows they are deleted when they are closed, so a killed fill leaves nothing behind there. elsewhere (macos, linux without `O_TMPFILE`) each file is made inside a private `.fill-*` directory that is removed at once; a kill in between can leave that directory with at most one empty file in it (on fat, an empty `.fill-*` file). a failed cleanup is reported.
- the directory you name is opened before the question, on unix and on windows, and the temporary files are created relative to it, so changing the path or its symlinks afterwards cannot redirect the fill. on unix the protection and filesystem checks run again on the open directory before each file is created. the free space is measured through the open directory; the other facts of the card are read through the path, so they describe the path at the time they were read.
- ctrl+c during the final wait for the space to be freed only ends the wait; the fill itself is complete then.
