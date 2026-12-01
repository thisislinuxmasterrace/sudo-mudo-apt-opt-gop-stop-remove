# reference

every flag, exit code and file format. `sudo mudo apt opt gop stop remove --help` is the authoritative flag list; this page follows it.

## flags

usage: `sudo mudo apt opt gop stop remove [options] [paths]...`

| flag | default | meaning |
| --- | --- | --- |
| `[PATHS]...` | | files to erase; directories need `-r`. required unless `--wipe-free` or `--files-from` is given. a block device switches the run to [device erase](devices.md) |
| `-r`, `--recursive` | off | erase directories and their contents |
| `--exclude <GLOB>` | | skip matching entries inside `-r` trees. repeatable. needs `-r`. see [exclude globs](#exclude-globs) |
| `--files-from <FILE>` | | read more paths from `FILE`, one per line. `-` is stdin |
| `-0`, `--null` | off | with `--files-from`: entries are separated by nul bytes |
| `--wipe-free <DIR>` | | erase the free space of the filesystem holding `DIR` instead of files. see [wipe-free](wipe-free.md) |
| `--dry-run` | off | show what would be erased and change nothing |
| `--explain` | off | a dry run with advice for the paths, or with `--wipe-free` for the volume; commands are printed, never run. see [usage](usage.md#before-anything-is-erased) and [wipe-free](wipe-free.md#advice) |
| `--json` | off | with `--dry-run`: the summary as one line of json on stdout |
| `-n`, `--passes <N>` | 1 | number of overwrite passes, at least 1. zeros, ones, random, repeating; the last is random |
| `--zero` | off | end with one extra pass of zeros. summaries and logs count it; it does not make erasure more reliable |
| `--verify` | off | read each file back after the last pass; a file that differs is kept. see [guarantees and limits](guarantees-and-limits.md#what---verify-proves) |
| `--log <FILE>` | | record every erased object as json lines. the file must not exist. see [log format](#log-format) |
| `-f`, `--force` | off | ask no questions (confirmation, lock holders, reboot). refusals still apply |
| `--i-know-what-i-am-doing` | off | allow protected system paths, hard-linked files under root and some [device refusals](devices.md#refusals). a warning is printed every time. `-f` does not imply it |
| `--kill-holders` | off | close the programs that hold a locked file. windows only; elsewhere exit code 2 |
| `-v`, `--verbose` | off | print each pass |
| `-q`, `--quiet` | off | print only warnings about the paths, errors and questions: no progress line, general notes or success line |
| `-h`, `--help` | | print help (`-h` short, `--help` long) |
| `-V`, `--version` | | print the version |

combinations that are argument errors (exit code 2): `--json` without `--dry-run`, `--explain` together with `--json`, `--exclude` without `-r`, `-0` without `--files-from`, `--files-from -` without `-f` (unless `--dry-run`), and `--wipe-free` together with paths, `--files-from`, `--exclude`, `--json`, `--log` or `--verify`.

## exit codes

| code | meaning |
| --- | --- |
| 0 | everything was erased; a dry run (also with `--json` or `--explain`); `--wipe-free` finished; `--help` or `--version`; directories kept because of `--exclude` |
| 1 | refused or failed before anything was erased: a missing path, a directory without `-r`, a protected path, a special file, a mount point given as a target, a hard-linked file under root given as a path, a device refusal, `--verify` or `-r` on a device, `--wipe-free` on a file or on a tmpfs, ramfs, network, fuse or unrecognized filesystem, a log that exists or lies inside the tree, an unreadable `--files-from` file, an empty list when no other path is given |
| 2 | bad command line: an unknown flag, no paths, `-n 0`, an empty path argument (`""`), an empty `--exclude` pattern, an `--exclude` pattern that is `.` or absolute, any combination listed under [flags](#flags), `--kill-holders` outside windows |
| 3 | declined: an answer other than `y` or `yes`, no input, a wrong name for a large erase, the same for `--wipe-free`, a device run without a terminal, a wrong device path. also a signal that arrives before anything in the first path is changed (on windows: before the first path starts; `aborted` is printed), `-f` included |
| 4 | not finished: at least one path was not erased (including a mount point skipped inside a tree, a hard-linked file under root found inside a tree, a declined reboot-deletion or lock-holder question, and `-f` leaving a locked file), a log line could not be written, a `--verify` mismatch, a file that changed size during the overwrite (kept under its name), `--wipe-free` wrote nothing, failed or stopped because a pass wrote more than the volume size, or the erase was interrupted (`interrupted:` is printed) |
| 130 | a second ctrl+c, sigterm or sighup: the tool exits at once without restoring the name of the file being erased |

in human output, names with control characters or bidi overrides are shown escaped; json and the log keep the real name.

with `-f` there is no question, so code 3 cannot come from a declined question. signals before erasure use default handling. windows questions during an erase are interruptible; a native sudo wrapper can return its own console-termination status. see [interrupts](usage.md#interrupts).

## exclude globs

`--exclude <glob>` skips matching entries inside the trees given with `-r`.

- a pattern without `/` is compared with the name of an entry at any depth, files and directories alike.
- a pattern with `/` is compared with the path of an entry relative to its command-line argument: `--exclude 'src/*.o'` skips `build/src/x.o` when `build` is the argument.
- `*` matches any characters except `/`. `?` matches one character except `/`. there are no other wildcards, so `[` is an ordinary character and a name that contains `*` or `?` cannot be matched literally.
- a leading `./` and a trailing `/` are removed, so `build/` is `build`. an empty pattern, `.` and an absolute path are refused (exit code 2).
- command-line arguments are never excluded.
- an excluded entry is neither erased nor walked. the directories that hold it are kept and the run still ends with exit code 0. the summary counts the excluded entries and the kept directories.
- after an erase, `kept DIR: N entries excluded by --exclude` names each directory that holds excluded entries, also when another entry in it failed.

## path lists

`--files-from <FILE>` adds paths from a file to the ones on the command line. `-` reads stdin. with `-0` the entries are separated by nul bytes, as `find -print0` writes them.

- a line is taken as it is: spaces belong to the path. one `\r` at the end of every line is dropped, the last line included, so crlf lists work. names that end in `\r` or contain a newline need `-0`, where nothing is dropped.
- empty entries are skipped. `note: N paths read from FILE` is printed on stderr.
- `-` without `-f` is exit code 2, refused before stdin is read, because the question could not be answered from stdin. with `--dry-run` it is allowed.
- an unreadable list is exit code 1, and so is an empty list when no other path is given. on windows a path that is not utf-8 is refused (exit code 1); on unix paths are bytes.

## log format

`--log <FILE>` writes one json object per line for every object the erase handles, after it is handled:

```json
{"schema_version":1,"time":"2026-10-22T10:00:00Z","path":"build/a.o","kind":"file","size":4096,"passes":1,"result":"ok","detail":""}
```

| field | values |
| --- | --- |
| `time` | utc, rfc 3339, whole seconds |
| `path` | the path as handled. names that are not utf-8 are written with replacement characters |
| `path_bytes` | only when the path is not utf-8, on unix: its raw bytes in lowercase hex (`61ff62` for `a`, `0xff`, `b`). windows paths stay lossy |
| `kind` | `file`, `dir`, `link`, `other` (fifos, sockets, unsupported windows reparse points, entries that could not be inspected); `device` or `partition` for a device run |
| `size` | bytes |
| `passes` | the number of passes for files; 0 for everything else |
| `result` | `ok`, `error`, `skipped`, `kept` or `refused` |
| `detail` | the warning or error text, empty when there is none |
| `verdict` | ordinary file runs: `weak` or `cosmetic`; `effective` is reserved and never issued automatically |
| `reasons` | array of assessment reasons, separate from the operation result |
| `facts` | `filesystem` (name or `null`), `medium` (`flash`, `rotational`, `unknown`), `compression` (`enabled`, `not_supported` or `unknown`), `snapshots` (`unknown`), `encryption` (`dm_crypt`, `ecryptfs`, `fscrypt`, `fscrypt_dm_crypt`, `none_detected` or `not_checked`), `other_copies` (`found`, `none_found` or `not_checked`), `copies` (array of `{"kind", "path"}` with `kind` one of `git_work_tree`, `sync_folder`, `trash`, `editor_backup`; empty unless `other_copies` is `found`), `placeholder` (array of `dataless`, `recall_on_open`, `recall_on_data_access`, `offline`; present only when the entry reports one; absence does not prove the data is local), and on macos and windows `volume` (see below) |

`medium`: `flash` comes from linux `queue/rotational` 0, macos diskutil `SolidState`, or an nvme bus on every windows disk extent. `volume` (macos and windows only, the last key of `facts`): `snapshots` is the volume's local snapshot or shadow copy count, or `null` when unknown, and is not linked to the object. `protection` is `filevault_on`, `filevault_off`, `bitlocker_on`, `bitlocker_off` or `unknown`; `_off` means key protection is reported off, not that the data is plaintext. snapshot and protection facts are read once per volume in a run, and only for `--dry-run --json`, `--explain` and `--log`; the medium is also read for the flash warning.

assessment fields are collected before rename or deletion, even though the line is written afterwards. directory assessments describe metadata only; children have their own records. redundant internal hard-link names record `passes: 0` and an unlink-only detail; these records do not claim that the remaining name was successfully overwritten. a macos dataless file (a cloud placeholder with no local data) also records `passes: 0` and a name-only detail: its name was removed, nothing was overwritten and the cloud copy is not erased. uninspected or skipped entries do not establish overwrite effectiveness. see [assessments](guarantees-and-limits.md#assessments). device records keep their existing format.

- the file is created with `create_new`, so an existing file is never overwritten. on unix it gets mode 0600, because the names can be sensitive.
- contents are never logged. a `--log` line is a record of what the tool did; it does not show that the data is unrecoverable (see [guarantees and limits](guarantees-and-limits.md#what---verify-proves)).
- `--dry-run` does not write it. a log path inside the erased tree is refused by device and inode of its directory chain. exit code 1.
- a line that cannot be written stops the erase: the remaining paths are not erased and the run ends with exit code 4.
- a line is written after its object is handled. a sigkill in the middle of an object leaves no line for it, although it may be partly erased.

## dry-run json

both the dry-run object and every log record include `schema_version: 1`. records from older versions have no version field. readers should ignore unknown fields within a supported version (such as `facts.volume`, added in 0.3.0); incompatible field changes will increment the schema version, independently of the program version.

`--dry-run --json` prints one line of json on stdout instead of the text summary:

| key | value |
| --- | --- |
| `paths` | array of the paths. names that are not utf-8 are written with replacement characters |
| `path_bytes` | on unix, present only when a path is not utf-8: an array matching `paths`, with lowercase hex for such paths and `null` for utf-8 paths |
| `passes` | number of passes |
| `files`, `dirs`, `links` | counts |
| `objects` | files, dirs and links together |
| `bytes` | total size. on windows, of the default data streams only |
| `hard_linked` | hard-linked files |
| `skipped` | mount points and other filesystems skipped |
| `refused`, `unreadable`, `other` | refused entries, entries that could not be read, special files |
| `excluded` | entries excluded by `--exclude` |
| `kept_dirs` | directories kept because of `--exclude` |
| `assessments` | array for inspected entries: `path`, optional unix `path_bytes`, `verdict`, `reasons`, `facts` with the meanings above |
| `assessment_coverage` | `incomplete` when entries were skipped, excluded, refused or unreadable; otherwise `visited_entries` |

`--json` is not supported for devices: that is exit code 1.

## progress

a progress line is drawn on stderr during long writes (the overwrite of a file, `--wipe-free`), only when stderr is a terminal, at most twice a second. `-q` turns it off. it never changes what is erased or the exit code.

## depth limit

recursive walks stop beyond 64 relative path levels: the preview reports deeper entries as not checked, the erase reports an error and keeps them. running out of file descriptors also stops the affected walk. `-f` does not lift these limits.

## man page and completions

the man page and shell completions come from a dev-only example. they are not part of the binary, so run it from a checkout:

```sh
cargo run --example gen_docs -- man target/docs
cargo run --example gen_docs -- completions bash target/docs
```

`completions` takes `bash`, `zsh`, `fish` or `powershell`. the directory is created if missing and the path of each file is printed.
