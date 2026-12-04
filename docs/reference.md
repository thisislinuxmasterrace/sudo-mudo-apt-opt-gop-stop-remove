# reference

every flag, exit code and file format. `sudo mudo apt opt gop stop remove --help` is the authoritative flag list; this page follows it.

## flags

usage: `sudo mudo apt opt gop stop remove [options] <path>...` to erase files and trees, `sudo mudo apt opt gop stop remove free-space [options] <dir>` to erase [free space](free-space.md), `sudo mudo apt opt gop stop remove check [options] <path>...` to report copies and erase nothing ([check](check.md): its own flags, among them `--fail-on <kinds>`). a mode word counts only as the first word after `remove`; a file with that name is written `./check` or after `--`.

| flag | default | meaning |
| --- | --- | --- |
| `[PATHS]...` | | files to erase; directories need `-r`. required unless `--files-from` is given. a block device switches the run to [device erase](devices.md) |
| `-r`, `--recursive` | off | erase directories and everything in them |
| `--exclude <GLOB>` | | skip matching entries inside `-r` trees. repeatable. needs `-r`. see [exclude globs](#exclude-globs) |
| `--files-from <FILE>` | | read more paths from `FILE`, one per line. `-` is stdin |
| `-0`, `--null` | off | with `--files-from`: entries are separated by nul bytes |
| `-n`, `--dry-run` | off | print the [card](usage.md#before-anything-is-erased) on stdout and change nothing. wins over `-y` without an error. before 0.4 `-n` counted passes: in `-n 3 file`, `3` is now a path, and when it is missing the error adds `note: -n now means --dry-run; --passes was removed in 0.4`. the same note follows `devices cannot be mixed with files` for `-n 3 /dev/sdb` and the extra argument of `free-space -n 3 <dir>` |
| `--json` | off | print one json document on stdout for every outcome, errors included. see [json document](#json-document) |
| `--read-back` | off | read each file back after writing; a file whose bytes differ is kept. see [guarantees and limits](guarantees-and-limits.md#what---read-back-proves) |
| `--log <FILE>` | | record every erased object as json lines. the file must not exist. see [log format](#log-format) |
| `-y`, `--yes` | off | erase without the question, typed name or count included; also answers the windows lock-holder and reboot-deletion questions. the card is still printed. refusals still apply |
| `-f`, `--force` | off | same as `-y` |
| `--i-know-what-i-am-doing` | off | allow protected system paths, hard-linked files under root and some [device refusals](devices.md#refusals). a warning is printed every time. `-y` does not imply it |
| `--kill-holders` | off | close the programs that hold a locked file. windows only; elsewhere exit code 2 |
| `-v`, `--verbose` | off | add the details that `?` shows at the question to the card: every copy with its commands, the facts of each volume, what reaches the old blocks, everything not checked. also print the pass line (`pass 1/1: random`) before each file is written, and name each entry once it is done: `erased <path> (<size>)` for a file, `removed <path>` for a directory or a link; on a terminal these lines go above the progress bar. with `free-space -n`, describe the volume that would be filled, see [free-space](free-space.md#advice); for a device, every fact read and how the drive's own erase commands work, see [devices](devices.md#the-card) |
| `-q`, `--quiet` | off | no spinner, progress bar, progress lines or result line, and no card with `-y`; errors, the copies left (`warning: <path>: still there: ...`) and one `not checked:` line still print. the card and the question stay when there is a question, and a dry run prints its whole card |
| `--color <WHEN>` | `auto` | `auto`, `always` or `never`, for stdout and stderr each. wins over `NO_COLOR`, `FORCE_COLOR`, `CLICOLOR` and `CLICOLOR_FORCE`, which sudo drops by default. `always` colors a pipe too, with ascii glyphs and no wrapping. json and logs are never colored. every mode takes it. see [usage](usage.md#before-anything-is-erased) |
| `-h`, `--help` | | print help (`-h` short, `--help` long) |
| `-V`, `--version` | | print the version |

every erase writes one pass of random data. more passes reach nothing that one pass misses, so 0.4 has no pass count.

combinations that are argument errors (exit code 2): `--exclude` without `-r`, `-0` without `--files-from`, `--files-from -` without `-y` (unless `-n`), an option of erasing paths given to `free-space` (`error: --read-back works only when erasing files`), an option that erases or records an erase given to `check` (`error: -y does not work with check, which erases nothing`), a `--files-from` file given to `check` (only `--files-from -`), a mode word run together with more words in one argument (`'check x'`), and the reserved word `vault` (`error: vault is planned and not part of 0.4`). a run that would ask its question (no `-y`, no `-n`) when stdin or stderr is not a terminal is a usage error too.

### removed options

these options of earlier versions are gone. they stay hidden through 0.4.x and end the run with exit code 2 and json error code `removed_option`, before the paths are looked at, so a removed option with a missing path is exit code 2, not 1. after `--` the same words are paths.

| option | message |
| --- | --- |
| `--passes <N>` | `error: --passes was removed in 0.4` / `note: one pass of random data is written; more passes reach nothing it misses` |
| `--zero` | `error: --zero was removed in 0.4` / `note: the final bytes are random` |
| `--verify` | `error: --verify was renamed in 0.4` / `help: --read-back` |
| `--explain` | `error: --explain was removed in 0.4: every preview shows the verdict and copies` / `help: sudo mudo apt opt gop stop remove -n -v <paths>`; also before `--wipe-free`, whose description is now `free-space -n -v` |
| `--wipe-free` | `error: --wipe-free was replaced in 0.4` / `help: sudo mudo apt opt gop stop remove free-space <dir>` |

## exit codes

each code has one meaning in every mode. the checks run in this order: sudo (1), the five words (2), every other usage error (2), then the paths (1), so every usage error is found before anything changes. the difference between 1, 2, 3 and 4 is what a script needs most: 1 to 3 leave the data as it was, 4 means something was changed.

| code | meaning |
| --- | --- |
| 0 | done: everything was erased; a dry run (also with `--json` or `-v`); `free-space` finished; `--help` or `--version`; directories kept because of `--exclude`, also `nothing to erase` when `--exclude` keeps every entry |
| 1 | stopped, nothing changed: no sudo; a missing path, a directory without `-r`, a protected path, a special file, a mount point given as a target, a hard-linked file under root given as a path, a device refusal, `--read-back` or `-r` on a device, `free-space` on a file, a protected directory, a filesystem root or a tmpfs, ramfs, network, fuse or unrecognized filesystem, a log that exists or lies inside the tree, an unreadable `--files-from` file, an empty list when no other path is given, a log that could not be created or take its `start` record or the first target's record after the answer |
| 2 | bad usage, found before any change: an unknown flag, a [removed option](#removed-options), a wrong command word, no paths, an empty path argument (`""`), an empty `--exclude` pattern, an `--exclude` pattern that is `.` or absolute, any combination listed under [flags](#flags), `--kill-holders` outside windows, a question that cannot be asked because stdin or stderr is not a terminal (for a device on linux also with `-f`, and the help says to run it from a terminal instead of adding `-y`) |
| 3 | not confirmed, nothing changed: an answer other than `y`, `yes` or `?`, end of input (`nothing was erased (no answer)`), a wrong name or entry count for a large run or a wrong device path, the same for `free-space`; a signal at the question or before anything is changed, `-y` included; a declined windows lock-holder or reboot-deletion question while nothing is changed yet. `nothing was erased` is printed |
| 4 | not finished, something changed: at least one path was not erased (including a mount point skipped inside a tree, a hard-linked file under root found inside a tree, and `-y` leaving a locked file), a declined windows question after something was changed, a log record could not be written once the log was started, a `--read-back` mismatch, a file that changed size during the overwrite (kept under its name), `free-space` failed or stopped because the fill wrote more than the volume size, or the erase was interrupted (`interrupted:` is printed) |
| 5 | `check` found a copy of a kind it fails on, see [check](check.md#exit-codes) |
| 6 | `check` found no such copy, but a check gave no full answer: unreadable entries; git that timed out or could not read the repository, or a shallow clone, when it fails on `git`; a snapshot probe without an answer when it fails on `snapshots`. see [check](check.md#exit-codes) |
| 130 | a second ctrl+c, sigterm or sighup: the tool prints `quit at once: ...` and exits at once without restoring the name of the file being erased |

other codes are not used now; treat an unknown code as a failure.

in human output, names with control characters or bidi overrides are shown escaped; json and the log keep the real name.

with `-y` there is no question, so code 3 comes only from a signal before the first change. the walk that counts the preview keeps the default signal handling; the handlers are installed just before the question. windows questions during an erase are interruptible; a native sudo wrapper can return its own console-termination status. see [interrupts](usage.md#interrupts).

## exclude globs

`--exclude <glob>` skips matching entries inside the trees given with `-r`.

- a pattern without `/` is compared with the name of an entry at any depth, files and directories alike.
- a pattern with `/` is compared with the path of an entry relative to its command-line argument: `--exclude 'src/*.o'` skips `build/src/x.o` when `build` is the argument.
- `*` matches any characters except `/`. `?` matches one character except `/`. there are no other wildcards, so `[` is an ordinary character and a name that contains `*` or `?` cannot be matched literally.
- a leading `./` and a trailing `/` are removed, so `build/` is `build`. an empty pattern, `.` and an absolute path are refused (exit code 2).
- command-line arguments are never excluded.
- an excluded entry is neither erased nor walked. the directories that hold it are kept and the run still ends with exit code 0. the card names the patterns under the target (`kept by --exclude: ...`) and counts the excluded entries in `not checked:`.
- after an erase, `kept DIR: N entries excluded by --exclude` names each directory that holds excluded entries, also when another entry in it failed.

## path lists

`--files-from <FILE>` adds paths from a file to the ones on the command line. `-` reads stdin. with `-0` the entries are separated by nul bytes, as `find -print0` writes them.

- a line is taken as it is: spaces belong to the path. one `\r` at the end of every line is dropped, the last line included, so crlf lists work. names that end in `\r` or contain a newline need `-0`, where nothing is dropped.
- empty entries are skipped. `note: N paths read from FILE` is printed on stderr.
- `-` without `-y` is exit code 2, refused before stdin is read, because the question could not be answered from stdin. with `-n` it is allowed.
- an unreadable list is exit code 1, and so is an empty list when no other path is given. on windows a path that is not utf-8 is refused (exit code 1); on unix paths are bytes.

## log format

`--log <FILE>` writes json lines, one object per line, each with `schema_version: 2` and a `type`: one `start` record, then for each target a `target` record followed by one `entry` per object the erase handles, written after it is handled, and one `end` record once the run has its exit code. a log without `end` belongs to a process that was killed (exit code 130 included) or crashed, or whose log could not be written to the end.

```json
{"schema_version":2,"type":"start","time":"2026-12-01T10:00:00Z","run_id":"5f0c9a2e4b7d41c8a3e6f0b1d2c3e4f5","tool_version":"0.4.0","mode":"erase","read_back":true,"paths":["/home/ann/keys"]}
{"schema_version":2,"type":"target","path":"/home/ann/keys","kind":"dir","counts":{…},"coverage":{…},"hard_linked":0,"verdict":{"level":"in_place","causes":["rotational"]},"facts":{…},"copies":[],"not_checked":["earlier_versions_in_free_space","backup_tools","swap"],"could_not_check":[]}
{"schema_version":2,"type":"entry","time":"2026-12-01T10:00:00Z","path":"/home/ann/keys/id_old","kind":"file","size":411,"result":"erased","overwritten":true,"read_back":"match","detail":null}
{"schema_version":2,"type":"entry","time":"2026-12-01T10:00:01Z","path":"/home/ann/keys","kind":"dir","size":0,"result":"removed","overwritten":false,"read_back":null,"detail":null}
{"schema_version":2,"type":"end","time":"2026-12-01T10:00:01Z","outcome":"done","exit_code":0,"erased":1,"removed":1,"kept":0,"failed":0}
```

`start`:

| field | values |
| --- | --- |
| `time` | utc, rfc 3339, whole seconds, as in every record but `target` |
| `run_id` | 128 random bits in lowercase hex, new for every run |
| `tool_version` | the program version |
| `mode` | `erase`, `free_space` or `device`, as in the json document |
| `read_back` | whether `--read-back` was given |
| `volume` | `free-space` only: the directory whose filesystem is filled |
| `paths` | the targets in the order they are erased, as given; names that are not utf-8 are written with replacement characters (their `target` and `entry` records carry `path_bytes`) |

`target` repeats the target of the [json document](#json-document) without its `result`: `path`, `kind`, `counts`, `coverage`, `hard_linked`, `verdict`, `facts`, `copies`, `not_checked` and `could_not_check` for a file or tree, `path`, `kind` (`device` or `partition`) and `counts.bytes` for a device. the target is assessed once, before the question, from the same pass as the document, so `--log` alone also runs the git and snapshot queries that `--json` runs. it is written right before the target's entries, so a target that the run never reached has no record; `start` still names it.

`entry`:

| field | values |
| --- | --- |
| `path` | the path as handled. names that are not utf-8 are written with replacement characters |
| `path_bytes` | only when the path is not utf-8, on unix: its raw bytes in lowercase hex (`61ff62` for `a`, `0xff`, `b`). windows paths stay lossy |
| `kind` | `file`, `dir`, `link`, `other` (fifos, sockets, unsupported windows reparse points, entries that could not be inspected); `device` or `partition` in a device run |
| `size` | bytes |
| `result` | `erased` (the data was overwritten and the name removed), `removed` (the name was removed without an overwrite: directories, links, other names of a file inside the tree, files with no local data), `kept` (a directory that holds an excluded entry, or an entry that failed or was refused), `skipped` (excluded, or a mount point inside a tree), `refused` (refused before it was touched) or `failed` |
| `overwritten` | `true` when every byte was written, `false` when nothing was, `null` when the write may have stopped part way (a file that failed or was interrupted) |
| `read_back` | `match` for an erased file with `--read-back`, `mismatch` for a file kept because the bytes read back differed, otherwise `null` |
| `name_removal` | windows only, and only for a file whose name goes at the next reboot: `at_reboot` |
| `detail` | a code or `null`: `excluded`, `holds_excluded`, `holds_failed` (a directory kept because an entry inside it failed or was refused; that entry has its own code), `mount_boundary`, `special_file`, `internal_hard_link`, `cloud_placeholder` (a macos file with no local data whose name was removed, or a refused windows placeholder), `hard_link_allowed` (a hard-linked file erased under root because `--i-know-what-i-am-doing` allowed it), or the error code of a failure as in the document's `errors[]` (`interrupted`, `io`, `locked`, `read_back_mismatch`, `hard_link`, …). treat an unknown code like `io` |

`end`:

| field | values |
| --- | --- |
| `outcome`, `exit_code` | as in the json document |
| `erased`, `removed`, `kept`, `failed` | the entries above by `result`: `kept` counts kept and skipped entries, `failed` failed and refused ones |
| `written` | `free-space` only, instead of the counts: the bytes the fill wrote, `null` when it was interrupted or failed. a `free-space` log has no `target` or `entry` records |

an entry records what was done, not what an overwrite reached: the target's `verdict`, `copies` and `not_checked` say that. an internal hard-link name records `removed` and does not claim that the remaining name was overwritten. a macos dataless file records `removed` with `cloud_placeholder`: nothing was overwritten and the cloud copy is not erased. see [assessments](guarantees-and-limits.md#assessments).

- the log's existence and its place inside a target are checked before the question. the file is created with `create_new` right after the answer, so an existing file is never overwritten; on unix it gets mode 0600, because the names can be sensitive. if it cannot be created, or cannot take its `start` record, the run stops with exit code 1 and nothing changed, and a file that was created is removed.
- contents are never logged. a log is a record of what the tool did; it does not show that the data is unrecoverable (see [guarantees and limits](guarantees-and-limits.md#what---read-back-proves)).
- `-n` does not write it. a log path inside the erased tree is refused by device and inode of its directory chain. exit code 1.
- a record that cannot be written stops the erase: the remaining paths are not erased, the line is cut back to the last complete record, no `end` follows, and the run ends with exit code 4. when it is the record of the first target, nothing was changed yet and the code is 1. when only `end` cannot be written, a run that would have ended with 0 ends with 4 (`outcome` `incomplete`), and a run that stopped with nothing changed keeps its code.
- an entry is written after its object is handled. a sigkill in the middle of an object leaves no entry for it, although it may be partly erased.

`schema_version` is the major version of the log, separate from the program's and the json document's. fields and values may be added within a version, so a reader ignores what it does not know; a rename or a removal raises it. 0.4.0 writes version 2 only.

a reader of the version 1 log of 0.2 (one record per object, no header) moves to version 2 this way: read the `type` and take the `entry` records for what was done; `passes` is `overwritten`; `result` `ok` is `erased` for a written file and `removed` for anything else, `error` is `failed`, and `skipped`, `kept` and `refused` stay; `detail` is a code or `null` instead of a text; the per-entry `verdict`, `reasons` and `facts` are gone, and the target's assessment is in its `target` record (`verdict` with `level` and `causes`, `facts`, `copies`, `not_checked`). a missing `end` is how a killed run shows.

## json document

with `--json`, stdout gets exactly one json object on one line for every outcome: a dry run, a finished or incomplete erase, a declined question, a refused path, a usage error, a missing sudo. `--json` is found among the arguments before anything else is checked, so even the sudo refusal and a wrong command word give a document. the exceptions are `--help`, which prints its text, and exit code 130, after which there is no document (the process was stopped at once). `--version --json` prints the document instead of the version line.

the human errors on stderr are the same with and without `--json`. when the run asks its question (no `-y`, no `-n`), the screen and the question stay on stderr and the document follows the work. with `-y` or `-n`, stderr gets errors only: no notes, warnings, progress or result line. the one exception is the warning that `--i-know-what-i-am-doing` let a protected path or device through, which is always printed. a device is always asked for by its path, so its card is shown also with `-y`.

```json
{"schema_version":2,"tool_version":"0.4.0","mode":"erase","dry_run":true,"outcome":"previewed","exit_code":0,"targets":[{"path":"/srv/keys","kind":"dir","counts":{"files":12,"dirs":1,"links":0,"other":0,"bytes":41000},"coverage":{"complete":true,"excluded":0,"kept_dirs":0,"skipped_mounts":0,"refused":0,"unreadable":0,"special":0,"depth_limited":false},"hard_linked":0,"verdict":{"level":"in_place","causes":["rotational"]},"facts":{"filesystem":"ext4","mount":"/srv","medium":"rotational","compression":"not_supported","encryption":"none_detected","protection":null,"trim":"refused","journal":"ordered","lvm":false,"key":null},"copies":[],"not_checked":["earlier_versions_in_free_space","backup_tools","swap"],"could_not_check":[],"result":null}],"totals":{"targets":1,"files":12,"dirs":1,"links":0,"bytes":41000},"errors":[]}
```

`schema_version` is the major version of the document; it is 2 and separate from the log's. fields and enum values may be added within a version, so a reader ignores fields and values it does not know, and treats a `verdict.level` it does not know as `unknown`. a rename or a removal raises the version.

| key | value |
| --- | --- |
| `tool_version` | the program version |
| `mode` | `erase`, `free_space` (`free-space`), `check`, `device` (a disk or partition: erased on linux, refused by its name on macos and windows; also devices mixed with files and a link to a device, both refused), `version`, or `none` for an error before the mode is known (sudo, the command words, the arguments) |
| `dry_run` | whether nothing was meant to change; `false` in `check`, which has no dry run and changes nothing |
| `outcome` | from the exit code: `previewed` (0, dry run), `done` (0), `refused` (1), `usage_error` (2), `declined` (3), `incomplete` (4) or `interrupted` (4 after a signal); for `check` `none_found` (0), `found` (5) or `not_fully_checked` (6) |
| `exit_code` | the exit code of the process |
| `fail_on` | `check` only: the kinds it fails on, in the order given |
| `targets` | one object per command-line target once every path and the log passed their checks; empty when a check refused the run. a log that cannot be created after the answer still ends the run with exit code 1, with the targets listed |
| `totals` | `targets`, `files`, `dirs`, `links`, `bytes` over every target of an erase or a check; `null` otherwise |
| `errors` | every error the run printed, in order: `code`, `path` (or `null`), `message` (the human text without the program name) and `help` (or `null`) |

a target of an erase:

| key | value |
| --- | --- |
| `path`, `path_bytes` | the path as given; `path_bytes` only when it is not utf-8, on unix, as in the log |
| `kind` | `file`, `dir`, `link` or `other` |
| `counts` | `files`, `dirs`, `links`, `other` (special files) and `bytes`, as the walk counted them |
| `coverage` | `complete` (false when anything was left out), `excluded`, `kept_dirs`, `skipped_mounts`, `refused`, `unreadable`, `special`, `depth_limited` |
| `hard_linked` | files that also have other names |
| `verdict` | `level`: `in_place`, `may_miss`, `will_not_reach`, `unknown`, `link_only` or `name_only`; `causes`: the reasons of the worst row, such as `rotational`, `flash`, `medium_unknown`, `memory`, `data_journal`, `journal_unknown`, `copy_on_write`, `overlay`, `compression`, `network`, `remote_drive`, `fuse_or_unknown`, `fs_unreadable`, `lvm`, `device_layer`, `link`, `placeholder`. no level says that old data is gone: `in_place` only says the filesystem writes the current blocks in place on a disk that reports itself rotational |
| `facts` | `filesystem` (or `null`), `mount` (or `null`), `medium`, `compression`, `encryption` (`dm_crypt`, `ecryptfs`, `fscrypt`, `fscrypt_dm_crypt`, `luks_container`, `none_detected` or `not_checked`), `protection` (`filevault_on`, `filevault_off`, `bitlocker_on`, `bitlocker_off`, `unknown`; `null` on linux), `trim` (whether freed blocks can be discarded, on linux block filesystems: `plain`, `may_fail`, `online`, `refused`; otherwise `null`), `journal` (`ordered`, `writeback`, `journal`, `unknown`, or `null` for a filesystem without a data journal mode), `lvm`, `key` (see below) |
| `copies` | copies of known kinds of the target, see below. each has `fails`: true for a copy tied to the target itself, false for a repository erased with its history, snapshots and the trash. in `check` it is true for a copy that made the run exit 5: a copy tied to the target whose kind is in `fail_on`, or snapshots when `snapshots` is. a copy found is a hint; none found is not proof |
| `not_checked` | places this target was not checked for, in priority order: `excluded_entries`, `unreadable_entries`, `other_filesystems`, `git_clones_and_forks`, `sync_other_devices`, `earlier_versions_in_free_space`, `backup_tools`, `swap`, `trash`, `recycle_bin` |
| `could_not_check` | checks that ran and gave no answer: `local_snapshots`, `shadow_copies`, `btrfs_snapshots`, `zfs_snapshots` (the tool was missing, failed, timed out or printed more than its limit), `git` (git ran out of its time or printed more than its limits), `git_unavailable` (a work tree is there, but git is missing or failed, or the invoking user may not read its repository) and `git_history_shallow` (a shallow clone, whose older history is not there to look in) |
| `result` | `null` in a dry run and for a target the run did not reach; after the erase `erased` (files overwritten and removed), `removed` (names removed without an overwrite), `kept` (entries left in place, also a directory kept because an entry inside it failed), `failed`, `names_at_reboot` (windows) and `read_back` (`{"match", "mismatch"}` with `--read-back`, otherwise `null`) |

the `copies` of a target, by `kind`:

| kind | fields and meaning |
| --- | --- |
| `git` | a repository that holds the target's data: `root` (the work tree), `tracked` (in the index), `staged` (in the index and in no commit: added, never committed), `in_history` (a commit reachable from any branch, tag or remote branch changed the path), `erased_with_target`, for a tree `files` (the distinct paths under it that are tracked or in the history) and `remote`: `seen` when a fetched remote branch has the path, as of the last fetch, `not_seen`, or `unknown`. `tracked`, `staged`, `in_history` and `files` are `null` when git was not asked or could not tell; `remote` is `unknown` then. `root` is the real path of the work tree, with links resolved on unix. a file that git neither tracks nor has in its history is no copy, and a path inside a work tree alone is not one either. `fails` when `tracked`, `staged` or `in_history` is true or `files` is above 0. erasing the work tree root or its `.git`, or a tree that holds a repository's `.git` directory, gives `erased_with_target: true`, the other values `null` and `remote: unknown`, and never fails. a linked work tree or submodule (a `.git` file) keeps its history where its `gitdir:` points: when that is inside a `.git` directory the same erase removes, it goes with the tree too; otherwise, and for a `.git` that `--exclude` keeps, the history stays in place, so their files are asked like any tree |
| `editor_backup` | `path`: a non-empty regular file next to a named file under a backup, swap or auto-save name (`name~`, `.name.swp`, `.name.swo`, `name.bak`, `name.orig`, `#name#`). links and empty files are not listed. the emacs lock `.#name` means the file is open in an editor; it holds no data, so it is not a copy and is left out |
| `sync` | `root` and `provider`: a folder of a sync client above the target, or a syncthing folder (one that holds `.stfolder`) above or inside a tree. `provider` is `dropbox`, `onedrive`, `google_drive`, `icloud_drive`, `nextcloud`, `owncloud`, `syncthing`, `box`, or `unknown` for a macos `~/Library/CloudStorage` folder of another client. roots are known by name: `Dropbox`, `Dropbox (…)`, `OneDrive`, `OneDrive - …`, `Google Drive`, `iCloud Drive`, `iCloudDrive`, `com~apple~CloudDocs` and the folders of `~/Library/Mobile Documents`, `Nextcloud`, `ownCloud`, the macos `~/Library/CloudStorage` folders (`OneDrive-…`, `GoogleDrive-…` and its `My Drive`, `Dropbox…`, `Box-…`) and the `My Drive` folder of a google drive letter. a `CloudStorage` or `Mobile Documents` folder counts only inside a folder named `Library`. clients change their folder names, so a root under another name is not found |
| `trash` | `root`: the target is inside a trash folder |
| `cloud` | `count` of placeholder files and `state` `no_local_data` or `may_recall` |
| `snapshots` | only with a count above 0: `scope` `volume` with `tool` `tmutil` (macos) or `vss` (windows), `subvolume` with `btrfs` (the direct snapshots of the target's subvolume) or `dataset` with `zfs` (linux), and `count` |

with `--json` or `--log`, git is asked about each target inside a work tree: `git ls-files` and `git log` with literal pathspecs, read as they stream. all the queries of one repository share five seconds in a run, and a tree's distinct paths are held in bounded memory; past either limit the answer is `could_not_check: git`, never a guessed count. the history is searched in full, side branches that were merged included; renames, reflogs, unreachable objects and changes made in merge commits are not looked at. git never fetches: a partial clone's missing objects make the answer `git_unavailable`. on unix git runs as the invoking user, so a repository owned by someone else gives no answer, and neither does a missing git: both are `could_not_check: git_unavailable`. the ancestors are read at their real place on unix, so a target reached through a linked directory or `..` is found in its work tree.

`facts.key` names a key whose destruction would make the target unreadable to anyone without a copy of it, or is `null` when none was found; none found is not proof that no key protects the target. finding it only reads: two read-only ioctls, sysfs, and for a container file on btrfs or zfs the same bounded snapshot probe as `copies[]`. nothing is written or destroyed. when not `null` it has two members, either of which can be `null`:

- `fscrypt` (linux, ext4, f2fs and ubifs): `folder`, the topmost directory on the target's filesystem with the target's fscrypt policy, which every file below it shares, with links resolved, and `key`: `present` or `absent` in the filesystem's keyring, or `unknown` (a v1 key may sit in a keyring the filesystem does not see).
- `container` (linux): `kind` `luks` (the target's filesystem is on a luks mapping over a loop device), `path` (the container file; `null` when it cannot be named: the loop device's backing file is not a regular file here, or the mapping sits on raid, lvm or several devices over loop devices, so no one file holds it), `mapping` (such as `/dev/mapper/vault`, or `null`), `mount` (or `null`), `key` (`present`: the container is open), `confidence` (`high`) and `place`: what was found where the container file lives, `sync` (the sync folder above it, or `null`), `snapshots` (`{"tool", "scope", "count"}` like a `copies[]` snapshot, or `null`) and `could_not_check` (`btrfs_snapshots`, `zfs_snapshots`).

- `container` (windows): `kind` `bitlocker_vhdx` (bitlocker protection is on for the target's volume and every disk under it is a mounted virtual disk file, vhd or vhdx), `path`, `mapping` and `mount` `null` (the virtual disk file is not named), `key` `present` (the volume is unlocked), `confidence` `medium` and an empty `place`.

macos reports no key facts yet.

a free-space target has `path`, `kind: "free_space"`, `free_bytes` (or `null`) and a `result` of `{"written"}`. a device target has `path`, `kind` (`device` or `partition`), `counts.bytes` and a `result` like an erase target's.

error codes: `not_sudo`, `wrong_words`, `usage`, `removed_option`, `needs_yes`, `needs_terminal`, `windows_sudo_off`, `windows_sudo_new_window`, `windows_sudo_input_disabled`, `windows_sudo_missing`, `windows_sudo_not_parent`; `not_found`, `is_directory`, `protected_path`, `filesystem_root`, `mount_point`, `hard_link`, `special_file`, `device`, `devices_mixed`, `not_a_directory`; `memory_filesystem`, `network_filesystem`, `fuse_filesystem`, `unknown_filesystem`, `remote_drive`, `nothing_written`; `log_exists`, `log_inside_target`, `log_create_failed`, `log_write_failed`, `list_unreadable`, `no_paths`; `io`, `locked`, `read_back_mismatch`, `read_back_failed`, `interrupted`. codes may be added; treat an unknown one like `io`.

```json
{"schema_version":2,"tool_version":"0.4.0","mode":"erase","dry_run":false,"outcome":"refused","exit_code":1,"targets":[],"totals":null,"errors":[{"code":"protected_path","path":"/etc","message":"/etc is a protected system path","help":"add --i-know-what-i-am-doing to erase it anyway"}]}
```

the refusals of a file or tree target follow the `error:` / `note:` / `help:` shape on stderr, name the target by its absolute path and end with `nothing was erased`; `message` is the `error:` line and `help` the `help:` line:

| code | message | note and help |
| --- | --- | --- |
| `protected_path` | `<path> is a protected system path` | `help: add --i-know-what-i-am-doing to erase it anyway` |
| `is_directory` | `<path> is a directory` | `help: sudo mudo apt opt gop stop remove -r <path as given>` |
| `filesystem_root` | `/ is a filesystem root`, or `<path> names '.' or '..'` | `note: no option allows erasing a root, '.' or '..'` |
| `hard_link` | `<path> has N other names (hard links)` | `note: erasing the contents empties every name; as root this is done only when every name is inside the same erased tree`, `help: add --i-know-what-i-am-doing to erase it anyway` |
| `mount_point` | `<path> is a mount point (another filesystem starts here)` | `help: erase what is inside it, or its free space:` and the `free-space` command |

## progress

progress goes to stderr and never changes what is erased or the exit code.

| stderr | what is shown |
| --- | --- |
| a terminal whose `TERM` is not `dumb`, no `-q` | a spinner while the targets and their copies are checked, then one bar for the whole erase, fill or device write |
| not a terminal, or `TERM=dumb` | no animation; a run longer than ten seconds prints a line at each tenth: `progress: 40% 87 of 212 gib, 152 mib/s, 13:40 left` |
| `-q`, or `--json` with `-y` or `-n` | nothing |

- the spinner, `| checking 1,291 entries and nearby copies` (a braille frame where glyphs are unicode), appears after half a second. its count grows only when an entry is counted, so a check that hangs shows a count that stays. it is erased before the card or any other line.
- the bar appears after half a second and is redrawn at most ten times a second: `erasing  [######----]  61%  1.4/2.3 gib  210 mib/s  0:04 left  blobs/7f3a.pack` (`━─` where glyphs are unicode). the time left appears after three seconds. the name is the entry being written, relative to its target, cut in the middle when it does not fit (measured in terminal columns: wide cjk characters and emoji take two, and an accent stays with its letter); it is the only path that is ever shortened. the width is read from the terminal at each drawing; the name goes first, then the speed, then the bar, and under 15 columns nothing is drawn. `NO_COLOR` takes only the color away. on windows a console that refuses escape sequences gets ascii and no color, and the bar is still redrawn with `\r`.
- every other line is printed after the bar is blanked, so the two never share a line; `-v` lines appear above it. no animation is drawn while a question is open.
- when the run ends, the bar is replaced by the result: `erased 1 directory (1,291 entries, 2.3 gib) in 11 s` (no time under a second), for a fill `erased the free space of /home: 212.0 gib written in 23 min 18 s; temporary files removed`. when `--exclude` kept directories because they hold excluded entries, the targets were not all removed, so the result counts entries instead: `erased 3 of 4 entries in 2 s; 1 directory kept because of --exclude`, or `nothing was erased: 1 directory kept because of --exclude` when every entry was excluded. `next:` and `still there:` follow as before.
- a run with failed entries prints one `error:` per entry, and then, instead of the result, `not finished: erased 1,286 of 1,291 entries; kept 1 file and the 4 directories that hold it`; the total counts every entry the run met, refused fifos, sockets and devices included, so the erased and kept counts add up to it. it comes with `help: the disk reported an i/o error; check its health first` when the disk reported one.
- the first signal during the work blanks the bar for good and prints `stopping: the current file gets its name back but may be partly overwritten (ctrl+c again quits at once)` (a fill: `the temporary files are removed`, a device: `the device stays partly overwritten`), then `interrupted: erased 412 of 1,291 entries; blobs/1c9e.pack may be partly overwritten and is kept; the rest is untouched` and `help: run the same command again to erase the rest`. between two targets it says `<path> and the paths after it are untouched`. a signal before the first change prints `nothing was erased` instead (exit code 3).
- a second signal writes `quit at once: the file being written may stay partly overwritten under a hidden name in its directory` and exits with 130.

## depth limit

recursive walks stop beyond 64 relative path levels: the preview reports deeper entries as not checked, the erase reports an error and keeps them. running out of file descriptors also stops the affected walk. `-y` does not lift these limits.

## man page and completions

the man page and shell completions come from a dev-only example. they are not part of the binary, so run it from a checkout:

```sh
cargo run --example gen_docs -- man target/docs
cargo run --example gen_docs -- completions bash target/docs
```

`completions` takes `bash`, `zsh`, `fish` or `powershell`. the directory is created if missing and the path of each file is printed.
