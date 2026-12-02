# free-space

`free-space <dir>` overwrites the free blocks of the filesystem that holds `<dir>`, so data deleted earlier is harder to recover from unused space. it does not touch any existing file. before 0.4 this was `--wipe-free <dir>`, which is now an argument error that names the new command.

```sh
sudo mudo apt opt gop stop remove free-space -n /home      # shows the space it would fill
sudo mudo apt opt gop stop remove free-space -n -v /home   # advice about the volume, writes nothing
sudo mudo apt opt gop stop remove free-space /home         # asks, then fills it once with random data
```

`free-space` is a mode only as the first word after `remove`. a file named `free-space` is written `./free-space` or put after `--`; when such a file exists in the current directory, the mode prints `note: ./free-space exists; to erase that file, write ./free-space`. the word `vault` is reserved for a planned mode and is an argument error in 0.4.

## how it works

one pass of random data fills temporary files until the volume is full, then removes them. random, because zeros may not allocate blocks at all on a compressing filesystem. after the pass the run waits, up to 60 seconds, until the filesystem has freed that space (zfs frees deleted blocks seconds later), so the volume does not look full when the run ends. if the space is not freed in time, a warning is printed and the filesystem frees it later by itself. a fill that writes more than the volume size stops with exit code 4: the filesystem probably compresses or deduplicates, so free space may not be wiped. files stay open to retain their blocks. reaching the open-file limit fails the run and releases them. unix rolls over at filesystem file-size limits; windows fat32 rolls over one mib below 4 gib. other windows file-size limits are not handled separately.

- nothing in `<dir>` is changed. on linux the fill files are created without a name (`O_TMPFILE`) where the filesystem supports it, and on windows they are deleted on close, so a killed process leaves nothing behind. with the named fallback (macos, linux without `O_TMPFILE`), each file is made inside a private `.fill-*` directory that is removed at once; a kill in between can leave that directory with at most one empty file in it (on fat, an empty `.fill-*` file). a failed cleanup is reported.
- free-space wiping does not reach names and metadata: directory entries and journal records of deleted files may keep their names.
- the selected directory is kept open before confirmation, on unix and windows, and fill files are created relative to it; windows also measures the free space through it. changing the path or its symlinks cannot redirect the fill. on unix, protection and filesystem checks use the open directory again before creating each file.
- a disk quota or a failed flush ends the run with exit code 4; only a full volume ends the fill normally.
- displayed space estimates and warnings are path-based observations, not an atomic snapshot of the retained directory.
- the dry run and the prompt show the free space. the run is root, so blocks reserved for root (ext4 reserves 5% by default) are filled too and the shown figure includes them. if nothing could be written and the temporary files are gone, nothing changed: the run ends with an error and exit code 1.
- other programs writing to the volume may fail while it is full. on large disks this takes a long time. `-v` prints a line for every gigabyte written and the total. a [progress bar](reference.md#progress) labelled `erasing free space` counts against the free space measured before the question; without a terminal a long fill prints a line at each tenth. a finished fill ends with `erased the free space of <dir>: <size> written in <time>; temporary files removed`. `-q` leaves out the bar and that line.
- the prompt is skipped with `-y`. ctrl+c, sigterm or sighup stops the fill, removes the temporary files and ends with exit code 4.

## advice

`free-space -n -v` is a dry run that also describes the volume that would be filled (before 0.4 this was `--explain --wipe-free`): the filesystem and how it writes (copy-on-write, log-structured, ext3/ext4 journal mode when the mount options name it), the storage medium, trim on flash storage, encryption (dm-crypt, ecryptfs, and filevault or bitlocker when they are reported on), local snapshots on macos and shadow copies on windows, and blocks reserved for root. it then says what a fill cannot reach there. it writes nothing and asks nothing, also with `-f`, and the refusals below still apply. read-only `btrfs`, `zfs`, `diskutil`, `tmutil` and windows management queries may run; what they cannot tell stays unknown.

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
- network filesystems and remote drives, whose free space belongs to the server and other users; any fuse mount, where the program behind it decides where the data goes; any filesystem type the tool does not recognize or cannot read. a plain erase only warns about these types.
- bsd systems: the filesystem type is not determined there, so `free-space` is refused.

copy-on-write and log-structured filesystems (apfs, btrfs, zfs, refs, bcachefs, overlay, f2fs, nilfs2, ubifs) are allowed with a warning.

## limits

writing through the filesystem reaches only the blocks allocated to the temporary files. a full pass does not prove that every old copy is gone, even on a hard disk:

- ssd and nvme remapped blocks and over-provisioned space are not offered to the filesystem.
- copy-on-write may place the fill in new blocks, leaving old data.
- snapshots, journals, backups and caches can retain copies outside free space.

the general picture is in [guarantees and limits](guarantees-and-limits.md#by-kind-of-storage). for drives that leave your hands, use encryption or the drive's own erase.

## flags

`free-space` takes one directory and `-n` (`--dry-run`), `-y` (`-f`), `-v`, `-q`, `--json` and `--log <file>`. an option of erasing paths (`-r`, `--exclude`, `--files-from`, `-0`, `--read-back`, `--i-know-what-i-am-doing`, `--kill-holders`) is an argument error with its own line, such as `error: --read-back works only when erasing files`; so is any other unknown option, a second directory and the [removed options](reference.md#removed-options) (exit code 2). with `--json` the [document](reference.md#json-document) names the directory, its free bytes and, after the fill, the bytes written.

`--log <file>` is created after the answer, like for an erase, and is not written by a dry run or a refusal. it holds a `start` record with `"mode":"free_space"` and the directory as `volume`, and an `end` record with the bytes written (`null` when the fill was interrupted or failed) and the exit code. see [log format](reference.md#log-format).
