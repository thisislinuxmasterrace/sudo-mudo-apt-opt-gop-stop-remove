# free-space

`free-space <dir>` overwrites the free blocks of the filesystem that holds `<dir>`, so data deleted earlier is harder to recover from unused space. it does not touch any existing file. before 0.4 this was `--wipe-free <dir>`, which is now an argument error that names the new command.

```sh
sudo mudo apt opt gop stop remove free-space -n /home      # shows the card: the space and what a fill meets
sudo mudo apt opt gop stop remove free-space -n -v /home   # the card with its details, writes nothing
sudo mudo apt opt gop stop remove free-space /home         # shows the card, asks, then fills once with random data
```

`free-space` is a mode only as the first word after `remove`. a file named `free-space` is written `./free-space` or put after `--`; when such a file exists in the current directory, the mode prints `note: ./free-space exists; to erase that file, write ./free-space`. the word `vault` is reserved for a planned mode and is an argument error in 0.4.

## how it works

one pass of random data fills temporary files until the volume is full, then removes them. random, because zeros may not allocate blocks at all on a compressing filesystem. after the pass the run waits, up to 60 seconds, until the filesystem has freed that space (zfs frees deleted blocks seconds later), so the volume does not look full when the run ends. if the space is not freed in time, a warning is printed and the filesystem frees it later by itself. a fill that writes more than the volume size stops with exit code 4: the filesystem probably compresses or deduplicates, so free space may not be wiped. files stay open to retain their blocks. reaching the open-file limit fails the run and releases them. unix rolls over at filesystem file-size limits; windows fat32 rolls over one mib below 4 gib. other windows file-size limits are not handled separately.

- nothing in `<dir>` is changed. on linux the fill files are created without a name (`O_TMPFILE`) where the filesystem supports it, and on windows they are deleted on close, so a killed process leaves nothing behind. with the named fallback (macos, linux without `O_TMPFILE`), each file is made inside a private `.fill-*` directory that is removed at once; a kill in between can leave that directory with at most one empty file in it (on fat, an empty `.fill-*` file). a failed cleanup is reported.
- free-space wiping does not reach names and metadata: directory entries and journal records of deleted files may keep their names.
- the selected directory is kept open before confirmation, on unix and windows, and fill files are created relative to it; windows also measures the free space through it. changing the path or its symlinks cannot redirect the fill. on unix, protection and filesystem checks use the open directory again before creating each file.
- a disk quota or a failed flush ends the run with exit code 4; only a full volume ends the fill normally.
- the free space is measured through the retained directory; the other facts of the card are path-based observations, not an atomic snapshot of it.
- the card and the question show the free space. the run is root, so blocks reserved for root (ext4 reserves 5% by default) are filled too and the shown figure includes them. if nothing could be written and the temporary files are gone, nothing changed: the run ends with an error and exit code 1.
- other programs writing to the volume may fail while it is full. on large disks this takes a long time. `-v` prints a line for every gigabyte written and the total. a [progress bar](reference.md#progress) labelled `erasing free space` counts against the free space measured before the question; without a terminal a long fill prints a line at each tenth. a finished fill ends with `erased the free space of <dir>: <size> written in <time>; temporary files removed`. `-q` leaves out the bar and that line.
- `-y` skips the question, not the card; `-q` with `-y` leaves the card out too. ctrl+c, sigterm or sighup stops the fill, removes the temporary files and ends with exit code 4.

## the card

before anything is written, the run shows one card: on stdout for a dry run, on stderr before the question or with `-y`. with `--json` and `-n` or `-y` only the document is printed.

```
  free space of /home  212.0 gib
    · ext4 on /dev/sda2, including 9.8 gib reserved for root
    · /home stays full while this runs: programs writing to it may fail

  · the fill writes free blocks in place: reported rotational, ext4
  not checked: blocks held by open files, backup tools, swap

erase the free space of /home (212.0 gib)? [y/N/?]
```

- the first line names the directory (a relative one made absolute, links kept as written) and its free space. the facts under it say which filesystem gets filled and where it lives (the device on linux, the mount point on macos, the drive on windows) with the blocks reserved for root, that the volume runs full, and how many snapshots hold blocks that are not free space (`6 local snapshots hold blocks that are not free space`; btrfs and zfs snapshots of the subvolume or dataset on linux, shadow copies on windows).
- the verdict judges the fill by the levels of an [assessment](guarantees-and-limits.md#assessments), and none of them is positive: `· the fill writes free blocks in place` only on linux, for a filesystem that writes in place on a disk that reports itself rotational, with no lvm or other layer below; `! the fill may miss old blocks: ssd keeps spare blocks it does not expose`; `! the fill will not reach old blocks: apfs is copy-on-write` (also btrfs, zfs and the other copy-on-write and log-structured filesystems, and an overlay, which fills its upper layer only); `? cannot tell if the fill reaches old blocks` when the disk does not report its type, under lvm (`lvm volume; its snapshots are not checked`) or another device layer. random data does not compress, so filesystem compression does not change the verdict. volume encryption that is on is named at the end: `(luks encrypts them)`.
- `not checked:` names the blocks that open files hold, backup tools and swap (linux), the trash (macos) or the recycle bin (windows), with a snapshot count that could not be read first.
- the question names the directory and the space, `erase the free space of /home (212.0 gib)? [y/N/?]`. only `y` or `yes` starts the fill, whatever its size; `?` prints the details and asks again. a dry run with `--log` adds `--log is not written in a dry run`.
- `-v`, and `?` at the question, add the details: the facts again, the commands that list the snapshots, a dim line with the filesystem, mount, medium, compression and encryption, what reaches the old blocks for the verdict's reason (the drive's own erase or destroying the key on an ssd, with `sudo fstrim -v <mount>` or `Optimize-Volume -DriveLetter <letter> -ReTrim` to run after the fill; deleting the snapshots first on copy-on-write; `sudo lvs` under lvm; the command that shows what the disk reports when its type is unknown), what filevault or bitlocker turned on later leaves in free blocks, and everything not checked, including what a fill never reaches: names and metadata of deleted files, the filesystem journal, spare blocks inside the drive and hibernation.

the facts come from read-only lookups: sysfs and the mount table on linux, with `btrfs` or `zfs` for their snapshots, `diskutil` and `tmutil` on macos, and one powershell process for shadow copies and bitlocker on windows. what they cannot tell stays unknown. a dry run writes nothing and asks nothing, also with `-y`, and the refusals below still apply.

## what it refuses

all with exit code 1 and before anything is written, in the `error:`/`note:` shape followed by `nothing was erased`:

```
error: /run/user/1000 is on tmpfs
  note: it has no disk blocks to erase, and filling it uses ram and swap
nothing was erased
```

- protected locations and the filesystem root (`/` on unix): the fill puts temporary files in the directory, so another directory on the same filesystem is named instead. no option lifts this; `--i-know-what-i-am-doing` is an option of erasing paths and an argument error here. see [safety](safety.md#protected-locations). the home directory and other mount points are not refused.
- a path that is not a directory.
- tmpfs and ramfs, which have no disk blocks to erase.
- network filesystems and remote drives, whose free space belongs to the server and other users; any fuse mount, where the program behind it decides where the data goes; any filesystem type the tool does not recognize or cannot read. an erase of files names these types in its verdict instead.
- bsd systems: the filesystem type is not determined there, so `free-space` is refused.

copy-on-write and log-structured filesystems (apfs, btrfs, zfs, refs, bcachefs, overlay, f2fs, nilfs2, ubifs) are allowed; the card's verdict says that the fill will not reach their old blocks.

## limits

writing through the filesystem reaches only the blocks allocated to the temporary files. a full pass does not prove that every old copy is gone, even on a hard disk:

- ssd and nvme remapped blocks and over-provisioned space are not offered to the filesystem.
- copy-on-write may place the fill in new blocks, leaving old data.
- snapshots, journals, backups and caches can retain copies outside free space.

the general picture is in [guarantees and limits](guarantees-and-limits.md#by-kind-of-storage). for drives that leave your hands, use encryption or the drive's own erase.

## flags

`free-space` takes one directory and `-n` (`--dry-run`), `-y` (`-f`), `-v`, `-q`, `--json` and `--log <file>`. an option of erasing paths (`-r`, `--exclude`, `--files-from`, `-0`, `--read-back`, `--i-know-what-i-am-doing`, `--kill-holders`) is an argument error with its own line, such as `error: --read-back works only when erasing files`; so is any other unknown option, a second directory and the [removed options](reference.md#removed-options) (exit code 2). with `--json` the [document](reference.md#json-document) names the directory, its free bytes and, after the fill, the bytes written.

`--log <file>` is created after the answer, like for an erase, and is not written by a dry run or a refusal. it holds a `start` record with `"mode":"free_space"` and the directory as `volume`, and an `end` record with the bytes written (`null` when the fill was interrupted or failed) and the exit code. see [log format](reference.md#log-format).
