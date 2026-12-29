# usage

start with `-n` to see what the erase would touch. if you want to keep the original online, [remove only the download](#cloud-copies) through the sync client. removing even a placeholder for an online-only file can delete that file on other devices. see [flags](reference.md#flags), [refusals](safety.md) and [what an overwrite can reach](guarantees-and-limits.md).

## invocation

every command, help and version included, starts with `sudo mudo apt opt gop stop remove` in that order. options and paths come after `remove`:

```sh
sudo mudo apt opt gop stop remove --help
sudo mudo apt opt gop stop remove --version
```

put [`free-space`](free-space.md) or [`check`](check.md) immediately after `remove`, before any flags. `vault` is reserved. if the first path after flags is one of these words, mudo stops with exit code 2. use `./check` or `-- check` to select the file.

the tool refuses to run unless sudo started it. this is a guard against running it by mistake, not an authentication or security boundary.

### unix

the tool must run as root, and sudo must have set `SUDO_USER`, `SUDO_UID` and `SUDO_GID`, which are checked against the account database. a shell started through sudo (`sudo -s`, `sudo -i`) keeps these variables and is accepted; a root login that did not go through sudo is refused.

two home directories are [protected](safety.md#protected-locations) from being erased as a whole: the home of the user who ran sudo, and the home the root process sees. and since every unix run is root, the [hard-link refusal](safety.md#hard-links), which is tied to root, always applies on unix.

if file names are sensitive, see [file names in logs and shell history](#file-names-in-logs-and-shell-history) before you type a path.

### windows

1. use windows 11 24h2 or later.
2. turn on uac and inline sudo: run `sudo config --enable normal` in an elevated console, or open settings > system > for developers, turn on sudo and choose inline.
3. from an elevated console, run `sudo mudo apt opt gop stop remove ...`.

the tool checks that the native system `sudo.exe` is among the processes that started it, also when a launcher sits in between, such as the node launcher npm installs. it refuses:

- an administrator console without sudo.
- a third-party sudo.
- a chain of parent processes it cannot verify. sudo started from a non-elevated console hands over through the usual uac prompt, and that handoff can lose the required parent; this is why step 3 says elevated.

use inline mode so the question and its answer share your terminal. mudo checks sudo's configuration when diagnosing a failed launch. a verified parent alone does not tell you which mode ran.

a refusal names the cause and the fix. review [microsoft's security considerations](https://learn.microsoft.com/en-us/windows/advanced-settings/sudo/#security-considerations) for inline sudo.

## what an erase does

each path you name on the command line, or through `--files-from`, is a target. a directory given with `-r` is one target, and what lies under it are its entries. for each file, the tool:

1. renames it, in its own directory, to a random hidden name: a dot and 16 hex digits, such as `.3f9a0c1d2e4b5a67`. this takes the original name out of sight.
2. overwrites its whole contents once with random data. this is the only pass: more passes add wear and reach nothing that one pass misses on flash, copy-on-write or compressed storage.
3. deletes it.

directories are removed after their contents. symlinks are removed without following them, so the file a link points to is not touched. entries that their owner cannot read or write are made accessible to the owner first, and get their permissions back if they are kept (left in place, see [trees](#trees)).

```sh
sudo mudo apt opt gop stop remove venom.exe                 # ask, then erase
sudo mudo apt opt gop stop remove -n venom.exe              # look first, change nothing
sudo mudo apt opt gop stop remove --read-back venom.exe     # ask, overwrite, compare, then delete
```

`--read-back` reads each file back after the overwrite and compares it with what was written. what a match proves, and what it does not, is in [guarantees and limits](guarantees-and-limits.md#what---read-back-proves).

- unix: after the rename, the tool checks that the hidden name is still the same file. a file that cannot be removed is refused before it is overwritten.
- windows: the rename and the delete go through the open file handle. on filesystems without posix delete, such as fat, the file goes when the handle closes. if the rename fails, the file is overwritten under its own name, and a file that cannot be deleted is found only after the overwrite.

## reading the screen

before anything is erased, the tool prints one preview screen for the whole run, called the card. it says what will be erased, where else the data may still live, whether an overwrite can reach the old data on this storage, and what the tool did not check. a dry run (`-n`) prints the card and stops. the confirmation question and `-y` print the same card first.

here is a whole run on a file that git tracks and an editor backed up. the user answers `y`:

```
  /home/ann/proj/.env  18 bytes

  copies of known kinds:
    git: tracked, in the history of /home/ann/proj and on a fetched remote
      → change exposed passwords or revoke tokens. clones may have a copy
    editor backup: /home/ann/proj/.env~
      → to erase it too:
        sudo mudo apt opt gop stop remove -- proj/.env 'proj/.env~'
  ? cannot tell if overwrite reaches old blocks: / does not report its disk type
  not checked: other clones and forks, earlier versions in free space, backup tools, swap

erase 1 file (18 bytes) anyway? [y/N/?] y
erased 1 file (18 bytes)
still there: git history, /home/ann/proj/.env~ (editor backup)
```

from the top:

1. **the targets**: each target with its size. a directory shows its counts too, such as `4 files, 2 directories, 1 link, 9 bytes`. up to three targets are listed, then `and N more`. `-n -v` lists every target. no flag lists every entry under `-r`, even with `--exclude`. if you need to verify every name, skip recursive mode. list only the files you want to erase in `paths.txt`, one per line, and run `sudo mudo apt opt gop stop remove -n -v --files-from paths.txt` without `-r`.
2. **fact rows**, marked `·` under a target (none in this sample): what the tool found out about the targets, up to two rows for the whole run. for a tree:

   ```
     /home/ann/old-project  4 files, 2 directories, 1 link, 9 bytes
       · kept by --exclude: notes.txt; old-project itself stays
       · 2 files have other names inside this tree (hard links)
   ```

   other rows name compressed files, or the fscrypt folder, luks container or (on windows) bitlocker virtual disk that holds the target. erasing one file leaves the container and its keys in place.
3. **copies of known kinds**: other places the same data may still exist, of the kinds the tool knows how to look for: git, editor backups, sync folders, cloud placeholders, shared blocks, snapshots and [linux trash entries and thumbnails](check.md#linux-trash-and-thumbnails). a `→` marks a suggested action. mudo never adds copies to the erase. an editor backup inside a selected tree goes with the tree unless excluded. to include the backup in the example, cancel the first prompt and run the suggested command from `/home/ann`. if you already erased the file, name just the backup. when nothing is found, the line says `no copies of known kinds found (git, editor backups, sync)`, naming the checks that gave a full answer, and adds `git: could not check (...)` when git gave none. finding none does not prove there are no other copies. every kind is described in [copies of known kinds](guarantees-and-limits.md#copies-of-known-kinds).
4. **the verdict line**: whether overwriting the file writes over the old physical blocks on this storage. a filesystem that writes in place puts the new bytes into the same disk blocks as the old ones. copy-on-write filesystems write elsewhere. an ssd can also redirect writes, so old data may survive ([by kind of storage](guarantees-and-limits.md#by-kind-of-storage)). the glyph tells you how to read the line:

   | glyph | example | meaning |
   | --- | --- | --- |
   | `·` | `overwrite writes in place: reported rotational, ext4`, or `removes the link only; /etc/hostname is not touched` | a neutral fact, not a promise |
   | `!` | `overwrite may miss old blocks: ssd, ext4`, or `overwrite will not reach old blocks: btrfs is copy-on-write` | a warning: old blocks may stay where the overwrite does not reach |
   | `?` | `cannot tell if overwrite reaches old blocks: / does not report its disk type` | the tool cannot tell |

   the card shows one verdict, the worst of the run; a link or a dataless macos file has no local contents to overwrite, so its verdict comes last. on windows, opening a plain offline file can download data before the overwrite. with several targets it adds how many paths that verdict covers and how many other verdicts there are: `... (2 paths), and 1 more (? lists them)`. no verdict ever says the data is gone. every verdict, including the ones for a link and a cloud placeholder, and what to do about it: [the verdict line](guarantees-and-limits.md#the-verdict-line).
5. **not checked**: two to four places this run did not or could not look at, with the checks that gave no answer first (`git (no answer)`). the details list every one, including places no run ever looks at. the order is in [copies of known kinds](guarantees-and-limits.md#copies-of-known-kinds).
6. **the question**: the action and its size. it says `anyway` here because copies were found. see [confirmation](#confirmation).
7. **the result**: the question again in the past tense, then `still there:` with copies to check. after a failure with linux trash or thumbnail matches, `copies to check (original paths):` gives their locations before the erase. check the error for a new name if restoration failed. a sync folder and a placeholder can refer to the same online file. mudo cannot confirm what the provider kept. other results:
   - a tree: `erased 1 directory (1,291 entries, 2.3 gib) in 11 s`.
   - when `--exclude` kept directories, entries are counted instead: `erased 3 of 4 entries; 1 directory kept because of --exclude`.
   - when some entries failed: `not finished:` and the counts, such as `not finished: erased 0 of 2 entries; kept 1 entry and the directory that holds it`.

what does not fit becomes `and N more (? lists them)` at the question, or `(-v lists them)` in a dry run or with `-y`; with `-v` the details follow, so it says `(listed below)`. paths and commands are never cut. the limit of each part is in [card layout](reference.md#card-layout).

### details

`?` at the question, or `-v`, adds the details under the card. for the file above:

```
  details
    /home/ann/proj/.env  18 bytes
    git: /home/ann/proj
      tracked: yes · in history: yes · on a fetched remote branch: yes
      → change exposed passwords or revoke tokens first. forks, clones, ci caches and the hosting service's cached views and pull request refs may keep them
      → latest change on fetched branches: git -C /home/ann/proj --literal-pathspecs log --remotes --oneline -1 -- .env
      → look for other leaks: gitleaks git /home/ann/proj
      → dropping it from history is your call; history is never rewritten here. in a fresh clone:
        git filter-repo --path .env --invert-paths
    editor backup: /home/ann/proj/.env~
      → to erase it too:
        sudo mudo apt opt gop stop remove -- proj/.env 'proj/.env~'
    ext4 at / · disk type not reported · no compression · encryption: none detected · lvm
    ? cannot tell if overwrite reaches old blocks: / does not report its disk type
    → what the disk reports: lsblk -d -o NAME,ROTA,TRAN,MODEL
    → earlier versions may remain. preview a free-space fill from a folder on this volume:
      sudo mudo apt opt gop stop remove free-space -n .
    not checked: other clones and forks; earlier versions in free space; backup tools; swap;
      renames and unreachable objects in git; editor history elsewhere; other thumbnails and
      application caches; desktop search indexes; sudo's log and shell history (the names you typed);
      attachments in mail and chat; the filesystem journal; the page cache; hibernation

    swap: memory, an open file's contents included, may be paged out to /swap.img (a file),
      /dev/zram0 (compressed in ram); no hibernation device set
```

on linux, use `findmnt -T /home/ann/proj/.env -no SOURCE` with your own path. find the source in `lsblk -o NAME,ROTA,TYPE,MOUNTPOINTS` and follow the tree up to its disks. `ROTA=1` means the disk reports spinning media and `0` means nonrotating. a virtual disk or adapter can hide the real medium. if the source is unclear, leave the disk type unknown.

the details list:

- every target.
- findings and suggestions. placeholders have a count per target, even with `-n -v`. look for [in icloud](https://support.apple.com/en-gb/guide/mac-help/mchlc994344b/mac) in finder or the [onedrive cloud icon](https://support.microsoft.com/en-us/onedrive/save-disk-space-with-onedrive-files-on-demand-for-windows) in explorer. deletion can sync even for a downloaded file. the details tell you where to check [cloud copies](#cloud-copies) for a sync folder and how to list [snapshots](#snapshots).
- a dim line per target with its filesystem, mount point, medium, compression and encryption.
- the verdict, with advice for that volume. you may see a disk report command, trim advice or a [free-space](free-space.md) preview. run the preview in a folder on the volume you want to check. `.` means the current folder.
- everything not checked.
- once for the run, where the system pages memory out, as it reports it: on linux each swap area from `/proc/swaps` (a file, a device, on dm-crypt, or zram in ram, which may write pages back to a disk) and the hibernation device in `/sys/power/resume`; on macos the swap in use and whether it is encrypted (`vm.swapusage`). mudo does not inspect the pages. even encrypted swap or swap in ram may hold your data while the system runs. on linux, `not checked` still lists swap.

what git cannot see: git is asked about the index (staged files), the history that its branches, tags, other refs and reflogs reach (git's own record of where branches pointed, which still holds an amended commit or an older stash), and the remote branches as of the last fetch. it does not see a file under an earlier name, objects that nothing reaches any more (such as an amended commit once its reflog entry expires, after 30 days by default, though `git gc` removes the object later), or other clones. for snapshots, btrfs checks the direct snapshots of the subvolume, and zfs the snapshots of the dataset that holds the target.

## before anything is erased

mudo checks every named path first. a [refusal at this stage](safety.md), including a failure to count a tree, stops the run before erasure with exit code 1. a known boundary such as the [depth limit](reference.md#depth-limit) stays outside the walk.

before creating the log or erasing anything, mudo checks the selected entries again, even with `-y`. if their names, identities, types or file sizes changed, it stops with exit code 4. run `-n` again to review the paths. a change or an error detected later can leave earlier files erased.

then every erase, with or without `-y`, `-n` or `--json`, gathers what the card needs. all of it is read-only:

- it counts each tree.
- on linux it looks for [trash entries and thumbnails](check.md#linux-trash-and-thumbnails) for each target left after it combines nested paths. when you give several names for one entry, the preview checks those names too. to check the files in a directory, run `check` on their individual paths before you erase it. a match identifies a path, even if the contents have changed.
- for a target inside a git work tree, it asks git about the index, the history and the fetched remote branches, for up to five seconds per repository and fifteen seconds for all repositories of the run. on unix, git runs as the user who ran sudo.
- once per volume, it reads the snapshots and the volume encryption: `tmutil` and `diskutil` on macos, one powershell query on windows, `btrfs` or `zfs` on a linux subvolume or dataset. each has a [time limit](reference.md#time-limits) of a few seconds, and gets paths as arguments, never through a shell.

the tool waits for these answers before it prints or writes anything. a query that fails, times out or prints too much leaves its answer unknown; the card lists it under `not checked:` (such as `btrfs snapshots (could not count)`), and the json output under `could_not_check`.

then the card is printed: on stdout for a dry run, on stderr before the question or the erase.

- `-n` (`--dry-run`) prints the card and `dry run: nothing was erased`, and changes nothing. with `-y` too, it is still a dry run. with `--log`, the card adds `--log is not written in a dry run`.
- with `-y`, the card is printed, then the erase runs, then the result. on unix the erase of a tree still starts by listing its [hard links](safety.md#hard-links). while the erase runs, a [progress bar](reference.md#progress) is drawn on a terminal, and the result takes its place.
- a tree whose every entry `--exclude` keeps prints `nothing to erase: every entry under <name> matches --exclude` instead of the card, also before a question and with `-y`, and ends with exit code 0.
- `--json` prints one [json object](reference.md#json-document) on stdout for every outcome, errors included, with each target's verdict, copies and what was not checked. with `-y` or `-n`, stderr then gets the errors only and no card; a question keeps its card on stderr.

### quiet and verbose

`-q` hides the spinner, the progress bar and the result line. errors, warnings, notes, and the `not finished:` or `interrupted:` line of a run that did not finish, still print. what else stays:

| run | printed |
| --- | --- |
| `-q -n` | the whole card and `dry run: nothing was erased` |
| `-q` with a question | the card and the question |
| `-q -y` | no card: errors, a `warning: <path>: still there: ...` per target whose copies are left, and one `not checked:` line for the whole run |

`-v` adds the [details](#details) to the card. during the erase it also prints the pass line (`pass 1/1: random`) before each file is written, and names each entry once it is done: `erased <path> (<size>)` for a file, `removed <path>` for a directory or a link.

`--log FILE` writes a json line for every object handled and the verdict of each target; see [recipes](#recipes).

### colors

on a terminal the question is bold, `!`, `?` and the labels that ask for attention (such as `still there:`) are yellow, `error:` is red, `help:` and commands to copy are cyan, and the facts in the details are dim. stdout and stderr are decided apart, so `-n ... | less` keeps color only on the stream that is still a terminal.

`--color auto|always|never` wins over everything else, and it is the one color control that always reaches the tool: sudo's default `env_reset` drops `NO_COLOR`, `FORCE_COLOR`, `CLICOLOR` and `CLICOLOR_FORCE` unless sudoers keeps them. `--color always` colors a pipe too, but there the glyphs stay ascii (`-` for `·`, `->` for `→`) and lines are not wrapped. json and logs are never colored. the full rules: [colors and glyphs](reference.md#colors-and-glyphs).

### accessibility

for a screen reader on unix, try `TERM=dumb sudo mudo apt opt gop stop remove -n --color never file`. `TERM=dumb` turns off animation and uses ascii for symbols. `--color never` turns off color even when another setting forces it. add [`-q`](#quiet-and-verbose) to hide progress updates and the success line. a dry run still prints the card.

## confirmation

the confirmation question is the last line of the card. it names the action and its size: `erase 1 file (2.1 mib)? [y/N/?]`, `erase 3 files and 1 directory (1,295 entries, 2.4 gib)? [y/N/?]`.

- `y` or `yes`, in any case, erases.
- `?` prints the [details](#details) and asks again.
- anything else prints `nothing was erased` and ends the run with exit code 3.
- end of input (ctrl+d) prints `nothing was erased (no answer)`, also exit code 3.

when a copy tied to a target was found (git, editor backups, sync folders, cloud placeholders, shared blocks, matching trash entries or thumbnails), the question says `anyway`: `erase 1 file (312 bytes) anyway? [y/N/?]`. snapshots, the verdict and checks that gave no answer never add it: on macos and windows almost every run would say `anyway`, and the word would stop meaning anything.

the question is asked only when stdin and stderr are both terminals. an answer is never read from a pipe, and a question is never asked where nobody sees it (`2>/dev/null`). otherwise a run without `-y` or `-n` stops before it looks at the paths, with exit code 2:

```
error: cannot ask the question: stdin or stderr is not a terminal
  help: add -y to erase without a question, or -n to only look
```

### typed confirmation

a run of more than 1000 entries or 10 gib in all, with or without `-r`, does not accept `y`. you type something instead, once, so that a reflexive `y` cannot erase something big:

- one target whose name is printable ascii without spaces at either end, except for `?`, `y`, `yes`, `n` and `no` in any letter case: its name, as in this question for a directory named `2023`: `erase 1 directory (1,291 entries, 2.3 gib)? type 2023 to confirm [?]:`.
- several targets, a reserved answer or any other name that cannot be typed as shown: the entry count of the whole run, as in `type 1,295 to confirm [?]:`. the commas may be left out. the count confirms the whole run.
- `?` prints the details and asks again. trailing spaces do not matter, and on windows neither does case; the exact rules are in [typed confirmation](reference.md#typed-confirmation).
- end of input, or a wrong answer (`the name did not match; nothing was erased`, `the number did not match; nothing was erased`), ends the run with exit code 3.

### skipping questions

`-y` or `--yes` skips the confirmation question, including typed confirmation for large runs. `-f` and `--force` do the same. by default, mudo still prints the card and warnings. `-y` never lifts a [refusal](safety.md). to erase a [device](devices.md), you must still type its exact path.

on [windows](#locked-files-on-windows), `-y` never schedules deletion at reboot. it closes programs without asking only if you also pass `--kill-holders`. you can lose unsaved work.

## trees

a directory needs `-r`. the tool walks it depth-first and erases the contents before the directory. every object the walk meets (file, directory, link or special file) is an entry; counts such as `1,291 entries` count these.

some entries are kept, that is, left in place:

- `--exclude <glob>` skips matching entries. matching is case sensitive. on windows, both `/` and `\` separate path components. the directories that hold them are kept, and the run still ends with exit code 0. a warning names each directory that holds excluded entries: `kept DIR: N entries excluded by --exclude`. rules: [exclude globs](reference.md#exclude-globs).
- a mount point or another filesystem inside the tree is skipped and reported, the directory that holds it is kept, and the run ends with exit code 4. see [mount points](safety.md#mount-points).
- a directory whose parent cannot be modified is not removed: its contents are erased first, then the error is reported for the directory.

a path given twice is erased once. on linux and macos this also holds for another spelling of the same path, such as `a/../a.txt`, and a path inside a directory given with `-r` is erased with that directory, so a list from `find dir` counts each entry once:

```
$ find dir -print0 | sudo mudo apt opt gop stop remove -y -r -0 --files-from -
note: 4 paths read from stdin
note: dir/sub and 2 more paths are inside other targets and are erased with them
```

an explicit path stays a target even when `--exclude` skips it inside a directory. on unix, naming a [hard link](safety.md#hard-links) separately makes mudo refuse the run by default, even if you also name its directory. to let mudo check that every name lies inside the tree, pass just the directory with `-r`.

## recipes

### file names in logs and shell history

on unix, let `find` send matching paths through a pipe. this keeps the individual names out of the command your shell saves and the arguments sudo logs. the directory and pattern you type still appear in shell history. preview the matches first with `-n`.

```sh
find build -type f -name '*.tmp' -print0 | sudo mudo apt opt gop stop remove -n -0 --files-from -
```

`-print0` and `-0` keep names with newlines intact. add `-v` to see every target. for totals alone, append `--json | jq .totals`.

the list uses stdin, so mudo cannot ask for confirmation. replacing `-n` with `-y` erases the files that match when `find` runs again. the matches can change after the preview.

even a dry run can leave names in logs. sudo's [`log_input`](https://manpages.ubuntu.com/manpages/noble/man5/sudoers.5.html#i-o-logging) can record the pipe and `log_output` can record the preview. sudo can send both to a remote `sudo_logsrvd` server. on linux, `auditd` can record paths when programs access files.

### recording an erase

to keep a record of what was erased, add `--log`.

```sh
sudo mudo apt opt gop stop remove -r --log erase.jsonl build/
```

the log records what happened to each object and the verdict of each target ([log format](reference.md#log-format)). the file must not exist yet and must not lie inside what you erase. it holds file names, not contents, and on unix it is created with mode 0600. put the log in a directory you own to read it without sudo. after a crash on linux or macos, look for a `started` record without a later `entry` with the same `path` and check its `hidden` path. a log is a record of what the tool did, not proof that the data is unrecoverable.

for the unused space of a volume, see [free-space](free-space.md).

### snapshots

mudo counts snapshots and leaves them alone. a count cannot tell you which ones contain your file. start with the listing command in the [details](#details). deleting a snapshot removes a rollback point for every file it covers. an incremental backup can fail if it needs that snapshot as a starting point. check your backup settings first. deletion does not overwrite the old blocks.

look for the same relative path inside a mounted btrfs snapshot or under [`.zfs/snapshot/<name>`](https://openzfs.github.io/openzfs-docs/man/master/8/zfs-snapshot.8.html) at the root of a zfs dataset. on windows, check the folder's [previous versions](https://support.microsoft.com/en-gb/windows/experience/backup-recovery/backup-and-restore-with-file-history) if available. the list may omit shadow copies. keep any snapshot you cannot identify.

- on [zfs](https://openzfs.github.io/openzfs-docs/man/master/8/zfs-destroy.8.html), preview with `zfs destroy -nv pool/data@snap`. replace `pool/data@snap` with one full name from `zfs list -t snapshot`. check that the preview lists only that snapshot. changing `-nv` to `-v` deletes it. omitting the `@snap` part targets the whole dataset.
- on [btrfs](https://btrfs.readthedocs.io/en/latest/btrfs-subvolume.html), run `sudo btrfs subvolume show PATH` on the snapshot and the original. for a direct snapshot, its parent uuid matches the original's uuid. `sudo btrfs subvolume delete PATH` has no dry run and can delete the original if you give its path.
- on [windows](https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/vssadmin-delete-shadows), run `vssadmin list shadows /for=C:` in an elevated command prompt for drive `C:`. check the original volume and creation time. `vssadmin delete shadows /for=C: /shadow={id}` deletes one client-accessible copy without a dry run. use the exact shadow copy id in braces. the shadow copy set has a different id.
- on macos, [time machine](https://support.apple.com/en-us/102154) can keep older versions both in local snapshots and on the backup disk. check both.

### cloud copies

to keep the original online, first confirm the upload has finished. in finder, control-click the file in icloud drive and choose [remove download](https://support.apple.com/en-ie/guide/mac-help/mchl1a02d711/27/mac/27). for onedrive in windows, right-click the file in explorer and choose [free up space](https://support.microsoft.com/en-us/onedrive/save-disk-space-with-onedrive-files-on-demand-for-windows). in dropbox, right-click the file and choose [make online-only](https://help.dropbox.com/sync/make-files-online-only). these controls do not guarantee that the old blocks are gone.

deleting a file in a sync folder can delete it on other devices. the provider can still keep earlier versions and deleted files. mudo does not check your account.

| provider | earlier versions | deleted files |
| --- | --- | --- |
| box | [version history](https://support.box.com/hc/en-us/articles/360043697054-Accessing-Version-History) | [trash](https://support.box.com/hc/en-us/articles/360044196093-Managing-Trash) |
| dropbox | [version history](https://help.dropbox.com/delete-restore/version-history-overview) | [deleted files](https://help.dropbox.com/delete-restore/delete-files) |
| google drive | [file versions](https://support.google.com/drive/answer/2409045?hl=en) | [trash](https://support.google.com/drive/answer/2375102?hl=en) |
| icloud drive | [pages documents](https://support.apple.com/guide/pages-icloud/restore-earlier-versions-gilc269af9ca/icloud) | [recently deleted](https://support.apple.com/guide/icloud/permanently-remove-deleted-files-mm9cf51c51f4/icloud) |
| nextcloud | [versions](https://docs.nextcloud.com/server/stable/user_manual/en/files/version_control.html) | [deleted files](https://docs.nextcloud.com/server/stable/user_manual/en/files/deleted_file_management.html) |
| onedrive | [version history](https://support.microsoft.com/en-us/onedrive/restore-a-previous-version-of-a-file-stored-in-onedrive) | [recycle bin](https://support.microsoft.com/en-us/onedrive/delete-files-or-folders-in-onedrive) |
| owncloud server | [versions](https://doc.owncloud.com/server/11.1/classic_ui/files/version_control.html) | [deleted files](https://doc.owncloud.com/server/11.1/classic_ui/files/deleted_file_management.html) |

for [syncthing](https://docs.syncthing.net/users/versioning.html), check the folder's versioning settings on each device.

## in scripts

cron and ci have no terminal, so they need `-y`; without it the run stops with exit code 2 before it looks at the paths. with `-y`, `-q` leaves out the card, the progress and the result line; errors, warnings (such as the copies left) and the `not checked:` line still print. branch on the exit code:

```sh
sudo mudo apt opt gop stop remove -q -y -r /srv/scratch/old-run
case $? in
  0) echo erased ;;
  1|2|3) echo "stopped, nothing was changed" ;;
  4) echo "not everything was erased" ;;
  *) echo "failed" ;;
esac
```

`check` erases nothing and needs no `-y`. it adds exit codes 5 (a copy was found) and 6 (some check gave no full answer); see [check](check.md#exit-codes).

every code and format: [reference](reference.md).

## interrupts

what ctrl+c does depends on how far the run got:

| when | what happens | exit code |
| --- | --- | --- |
| while the tool counts and checks, before the card | the process ends at once; nothing is erased | none of its own: the signal ends the process |
| at the question (with `-y`, just before the erase) | a new line, then `nothing was erased` | 3 |
| during the erase | the run stops at the next write; see below | 4, or 3 if nothing was changed yet |
| a second time, during the erase | the run quits at once | 130 |

at the question, sigterm and sighup count as ctrl+c; on windows so do ctrl+break and closing the console. the signal is checked after the answer is read, so a signal that arrived before the first change wins over a typed `y`.

during an erase, the first ctrl+c, sigterm or sighup (a closing terminal) stops the write loops at the next write:

- mudo tries to restore the file's name. if another file took that name, check the reported path of the original. even with its name restored, the file may be partly overwritten. only trust its contents after comparing them with a known good copy or checksum.
- the progress bar disappears. `interrupted:` gives the counts and names the file if a write was in progress.
- review the remaining paths with `-n`. a path from the previous command can now name a new file. choose a new `--log` path for another run.
- paths not reached are not touched, and the run ends with exit code 4. when the signal comes on a later path, the `interrupted:` line names that path and says the paths after it are untouched.
- before any change or failure, an interrupt gives exit code 3 even when earlier targets were entirely excluded. on unix this includes the hard link inventory.
- closing the console window on windows waits up to four seconds for this stop.

a second signal exits at once with code 130. a kill or power loss can also leave a partially overwritten file under a hidden name. on linux and macos, check the name printed at exit or the `hidden` path in an unfinished `started` record in the [log](reference.md#log-format). use `ls -a` to inspect the directory. windows has no `started` records. check the last error for a path and use `Get-ChildItem -Force` in the original directory. if the log and messages do not identify a file, leave it alone. a random name cannot establish that it came from this run.

## locked files on windows

`--kill-holders` can close programs when windows reports a sharing or lock violation. an access denied error alone does not trigger a shutdown.

- the tool lists the holders and asks before closing them, unless `-y` is given.
- it asks the windows restart manager to shut them down, and forces it when they do not close (`RmForceShutdown`), so services among them are stopped too.
- just before closing, it lists the holders again. if a program that was not shown in the question now holds the file, nothing is closed, the file is kept and the run ends with exit code 4. a listed program is recognized by its process identity, so a reused process id counts as not shown; a listed program that has exited meanwhile does not matter. this check and the closing are separate steps, so a program that opens the file in between can be closed too.
- if the question is declined or gets no answer, the file is kept and the run stops as on an interrupt: nothing after it is touched, and the exit code is 3 when nothing was changed yet, otherwise 4.
- after the holders close, mudo checks the file again. if its identity, size or modification time changed, mudo stops before overwriting it.

if the file still cannot be deleted after its contents are erased, the tool asks whether to delete it at the next reboot. with `-y` nothing is scheduled, the file stays and the run goes on. a declined question also leaves it in place and stops the run as on an interrupt. both end with exit code 4, since the contents are already erased.

ctrl+c during either windows question ends the wait for input and stops before closing holders or scheduling the deletion. an interrupt seen after an answer also prevents the action, but the signal and the action are not one atomic step.

`--kill-holders` outside windows is an argument error (exit code 2). the lock handling has been tested in a windows 11 virtual machine, not on real windows hardware; see [what is not verified](guarantees-and-limits.md#what-is-not-verified).
