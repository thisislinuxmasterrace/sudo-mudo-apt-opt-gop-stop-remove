# safety

what the tool refuses, and why. every check runs before the first byte is written, except where noted. a refusal before erasing exits with code 1; the codes are in the [reference](reference.md#exit-codes).

## summary

missing paths and directories without `-r` are refused with code 1. storage warnings do not block a file erase. other checks and overrides are below.

## paths and symlinks

paths are normalized first (`.` components are dropped), so `link/` is the link, not its target. a symlink is never followed: erasing one removes the link. a link to a protected directory can therefore be removed, while the directory it points to stays. an empty path argument is an argument error (code 2).

on unix, `-r` walks open directory descriptors, preventing a swapped directory from redirecting the walk. entries are renamed and checked against their earlier identity, and checked again just before the unlink. a detected substitution is reported and the name is put back only with an exclusive rename (linux, macos); where the system or filesystem has none, the entry stays under its hidden name and the error names it. the unlink is separate from the last check, so another process with parent-directory write access can still replace the hidden name in between. linux opens a file for overwrite only after checking that the name is still the same regular file, so a fifo or device swapped in is not opened. where `/proc` is hidden or denied, or the process is out of file descriptors, the name is opened first and checked right after, so a swapped-in fifo or device can be opened briefly before it is refused. one exception: on overlay without `redirect_dir=on` (the usual container setup), an emptied directory from a lower layer cannot be renamed, so its name is checked against the same identity and removed only while it is still empty. the gap between that check and the removal is the same as before the unlink. the directory is gone from the merged view; the lower layer keeps its copy.

unix retains each selected parent directory and target identity before confirmation. changing a parent symlink cannot redirect the confirmed erase; replacing the selected entry returns code 4. opened ancestors and protected directory identities are checked again during erasure. these checks remain separate from later writes and deletion.

retaining selections uses one directory descriptor per target, plus one entry descriptor on linux to prevent inode reuse. a list exceeding the process's open-file limit is refused before erasure; a recursive directory target avoids retaining each child separately. previews remain path-based observations, not an atomic snapshot of the retained selection.

on windows, reparse points that are not recognized as symbolic links or junctions are refused without changing their attributes or traversing them. the walk is path-based: it cannot prevent substitutions by another process between checks and operations, such as a parent directory swapped between confirmation and erase. a file is renamed and deleted through its open handle (posix delete, or the classic delete-on-close on filesystems without it, such as fat), so only the directory part of its path is exposed to that. only when the handle cannot delete is the file given its name back and deleted by path, and then only if the entry at the name, not a link's target, is still the erased file. the by-path rename is checked against the opened file before and after; the delete and deletion at reboot stay separate from the last check. deletion at reboot schedules the entry itself, never the target of a link.

## protected locations

refused for erase and for `--wipe-free`:

- unix: `/bin`, `/sbin`, `/usr`, `/etc`, `/boot`, `/lib`, `/lib64`, `/dev`, `/proc`, `/sys`, `/System`, `/Library`, also under their resolved paths (`/private/etc` on macos), and everything inside them.
- windows: the system folders, read from `SystemRoot`, `ProgramFiles` and `SystemDrive`.
- the root of a filesystem on windows; on unix only `/`. other unix mount points are refused as erase targets [because they are mount points](#mount-points), and `--wipe-free` accepts them.

`/var`, `/opt`, `/Volumes` and `/private` are refused as directories only: files inside them can be erased, so volumes under `/Volumes` and `/private/tmp` stay usable.

for erase only, on unix, `/home`, `/Users`, `/root`, `/srv`, `/mnt`, `/media` and `/run` are refused as exact targets (their contents stay erasable), and `/efi` with everything inside it; on windows, `%SystemDrive%\Users`. `--wipe-free` is not affected.

on unix a directory is compared by device and inode with the protected ones and their ancestors, not by spelling. `/USR/bin` on a case-insensitive macos volume is `/usr/bin`, and a bind mount of `/usr` at `~/x` is refused too. windows compares the volume and file index the same way, so `\\localhost\C$\Windows\System32` is refused like `C:\Windows\System32`. an ancestor that cannot be opened refuses the target on unix and is skipped on windows.

the home directory (`$HOME` or the passwd entry on unix, `%USERPROFILE%` on windows) is refused for erase as a directory; files inside it can be erased. both platforms also protect the invoking sudo account's home. unix resolves it before argument parsing, even when sudo resets `$HOME` to root's home. windows reads the profile of the process that started `sudo.exe` from its token when the invocation check runs; if that fails, only `%USERPROFILE%` is protected. `--wipe-free` does not refuse home, because it changes no existing files.

recursive erasure also refuses protected directories found below a target, including home. that directory and its contents stay intact; other selected entries may already be erased, and the run returns code 4. `-y` does not bypass this check; the protected-path override still applies. on windows each directory the walk enters is compared by volume and file index with the system folders and the home directories, so a recursive erase that reaches a home keeps it. a directory that is a reparse point is refused instead of listed. other accounts' profiles are protected only through `%SystemDrive%\Users` itself.

## mount points

- a mount point, or a path on another filesystem than its parent, given as a target is refused with code 1 before anything is erased (unix only). on windows this check does not exist.
- inside `-r`, a mount point or another filesystem is skipped and reported, the directory that holds it is kept, and the run ends with code 4.
- linux and macos read the mount table, including bind mounts, again for each command-line path, but not during a path's walk. non-utf-8 mount points are compared as bytes. linux also compares the mount id of each opened entry with its parent's when the kernel reports it, so a bind mount of the same filesystem made during the walk is skipped too. other bsds compare only device ids, so a bind mount there can be erased through its source.
- if the mount table cannot be read, every entry that is not a link is refused and reported (fail closed).
- on windows, mount points and junctions count as links: removed as links, content untouched. a junction was tested in windows ci; volume mount points have not been verified.

## hard links

a hard link shares one copy of the data with other names, so overwriting it erases the content for all of them.

- unix invocations run as root and refuse hard-linked files: a named target fails validation (code 1, also with `--dry-run`); an external or unproven link inside `-r` keeps the tree and returns code 4. `--i-know-what-i-am-doing` overrides this with a warning.
- inside one recursive target, all names may be removed when a descriptor-based inventory finds as many selected names as the inode's link count. excluded entries and mount boundaries do not count. redundant names are removed without overwriting shared data; only the last name is overwritten, after checking the opened file's link count again. an inventory error stops that target before erasure. names spread across separate command-line targets do not qualify.
- the preview remains conservative: hard links under root can mark assessment coverage incomplete even when the real erase later proves them internal. concurrent changes can cause refusal or partial completion; the link-count check and writes are separate operations.
- on windows the link count is read and the summary lists hard-linked files, but root is never detected, so the refusal does not apply there.
- system trees are not scanned for hard links.

## special files

fifos, sockets and character devices are refused when named, and listed as `other` in the summary and log when found in a tree. a block device given as a target switches the run to [device erase](devices.md) (linux only; on macos and windows a device is refused by its name with code 1, with that system's own way to erase a drive). a symlink to a device is refused, except the links under `/dev/disk/` described there.

## what lifts a refusal

- `--i-know-what-i-am-doing` lifts the protected-path refusal (a warning is printed every time), the hard-link rule under root and, for devices, the refusals listed in [devices](devices.md#refusals). it never lifts the filesystem root (`/` on unix), mount-point targets, or the confirmation of a device erase.
- `-y` (and its synonyms `-f`, `--force`) skips questions only. it does not lift any refusal.
- a question is asked only when stdin and stderr are both terminals, so an answer never comes from a pipe and a question never goes where nobody sees it. without them, a run that would ask stops before it looks at the paths (exit code 2). a signal at the question, or later but before anything is changed, ends the run with nothing erased (exit code 3).
