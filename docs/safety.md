# safety

an erase cannot be undone, so the tool stops before it changes anything when a path looks like a mistake: a system directory, your whole home, a mount point, a file whose data other names share. this page lists what it refuses and why.

a refusal prints `error:`, sometimes a `note:` with the reason and a `help:` with what to do instead, then `nothing was erased`, and exits with code 1 (the codes are in the [reference](reference.md#exit-codes)). for example:

```
error: /usr/bin/env is a protected system path
  help: add --i-know-what-i-am-doing to erase it anyway
nothing was erased
```

every check runs before the first byte is written, except where noted. one refused path stops the whole run. when the tool cannot read what a check needs, such as the mount table, it refuses instead of guessing.

## summary

| refused | why | what lifts it |
| --- | --- | --- |
| a missing path | nothing to erase | nothing |
| a directory without `-r` | a directory is erased only when you ask for its tree | `-r` |
| `.`, `..` or a filesystem root (`/`, `C:\`) | it would take everything below it | nothing |
| a [protected location](#protected-locations), such as `/usr`, `/etc` or your home directory as a whole | the system or your account needs it | `--i-know-what-i-am-doing`, for an erase |
| a [mount point](#mount-points) given as a target (unix) | it is another filesystem, not a directory of this one | nothing |
| a [hard-linked file](#hard-links) under root | its data is shared with names outside what you named | `--i-know-what-i-am-doing` |
| a [special file](#special-files): fifo, socket, character device | it is not a regular file with contents to overwrite | nothing |
| a block device in use or not known to be a hard disk | see [devices](devices.md#refusals) | `--i-know-what-i-am-doing`, for some |

an empty path argument (`""`) is an argument error with code 2. storage warnings, such as an ssd or a copy-on-write filesystem, never block a file erase: the [card](usage.md#reading-the-screen) (the preview screen) tells you about them and you decide.

## what lifts a refusal

- `--i-know-what-i-am-doing` lifts the protected-path refusal of an erase (a warning is printed every time), the hard-link rule under root and, for devices, the refusals listed in [devices](devices.md#refusals). with `free-space` it is an argument error (exit code 2), so a protected directory cannot be filled. it never lifts the filesystem root (`/` on unix), mount-point targets, or the typed confirmation of a device erase.
- `-y` (and its synonyms `-f`, `--force`) skips questions only. it does not lift any refusal. this differs from `rm -f`.
- a question is asked only when stdin and stderr are both terminals, so an answer never comes from a pipe and a question never goes where nobody sees it. without them, a run that would ask stops before it looks at the paths (exit code 2). a signal at the question, or later but before anything is changed, ends the run with nothing erased (exit code 3).

## paths and symlinks

if you name a symlink itself, mudo removes only that link. if the link is a parent directory in the path, the system follows it. for example, if `link` points to `project`, naming `link/notes.txt` selects `project/notes.txt`.

paths are normalized first, and `.` components are dropped, so a trailing slash does not follow a link. this differs from `rm` and most shells:

```
$ sudo mudo apt opt gop stop remove -n -r link/
  /home/ann/link  link

  no copies of known kinds found
  · removes the link only; real is not touched
  not checked: backup tools, swap

dry run: nothing was erased
```

mudo records the names and identities it counted, including file sizes. it checks every target again after confirmation and compares each directory and entry as it works. a change detected before the first erase stops the whole run. a later change can leave a partial result. in either case the exit code is 4. these checks also run with `-y` and `-f`.

on unix, changing a symlink in a parent path after the question cannot redirect the erase. on windows the walk uses paths and file ids. on both systems the last check and the write or deletion are separate operations. stop programs that edit these files before confirming. see the [details for reviewers](#details-for-reviewers).

### details for reviewers

how the unix checks work:

- `-r` walks open directory descriptors, so a swapped directory cannot redirect the walk.
- entries are renamed to their hidden name and checked against their earlier identity, and checked again just before the unlink. a detected substitution is reported, and the name is put back only with an exclusive rename (linux, macos). where the system or filesystem has none, the entry stays under its hidden name and the error names it.
- the unlink is separate from the last check, so another process with write access to the parent directory can still replace the hidden name in between.
- linux opens a file for overwrite only after checking that the name is still the same regular file, so a fifo or device swapped in is not opened. where `/proc` is hidden or denied, or the process is out of file descriptors, the name is opened first and checked right after, so a swapped-in fifo or device can be opened briefly before it is refused.
- one exception: on overlay without `redirect_dir=on` (the usual container setup), an emptied directory from a lower layer cannot be renamed, so its name is checked against the same identity and removed only while it is still empty. the gap between that check and the removal is the same as before the unlink. the directory is gone from the merged view; the lower layer keeps its copy.
- before the question, unix keeps each selected parent directory open and records each target's identity. opened ancestors and protected directory identities are checked again during erasure. these checks remain separate from the later writes and deletion.
- this uses one directory descriptor per named target, including entries folded into a directory, plus one entry descriptor on linux so that the inode number cannot be reused. a list longer than the process's open-file limit is refused before erasure; a recursive directory target does not keep each child open separately.
- the preview reads the paths as they are when it runs. it is not an atomic snapshot of what was kept open.

how the windows checks work:

- reparse points that are not recognized as symbolic links or junctions are refused, without changing their attributes or traversing them.
- the walk checks the file id and type against the preview before handling each entry. a file cannot authorize a directory walk. a parent path can still change between a check and an operation.
- a file is renamed and deleted through its open handle (posix delete, or the classic delete-on-close on filesystems without it, such as fat), so only the directory part of its path is exposed to such a swap.
- only when the handle cannot delete is the file given its name back and deleted by path, and then only if the entry at the name, not a link's target, is still the erased file. the by-path rename is checked against the opened file before and after; the delete and deletion at reboot stay separate from the last check. deletion at reboot schedules the entry itself, never the target of a link.

## protected locations

these are refused for erase and for `free-space`:

- unix: `/bin`, `/sbin`, `/usr`, `/etc`, `/boot`, `/lib`, `/lib64`, `/dev`, `/proc`, `/sys`, `/System`, `/Library`, also under their resolved paths (`/private/etc` on macos), and everything inside them.
- windows: the system folders, read from `SystemRoot`, `ProgramFiles` and `SystemDrive`.
- the root of a filesystem on windows; on unix only `/`. other unix mount points are refused as erase targets [because they are mount points](#mount-points), and `free-space` accepts them.

```
error: / is a filesystem root
  note: no option allows erasing a root, '.' or '..'
nothing was erased
```

`/var`, `/opt`, `/Volumes` and `/private` are refused as directories only: files inside them can be erased, so volumes under `/Volumes` and `/private/tmp` stay usable.

for erase only, on unix, `/home`, `/Users`, `/root`, `/srv`, `/mnt`, `/media` and `/run` are refused as exact targets (their contents stay erasable), and `/efi` with everything inside it; on windows, `%SystemDrive%\Users`. `free-space` is not affected, because it adds files and removes none.

a protected directory is recognized by what it is, not by how it is spelled. on unix a directory is compared by device and inode with the protected ones and their ancestors: `/USR/bin` on a case-insensitive macos volume is `/usr/bin`, and a bind mount of `/usr` at `~/x` is refused too. windows compares the volume and file index the same way, so `\\localhost\C$\Windows\System32` is refused like `C:\Windows\System32`. an ancestor that cannot be opened refuses the target on unix and is skipped on windows.

### your home directory

your home directory as a whole is refused for erase; files inside it can be erased. home is `$HOME` or the passwd entry on unix, and `%USERPROFILE%` on windows. because the tool runs through sudo, both platforms also protect the home of the account that ran sudo:

- unix finds it before reading the arguments, even when sudo resets `$HOME` to root's home.
- windows reads the profile of the process that started `sudo.exe` from its token when the invocation check runs. if that fails, only `%USERPROFILE%` is protected.

`free-space` does not refuse home, because it changes no existing files.

### protected directories inside a tree

a recursive erase also refuses protected directories it finds below a target, home included. that directory and its contents stay intact, other selected entries may already be erased, and the run returns code 4. `-y` does not bypass this check; `--i-know-what-i-am-doing` still lifts it.

on windows each directory the walk enters is compared by volume and file index with the system folders and the home directories, so a recursive erase that reaches a home keeps it. a directory that is a reparse point is refused instead of listed. other accounts' profiles are protected only through `%SystemDrive%\Users` itself.

## mount points

a mount point is where another filesystem starts. erasing it would mean erasing a different volume through a directory name, so the tool refuses:

```
error: /mnt/usb is a mount point (another filesystem starts here)
  help: if this is a supported local volume, change to a folder on it in your terminal to preview unused space only:
    sudo mudo apt opt gop stop remove free-space -n .
nothing was erased
```

the preview command fills nothing. `.` means your terminal's current folder. for the example above you can use `free-space -n /mnt/usb` even if the mount point has no subfolders. [free-space](free-space.md#what-it-refuses) has its own refusals.

- a mount point, or a path on another filesystem than its parent, given as a target is refused with code 1 before anything is erased (unix only). on windows this check does not exist.
- inside `-r`, a mount point or another filesystem is skipped and reported, the directory that holds it is kept, and the run ends with code 4.
- linux and macos read a fresh mount table before erasing each command-line path. linux can reuse a table during validation and preview for a regular file that the kernel confirms is not a mount point. it reads a fresh table before walking a directory. non-utf-8 mount points are compared as bytes.
- during erasure linux also compares the mount id of each opened entry with its parent's when the kernel reports it. this catches bind mounts made during the walk even on the same filesystem. other bsds compare only device ids, so a bind mount there can be erased through its source.
- if the mount table cannot be read, every entry that is not a link is refused and reported.
- on windows, mount points and junctions count as links: they are removed as links, and their content is untouched. volume mount points have not been verified.

## hard links

a hard link is one more name for the same file data. overwriting the data through one name empties it under every other name too. a link is **internal** when every name of the file lies inside the tree being erased, and **external** when some name lies elsewhere. for example, with `-r /home/ann/proj`, a file named both `proj/a` and `proj/b` is internal, and one named both `proj/a` and `/home/ann/backup/a` is external: erasing `proj` would also empty `backup/a`.

- on unix the tool always runs as root, through sudo, and as root it refuses hard-linked files. a hard-linked file named as a target is refused with code 1, also with `--dry-run`:

  ```
  error: /home/ann/notes.txt has 1 other name (hard links)
    note: erasing the contents empties every name; as root this is done only when every name is inside the same erased tree
    help: add --i-know-what-i-am-doing to erase it anyway
  nothing was erased
  ```

  inside `-r`, an external link, or one the tool cannot prove internal, is kept with its tree and the run returns code 4. `--i-know-what-i-am-doing` overrides this with a warning.
- inside one recursive target, all names may be removed when an inventory taken through open descriptors finds as many selected names as the file's link count. excluded entries and mount boundaries do not count. the extra names are removed without overwriting the shared data; only the last name is overwritten, after checking the opened file's link count again. an inventory error stops that target before erasure. names spread across separate command-line targets do not qualify.
- the card says which kind it found: `2 files have other names inside this tree (hard links)`, or `1 file has other names outside this tree (hard links): kept without --i-know-what-i-am-doing`. with the override (or on windows, where the rule does not apply) the second row ends `emptied too` instead: the file is erased and its other names lose the content.
- the preview stays conservative: under root, hard links in a tree make the `--json` preview report the walk as incomplete (`coverage.complete: false`) even when the real erase later proves them internal. concurrent changes can cause a refusal or a partial erase; the link-count check and the writes are separate operations.
- on windows the link count is read and the summary lists hard-linked files, but root is never detected, so the refusal does not apply there.
- system trees are not scanned for hard links.

## special files

fifos, sockets and character devices are not regular files: they have no file contents to overwrite, and writing to one would reach a program or a device instead. they are refused when named:

```
error: pipe: not a regular file, directory or symbolic link
nothing was erased
```

found inside a tree, they are left in place with an error, and so is the directory that holds them. the card's details (`-v`) say `1 special entry (fifos, sockets, devices) is refused and kept with its directory`, and the `--json` counts and the log count them as `other`.

a block device given as a target switches the run to [device erase](devices.md): linux only; on macos and windows a device is refused by its name with code 1, with that system's own way to erase a drive. a symlink to a device is refused, except the links under `/dev/disk/` described there.
