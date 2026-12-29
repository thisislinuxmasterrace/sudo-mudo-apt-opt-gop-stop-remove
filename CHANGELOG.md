# changelog

all notable changes are listed here. the format follows [keep a changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [semantic versioning](https://semver.org/).

## [Unreleased]

0.3.0 and 0.4.0 were never released, so this section lists every change since 0.2.1. the interface is new: scripts written for 0.2.1 need the changes under "upgrading from 0.2.1". nothing needs a data migration.

### upgrading from 0.2.1

- `-f`/`--force` is now `-y`/`--yes`; the old names still work. `-y` skips the question, never a refusal, and still prints the card; `-q -y` prints none.
- `-n` is now `--dry-run`. `-n <N>`/`--passes <N>` and `--zero` are gone: every erase writes one pass of random data.
- `--verify` is now `--read-back`.
- `--explain` is gone: every card shows the verdict and the copies, and `-n -v` adds the details.
- `--wipe-free <dir>` is now `free-space <dir>`. it takes `--json` and `--log`; `--i-know-what-i-am-doing` no longer lifts its refusal of protected locations and is an argument error there.
- each removed option stops with exit code 2, before any path is checked, and says what replaced it or why it is gone.
- `check`, `free-space` and `vault` right after `remove` are mode words; a file with such a name is written `./check` or after `--`.
- a run that would ask its question needs stdin and stderr on a terminal, and an answer is never read from a pipe. otherwise add `-y` or `-n`, or the run stops with exit code 2 before it looks at the paths.
- exit codes have one meaning each: 1 stopped with nothing changed, 2 bad usage, 3 not confirmed with nothing changed, 4 not finished with something changed; 5 and 6 come only from `check`. a device run without a terminal is now 2 instead of 3, a free-space fill that wrote nothing 1 instead of 4, and a signal at the question 3 instead of ending the process.
- `--json` no longer needs `--dry-run` and prints one document with `schema_version: 2` for every outcome except `--help` and exit code 130, devices included; the 0.2.1 dry-run object is gone.
- `--log` records have `schema_version: 2`; docs/reference.md says how a reader of version 1 moves to it.
- messages start with `error:`, `warning:`, `note:` or `help:` instead of `mudo:`, and `--version` prints `sudo mudo apt opt gop stop remove 0.5.0` instead of `mudo <version>`.
- an empty `NO_COLOR` no longer turns color off; `--color never` does.

### added

- each release archive has a cyclonedx dependency list. a [build attestation](docs/distribution.md#verify-a-release-archive) covers the archives, checksums and dependency lists. archive contents have fixed order, permissions and timestamps for repeatable packaging with the same inputs and compression tools.
- one card before every file or tree erase, the same screen for `-n`, the question and `-y`. per run it names up to three targets with their counts and size, up to two facts (what `--exclude` keeps, hard links, compressed files, an fscrypt folder or luks container), up to three kinds of nearby copies with one action each (git index, history and fetched remote branches, editor backups with the command that erases them too, sync folders, cloud placeholders, snapshots), one verdict line about overwriting in place on this storage, and `not checked:` with two to four places. paths and commands are never cut; lines wrap only on a terminal, at its width.
- `?` at the question and `-v` add the details: every target, every copy with its exact commands (rotate a secret, `git log --remotes`, `gitleaks`, `git filter-repo` as the reader's call; history is never rewritten here; snapshot listings for the target's own filesystem), a dim line of volume facts per target, what reaches the old blocks there (trim, the free-space erase, the disk report), and everything not checked, the places no run ever looks at included.
- `check <path>...` reports the copies of known kinds of each path and erases nothing: per path its copies or the detectors that found none, then `not checked:` and `found:`, `none found:` or `not fully checked:`. in a tree it also finds editor backups next to their files from the directory listings it walks. exit code 5 when a copy of a kind in `--fail-on` was found (default `git,editor_backup,sync,cloud,shared_blocks`; `snapshots` only when named), 0 when the selected detectors answered and found no such copy, 6 when no such copy was found and a required check gave no full answer (unreadable entries; with `git` named, git timed out or could not read the repository, or a shallow clone; missing cloud attributes on windows or an unreadable block map when selected. with `snapshots` named, a snapshot probe without an answer). `-q` prints one line per copy that counts, `--json` the document with `mode: "check"` and `fail_on`. it needs no terminal and reads a list only from stdin (`--files-from -`; a list file is exit code 2, since root would read it). it refuses `-y`, `-f`, `-n`, `--log`, `--read-back`, `--i-know-what-i-am-doing` and `--kill-holders` with exit code 2, and in every mode a first argument that is a mode word followed by whitespace (`'check x'`), which sudoers matches as `check *`, so a sudoers line for `check` never leads to an erase. docs/check.md has pre-commit and ci recipes.
- `--color auto|always|never` in every mode. it wins over `NO_COLOR`, `FORCE_COLOR`, `CLICOLOR` and `CLICOLOR_FORCE`, which are now read too when sudo passes them on; an empty `NO_COLOR` no longer turns color off. stdout and stderr are decided apart.
- after the erase, `still there:` names the copies it left. with `-q -y` they are warnings, followed by one `not checked:` line for the run.
- the json document names the key behind a target under `facts.key`: on linux the fscrypt folder that shares the target's key, with whether the key is present, and a luks container file opened through a loop device, with its mapping, its mount and the sync folder and snapshots where the file lives. finding it only reads: two read-only ioctls, sysfs, and for a container file on btrfs or zfs the bounded snapshot probe that `copies[]` already uses; nothing is written or destroyed. on windows a file or folder on a bitlocker volume inside a mounted vhd or vhdx file gets `container.kind` `bitlocker_vhdx` and a card line; the file itself is not named. macos reports none yet.
- macos and windows: a disk that diskutil reports as solid state, or an nvme bus under every disk of a windows volume, counts as flash in the verdict. a windows seek penalty report is not used.
- macos and windows: the card and the json document name the local snapshots or shadow copies of the target's volume, and the verdict names filevault or bitlocker when it is reported on (json `facts.protection`).
- the details give trim advice for flash storage: `fstrim -v <mount>` on linux, chosen from the mount's discard option and the device's discard support, and the macos and windows equivalents.
- cloud placeholders (macos dataless files, windows files marked offline or recall on access) are a `cloud` copy in the card and the json document.
- linux, on xfs and ocfs2: a file that shares blocks with another file, such as a copy made with `cp --reflink` (the default of `cp` since coreutils 9.0), is a `shared_blocks` copy in the card, `check` and the json document: another file may keep the bytes in those blocks. the block map cannot identify the other file or tell whether the entire file matches. the walk reads each file's block map, read-only, never its contents. `shared_blocks` is in the default `check --fail-on` set.
- aur package `sudo-mudo-apt-opt-gop-stop-remove-bin` and a winget manifest, for stable versions.

### changed

- `--json` works in every run and prints one json document on stdout for every outcome except `--help` and exit code 130: a dry run, a finished, incomplete or interrupted erase, a declined question, a refused path, a usage error, a missing sudo, `--version`, `free-space` and device runs. it no longer needs `--dry-run`. the document has `schema_version: 2`, `mode`, `dry_run`, `outcome`, `exit_code`, one `targets[]` item per target with its counts, coverage, a `verdict` with a `level` and `causes`, the volume `facts`, `copies[]` of known kinds, `not_checked` and `could_not_check` codes and, after the erase, a `result`, then `totals` and `errors[]` with stable codes. the 0.2.1 dry-run object (`schema_version: 1` with `paths`, `passes`, flat counts and per-entry `assessments`) is gone. readers ignore unknown fields and treat an unknown `verdict.level` as `unknown`.
- unix logs in a directory you own now belong to you, so you can read them without sudo. logs in other directories stay with root.
- the `--log` file has `schema_version: 2` and these kinds of records: `start` (time, a random `run_id`, the version, the mode, `read_back` and the paths), a `target` record before the entries of each target with the same fields as the json document's target (counts, coverage, `verdict`, `facts`, `copies`, `not_checked`, `could_not_check`), one `entry` per object and `end` with the `outcome`, the `exit_code` and the counts. on linux and macos a `started` record with the file's `path` and its `hidden` path in the resolved directory comes before each file's overwrite, so a killed run's log says where the partly overwritten file is; a file whose `started` record cannot be written gets its name back untouched. an entry has `result` `erased`, `removed`, `kept`, `skipped`, `refused` or `failed`, `overwritten` (`true`, `false`, or `null` when the write may have stopped part way) instead of `passes`, `read_back` (`match`, `mismatch` or `null`), on windows `name_removal: "at_reboot"` for a name removed at the next reboot, and a `detail` code instead of a text. the per-entry `verdict`, `reasons` and `facts` are gone: the target is assessed once, so `--log` also runs the git and snapshot queries of `--json`, and on windows an erase no longer reads the filesystem and volume facts of every entry. a directory kept because an entry inside it failed records `kept` with `holds_failed`, and an `end` record that cannot be written ends a finished run with exit code 4. a missing `end` can mean a crash, an abrupt stop or a log write failure, even after the erase finished. a log that cannot take its `start` record after the answer is removed and the run stops with exit code 1, nothing changed; so does a log that cannot take the first target's record, which keeps its `start`.
- with `--json` and `-f` or `--dry-run`, stderr gets the errors only; a question and its screen stay on stderr, and the document follows the work. the human error lines are the same as without `--json`.
- a question is asked only when stdin and stderr are both terminals, and an answer is never read from a pipe. without them, a run without `-f` or `--dry-run` stops before it looks at the paths: `error: cannot ask the question: stdin or stderr is not a terminal`, exit code 2. a device run without a terminal also ends with 2 instead of 3.
- the interrupt handlers are installed before the question. ctrl+c, sigterm or sighup there (on windows ctrl+c, ctrl+break or closing the console) prints `nothing was erased` and exits with 3 instead of ending the process at once. a signal that arrives before the first change wins over a typed `y`.
- a declined question prints `nothing was erased`, end of input `nothing was erased (no answer)` and a wrong name `the name did not match; nothing was erased`, instead of `aborted, nothing was erased.`
- every exit code has one meaning: 1 stopped with nothing changed, 2 bad usage found before any change, 3 not confirmed with nothing changed, 4 not finished with something changed. every usage error is found before the paths are checked.
- every file or tree erase reads the snapshots and the volume encryption of each target volume: once per volume, while the tree is counted, and before anything is printed or written. a plain run on macos or windows can take a few seconds longer (powershell up to eight).
- windows: the shadow copies and bitlocker are read by one powershell process for every volume. it runs in a hidden console, so it never draws on the terminal, and counts only the shadow copies of the target volumes, so many shadow copies elsewhere on the machine do not make the count fail.
- linux: a filesystem on a partition of a loop device (such as `/dev/loop0p1`) counts as that loop device, like a filesystem on the loop device itself: its verdict gets the `device_layer` cause, and a luks mapping on it is a `luks_container`.
- linux: the json document lists the direct snapshots of a btrfs subvolume (`scope` `subvolume`) and the snapshots of a zfs dataset (`scope` `dataset`) under `copies`, and `btrfs_snapshots` or `zfs_snapshots` under `could_not_check` when the count failed.
- the json `copies` are found by one pass per target. a `git` copy is listed only when git tracks the path, holds it only in the index, or has it in its history, with `tracked`, `staged`, `in_history`, `remote` (`seen`, `not_seen` or `unknown`: whether a fetched remote branch has it) and for a tree `files`, the number of its paths that are tracked or in the history; a path inside a work tree alone is no longer a copy. a tree that holds a repository's `.git` directory lists it with `erased_with_target`, and so are its linked work trees and submodules whose history is inside that `.git`; a `.git` that `--exclude` keeps no longer counts as erased. git gets five seconds per repository for the run; a timeout gives `could_not_check: git`, a shallow clone `git_history_shallow`, and a work tree that git cannot answer for (git missing or failing, a repository of another user) `git_unavailable`. work tree roots are real paths: a target reached through a linked directory or `..` is found in its work tree. the card, `--log` and `check` use the same pass as the json document.
- git history searches walk the full history, so a file that a merged side branch added and removed is found. git queries refuse every transport, so a partial clone never fetches, and a query that runs out of time is stopped with everything it started.
- an `editor_backup` copy in the json document is a non-empty regular file; links, empty files and the emacs lock `.#name` are left out.
- a `sync` copy has a `provider` (`dropbox`, `onedrive`, `google_drive`, `icloud_drive`, `nextcloud`, `owncloud`, `syncthing`, `box`, `unknown`). the macos `~/Library/CloudStorage` folders (onedrive, google drive and its `My Drive`, dropbox, box and others), the folders of `~/Library/Mobile Documents`, `iCloudDrive` and a google drive letter's `My Drive` are now sync folders; syncthing folders inside a tree are listed too.
- a snapshot query that times out or prints more than 64 kib is a check that could not run (`could_not_check`). a tool that keeps printing is stopped at the limit instead of at its timeout.
- windows: a declined lock-holder or reboot-deletion question stops the run like an interrupt. the file is kept, nothing after it is touched, and the exit code is 3 when nothing was changed yet, otherwise 4. an interrupt before anything is changed ends with 3 also after the erase has started.
- every file, tree, device and free-space erase writes one pass of random data. `-v` prints `pass 1/1: random`.
- `-n` is now `--dry-run`, and `-n` with `-y` is a dry run without an error. in `-n 3 file`, `3` is a path now: when it does not exist, the error adds `note: -n now means --dry-run; --passes was removed in 0.5`. the note also follows the errors for `-n 3 /dev/sdb` (devices mixed with files) and the extra argument of `free-space -n 3 <dir>`.
- `-f`/`--force` is now `-y`/`--yes`; `-f` and `--force` still work, and `--help` shows them as `same as -y`. it skips the question, never a refusal. messages that named `-f` and `--dry-run` name `-y` and `-n`.
- `--verify` is now `--read-back`: it reads the bytes back, it does not prove that old copies are gone. a mismatch reads `read-back found different bytes`. after a successful run `read back: N files matched` follows the result, with `, most likely from the cache, not the disk` on macos and windows, and the json `read_back` result has `cache_dropped` (true only when linux reports a match or mismatch. the kernel may ignore the cache request). `--verify` stops with exit code 2, `error: --verify was renamed in 0.5` and `help: --read-back`.
- the question names the action and its size, `erase 1 file (2.1 mib)? [y/N/?]`, and says `anyway` when a copy tied to a target was found (git, an editor backup, a sync folder, cloud placeholders); snapshots and the verdict never do. above 1000 entries or 10 gib for the whole run, with or without `-r`, it asks for the name of the one target or, with several targets, the entry count of the run (commas optional), one try, compared in unicode normalization form c and on windows without case. the separate `continue?` question is gone.
- the confirmation names three targets and counts the rest (`and N more (? lists them)`) instead of listing twenty.
- `-y` prints the card, then erases. every run counts the trees, also with `-y`. `-q -y` prints no card.
- the general note `overwriting is best effort ... see --explain`, the storage and placeholder warnings and the `--read-back` note before an erase are gone: the card's verdict, copies and `not checked:` say it for these paths, and `--help` keeps the rest. `note: --log is not written by --dry-run` is the card line `--log is not written in a dry run`.
- the refusals of a file or tree erase use the `error:` / `note:` / `help:` shape, name the target by its absolute path and end with `nothing was erased`: `/etc is a protected system path` with `help: add --i-know-what-i-am-doing to erase it anyway`, `<path> is a directory` with the command with `-r`, `/ is a filesystem root`, `<path> has N other names (hard links)`, `<path> is a mount point (another filesystem starts here)` with the free-space command. the json `errors[].message` and `help` of these refusals follow. other erase errors print `error:` instead of the program name.
- `nothing was erased` and the other lines after a question are printed without color, and every question is bold.
- `free-space` (before 0.5 `--wipe-free`) shows a card like an erase: the directory and its free space, the filesystem and where it lives with the blocks reserved for root, that the volume stays full, the snapshots that hold blocks, the verdict about the fill by the same levels (`the fill writes free blocks in place`, `the fill may miss old blocks: ssd keeps spare blocks it does not expose`, `the fill will not reach old blocks: apfs is copy-on-write`, `cannot tell if the fill reaches old blocks`) and `not checked:`. the question is `erase the free space of <dir> (<size>)? [y/N/?]`; `?` and `-v` add the details: what the fill reaches on that volume and what to do about the rest. the storage and flash warnings and the `summary` and `risks` sections of the free-space run are gone. it takes `-n`, `-y`, `-v`, `-q`, `--json`, `--log` and `--color`; an option of erasing paths (`-r`, `--exclude`, `--files-from`, `-0`, `--read-back`, `--i-know-what-i-am-doing`, `--kill-holders`) is exit code 2, so protected locations stay refused. a fill that wrote nothing ends with exit code 1, nothing changed, instead of 4.
- linux device runs show a card before the typed path: the device, its model, serial and partitions, the verdict about overwriting in place, and the other ways to erase a whole disk (nwipe or a booted shredos, the drive's own sanitize, format or security erase for nvme and sata ssds, named with read-only commands to check support), that blkdiscard and trim are not an erase, and `not checked:`. `?` and `-v` add the details. nothing but the overwrite is run. the refusals use the `error:` / `note:` / `help:` shape and end with `nothing was erased`, and `--json` prints the document with `mode: "device"` (it was exit code 1). on macos and windows a device path names that system's own way to erase a drive, with the macs it works on and microsoft's own caveat (on windows also diskpart's `clean all` for a disk that windows does not run from), and says each way destroys everything on the whole drive and cannot be undone.
- one progress bar for the whole erase, fill or device write on a terminal, after a spinner while the targets and copies are checked; without a terminal a run longer than ten seconds prints a `progress:` line at each tenth. the run ends with one result line (`erased 1 directory (1,291 entries, 2.3 gib) in 11 s`, or `not finished: ...` with what was kept); windows says `erased` instead of `processed`. the first signal prints `stopping:` and what happens to the current file, then `interrupted:` with what was erased and kept; a second signal prints `quit at once: ...` and exits with 130; on linux and macos, while a file is being written, the line names the hidden name the file stays under.
- the program names itself `sudo mudo apt opt gop stop remove` in `--version`, usage lines, `help:` commands and the man page's footer; the executable is still `mudo`. messages start with `error:`, `warning:`, `note:` or `help:` instead of `mudo:`. a wrong command word gets `all five words are required, in this order`.
- windows: a refused launch names the cause (native sudo not installed, off, in new-window or input-disabled mode, or no native `sudo.exe` parent) and, when a sudo setting is the cause, `sudo config --enable normal`.
- macos: a dataless file loses only its name. nothing is downloaded or overwritten locally. deletion may sync to other devices. the card no longer opens such files. windows names a refused reparse point with a placeholder flag as a cloud or offline placeholder. `path_copies` reports when windows cannot check git, editor backups and sync folders safely. `check` returns 6 if you select any of those checks and no selected copy counts.
- overlay without `redirect_dir=on`: an emptied directory from a lower layer is removed by name after an identity check, so a nested tree no longer fails with exit code 4. the lower layer keeps its data, as before.
- `--files-from` drops one `\r` at the end of every line, the last one included, as before; the help now says so and points to `-0` for names that end in `\r` or contain a newline.
- one failure reads `1 entry could not be erased`.
- device runs check every member device of a btrfs filesystem that holds the `--log` file; a member on the device being erased refuses the log.
- terminal colors follow the kind of message, not its text: a file name can no longer change a line's color, and `(os error N)` inside a name is no longer cut.
- `free-space` treats a reached disk quota and a failed flush as errors (exit code 4) instead of a full volume.
- named free-space fill files (macos, linux without `O_TMPFILE`) are created in a private `.fill-*` directory that is removed at once; a kill in between can leave that directory. a failed cleanup is reported.
- device runs refuse a `--log` whose filesystem is not on a plain disk or partition, which now includes loop and other virtual devices. a `/dev/disk/` link that cannot be resolved is refused instead of being removed as a link.

### removed

- `--explain`: every card shows the verdict and the copies, and `-n -v` gives the details. it stays hidden and stops with exit code 2, `error: --explain was removed in 0.5: every preview shows the verdict and copies` and `help: sudo mudo apt opt gop stop remove -n -v <paths>`.
- the `--log` records of schema version 1 (one record per object with `passes`, `result` `ok` or `error`, a `detail` text, `verdict` `weak` or `cosmetic`, `reasons` and per-entry `facts`); docs/reference.md says how a reader moves to version 2.
- `--passes` and `--zero`: one pass of random data is written, and more passes reach nothing it misses. both stay hidden and stop with exit code 2 (json error code `removed_option`) before any path is checked, so a removed option with a missing path is 2, not 1.
- `--wipe-free`: the `free-space` mode word replaces it. it stays hidden and stops with exit code 2, `error: --wipe-free was replaced in 0.5` and `help: sudo mudo apt opt gop stop remove free-space <dir>`.

### fixed

- linux compares the mount of every opened entry with its parent, so a bind mount of the same filesystem that appears during a walk is skipped like other mount points.
- unix puts a name back only with an exclusive rename (linux and macos); on filesystems without one, and on other unixes, an entry that could not be erased stays under its hidden name and the error names it. macos now also renames to the hidden name exclusively.
- unix checks the hidden entry again just before deleting it; linux opens a file for overwrite only after checking it is still the same regular file, so a fifo or device swapped in is not opened (where `/proc/self/fd` is available; otherwise the name is opened with `O_NOFOLLOW` and its identity is checked right after).
- unix restores the permissions it changed on an entry that is kept.
- the `--log` file is checked again through the open file after it is created, so a changed path cannot place it inside a tree being erased.
- linux device runs: whole-disk inspection no longer reads plain sysfs files as partitions; the check after confirmation also compares the disk sequence number and partition offsets; the device node is checked before it is opened for writing.
- ctrl+c that interrupts a `--read-back` read stops the run instead of retrying the read.
- windows no longer lists itself as a holder of a locked file, and `--kill-holders` matches listed programs by process identity, so a reused process id is not closed.
- windows lists named data streams through the open handle, checks for ctrl+c before each stream, and keeps the file when the stream information is malformed or cannot be allocated.
- windows checks the entry before and after the fallback rename, and reports a read-only flag that cannot be restored.
- windows keeps a file whose link count cannot be read or whose named streams change size during the overwrite.
- windows `free-space` creates its fill files and measures free space through the opened directory.
- unix: an interrupt that arrives before anything in a path was changed (including the hard-link inventory of a tree under root) ends with `nothing was erased` (exit code 3), or names that path and the ones after it as untouched, instead of saying an entry may be partly overwritten.
- unix under root: a tree nested deeper than 64 levels erases the entries above the limit, as the card says, instead of nothing.
- linux: `btrfs`, `zfs` and `zpool`, which run as root, are taken only from fixed system directories and only when root alone can change them, instead of from the caller's `PATH`; otherwise their answer is unknown.
- the details end with where the system pages memory out, as it reports it: the swap areas (a file, a device, dm-crypt, zram in ram or written back to a disk) and the hibernation device on linux, the swap in use and its encryption on macos. swap stays under not checked.
- macos: with filevault off, the details add that a mac with apple silicon or a t2 chip still encrypts its internal disk in hardware, so the system's erase all content and settings destroys that key, but until then anyone who starts the mac can read the disk.
- linux devices: the details name the read-only checks that go with the drive's own erase (`nvme sanitize-log`, `hdparm -I` for a frozen drive, `hdparm -N` with no value for a hidden area, never with one) and the psid reset of a self-encrypting drive, which is never run here.
- linux devices: a usb stick, memory card or other removable flash drive is refused with what works instead (destroy it if the data is sensitive, encrypt the next one) and no hint to override; `--i-know-what-i-am-doing` still lifts the refusal. the refusal for a mounted btrfs, zfs or bcachefs names that mount: `btrfs is mounted at /home, and btrfs can span several devices`.
- linux under wsl: a windows drive such as `/mnt/c` is filesystem `drvfs`, and the verdict says `a windows drive seen through wsl; run mudo on windows for its facts`: the file is still erased, but only windows can say where the overwrite lands.
- git: a run asks git for fifteen seconds in total, five for any one repository; a repository past the limit is `could_not_check: git` and the erase goes on.
- git: the history search also reads the reflogs (`git log --all --reflog`), so a file in an amended or reset commit or in an older stash entry counts as in the history, like any other commit. `not checked:` names `renames and unreachable objects in git`.
- windows: a onedrive or other cloud file, downloaded or not, is always refused. windows can show such a file to some programs as a plain file, which would have been overwritten and the result synced to the cloud copy; the tool now asks windows to show cloud files as what they are. if windows cannot do this, mudo stops before erasing files. dry runs and `check` report `could_not_check` for `cloud`. a refused file that is not downloaded is a `cloud` copy with `state: "refused"`: `cloud: 1 file is a cloud placeholder, which is not erased; delete it through its service`.
- windows: bitlocker is no longer only on or off. the details and the json document (`facts.protection`) say when it is suspended (`bitlocker_suspended`: the key is stored unprotected on the drive until protection is resumed), encrypting or decrypting or paused in either (`bitlocker_converting`: part of the volume is plain), or protecting only the space that was in use when it was turned on (`bitlocker_used_space_only`, whose free space may still hold plain data). before, a suspended volume read as off and the other two as on.
- linux: a file in an ecryptfs mount is judged by the filesystem below it, the source of the mount, where its encrypted copy is written: on btrfs the overwrite is now copy-on-write, on ext4 it writes in place, and the disk type and device layers are those of the lower filesystem. before, ecryptfs counted as a filesystem of its own that writes in place, with an unknown disk type.
- linux: the zfs snapshots on the card and in `check` are counted for the dataset that holds the target, as the mount table names it. before, any dataset with the same mountpoint could be taken, such as another boot environment that is not mounted, and its count was shown instead. only that dataset's own snapshots are listed now, so many snapshots of its child datasets no longer go over the 64 kib output limit and leave the count unknown.
- linux and macos: a read-only tool run while the targets are checked is stopped together with the processes it started, both at its time limit and when ctrl+c, sigterm or sighup ends the run there, before anything is erased. before, `git` kept running after ctrl+c, and the children of the other tools after their time limit.
- linux and macos: a path inside a directory given with `-r`, such as the entries that `find dir` lists after `dir`, is erased with that directory and named in one `note:`, instead of being counted twice on the card and failing with `no such file or directory` (exit code 4). another spelling of a target, such as `a/../a.txt`, is erased once. a path that `--exclude` keeps out of the walk stays its own target.

## [0.2.1] - 2026-11-17

### changed

- `--wipe-free` passes all write random data (`--zero` adds a final zero pass); a pass that writes more than the volume size stops with exit code 4. tmpfs and ramfs are refused. linux fill files are created without a name where supported.
- tmpfs and ramfs are memory filesystems; overlay, f2fs, nilfs2 and ubifs count as copy-on-write or log-structured. symlink warnings describe the filesystem holding the link.
- linux medium: a rotational report on usb, removable or virtual disks is unknown, so such devices are refused unless `--i-know-what-i-am-doing`. bcachefs joins btrfs and zfs in the multi-device refusal.
- unix protects `/home`, `/Users`, `/root`, `/srv`, `/mnt`, `/media`, `/run` as exact erase targets and `/efi` with its subtree; windows protects `%SystemDrive%\Users`. only `/` is refused as a filesystem root; `--wipe-free` accepts other mount points.
- a file that changes size during an overwrite is kept under its name with exit code 4.
- windows renames a file to a random hidden name through its open handle before the overwrite and deletes it through the same handle (posix delete, then classic delete-on-close for fat and old windows); the path-based delete is only a fallback and first checks that the entry at the name, not a link's target, is the erased file. the reboot question names the file, and deletion at reboot never follows a link.
- windows reports hard-link counts in the summary; the root hard-link refusal stays unix-only.
- names with control characters or bidi overrides are escaped in human output.
- a storage warning shared by several paths is printed once, naming the first path and counting the others.
- advisory git queries run as the invoking user; a repository owned by someone else is "could not tell".

### fixed

- `--wipe-free` with more than one pass no longer fails on zfs with "no space left on device": each pass waits, up to 60 seconds, until the filesystem has freed the space of the previous one.
- unix erase retains selected parent directories across confirmation, so parent symlink changes cannot redirect it; replaced targets are kept.
- recursive unix erase preserves protected directories, including home, when selected through an ancestor, also with `-f`.
- a hard link from a recursive tree into a protected directory below it counts as external: the name in the tree is kept, not removed without overwriting.
- unix free-space wiping creates and unlinks fill files through the retained directory, with opened-directory protection and filesystem checks.
- `--explain` on a device no longer claims that it gives no advice before printing the advice.
- copy detection makes relative paths absolute, so the dry run, `--explain` and the log agree.
- the fscrypt check recognizes ubifs, and one byte-based mountinfo parser serves every mount lookup.
- windows recursive erase refuses protected directories and the homes found below a target, including the invoking account's profile when sudo elevated another account; the keep and exit code 4 rules match unix.
- windows protection recognizes system folders whose names are not valid unicode.
- windows `--kill-holders` closes only the programs that were listed in the question; it stops if a program that was not listed holds the file.
- windows restores the read-only attribute of an entry that is kept after a failed erase.
- closing the windows console window waits for the erase to stop, so the name is restored and the log record is written.
- the npm launcher no longer kills the erase on ctrl+c on windows.

## [0.2.0] - 2026-11-15

### added

- `--zero` adds a final zero pass, including read-back verification when requested; normal runs still end with random data.
- `schema_version: 1` in dry-run json and every erase-log record, with compatibility rules in the reference.
- linux fscrypt metadata detection, preserving dm-crypt facts when both layers encrypt the target.
- positive macos and windows compression flags in assessments.
- device `--explain` advice distinguishes overwrite, firmware erase and luks keyslot removal without running commands.
- `--explain` distinguishes git index and reachable-history evidence and checks direct btrfs or containing-dataset zfs snapshots with bounded read-only tools.
- windows named file data streams are overwritten and optionally verified before deletion; locked streams and directories with streams are refused.

### changed

- human output groups targets, summary, risks and results, with terminal colors and `NO_COLOR` support. targets are listed in plain text, summaries name only what is there (`1 file, 7 bytes, 1 pass`), and a forced erase prints its note and the erased target without headings.
- erase runs print one short general risk notice instead of repeating every entry's assessment; full facts remain in json, logs and `--explain`. `-q` also hides that notice; warnings about the given paths remain.
- `--explain` names found editor backups, repositories and snapshots by path, lists findings before the general limits, and keeps whole-disk erase commands in the documentation.
- `--help` groups flags by purpose and uses the full lowercase usage line; a wrong or missing word of the command phrase gets one plain message.
- summaries no longer mark coverage incomplete only because of `--exclude`; os errors are printed without their numbers.
- internal hard links within one selected recursive tree are supported; excluded or external names remain protected.

### fixed

- btrfs snapshot advice works for file targets by listing their containing directory.
- `--explain` no longer says that `.git` is untouched when a recursive erase removes the repository with its history.
- human summaries no longer present conservative weak verdict counts as separate detected problems.
- deeply nested trees stop at 64 relative levels instead of exhausting the recursive stack; deeper entries are kept.
- device interruption messages also read correctly when only one target remains.

## [0.1.0] - 2026-11-15

### changed

- the only executable is now `mudo`; package and archive names stay unchanged. every invocation, including help and version, requires `sudo mudo apt opt gop stop remove`. unix requires sudo user markers and root; windows requires native system sudo ancestry and elevation. an administrator shell alone is refused.
- windows msvc builds link the c runtime statically.

### fixed

- windows fat32 free-space wipes roll over before the per-file limit instead of reporting success with free space left.
- ctrl+c ends blocked windows holder and reboot prompts without waiting for an answer.
- the invoking unix account's home remains protected when sudo changes the home environment.

### added

- erase files, trees and links by overwriting and deleting them, with a dry run, a json summary, a json lines log, `--verify` and `--exclude`.
- `--wipe-free` fills the free space of a volume with random data.
- erasing a whole block device on linux (experimental, not tested on real disks).
- a conservative assessment for every object: a verdict (`weak` or `cosmetic`), reasons and facts such as filesystem, medium, encryption and other copies.
- a report of other copies found next to a target: a git work tree, a sync folder, a trash folder and editor backups.
- `--explain`: a dry run that also prints advice for the paths, with commands that would help. the commands are only printed.
- encryption facts on linux: dm-crypt and ecryptfs.
- compression facts on linux, read from the mount options: `enabled`, `not_supported` or `unknown`.
- sighup stops an erase like ctrl+c and sigterm.
- release archives with a man page and shell completions, and packaging for npm, homebrew and scoop.

[Unreleased]: https://github.com/thisislinuxmasterrace/sudo-mudo-apt-opt-gop-stop-remove/compare/v0.2.1...HEAD
[0.2.1]: https://github.com/thisislinuxmasterrace/sudo-mudo-apt-opt-gop-stop-remove/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/thisislinuxmasterrace/sudo-mudo-apt-opt-gop-stop-remove/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/thisislinuxmasterrace/sudo-mudo-apt-opt-gop-stop-remove/releases/tag/v0.1.0
