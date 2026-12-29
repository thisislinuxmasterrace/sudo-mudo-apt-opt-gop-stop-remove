# reference

this page is for looking things up: every flag, exit code and output format. to learn how a run goes, read [usage](usage.md) first. `sudo mudo apt opt gop stop remove --help` is the authoritative flag list; this page follows it and says what each option is for.

## flags

the tool has three modes. the first word after `remove` picks one:

```sh
sudo mudo apt opt gop stop remove [options] <path>...          # erase files and trees
sudo mudo apt opt gop stop remove free-space [options] <dir>   # erase the free space of a filesystem
sudo mudo apt opt gop stop remove check [options] <path>...    # report copies, erase nothing
```

[free-space](free-space.md) and [check](check.md) have their own pages. check also has its own flags, such as `--fail-on <kinds>`. a fourth name, `vault`, is reserved for a planned mode and is refused for now (exit code 2).

a mode name counts only as the very first word after `remove`, and only as an argument of its own. a mode name as the first path after options is a usage error. a file named `check` is written `./check` or put after `--`. when a file with the mode's name exists in the current directory, the mode still runs and prints `note: ./check exists; to erase that file, write ./check`.

| flag | default | what it is for |
| --- | --- | --- |
| `<path>...` | | the files to erase. a directory needs `-r`. required unless `--files-from` gives the paths. a block device switches the run to [device erase](devices.md), which is experimental and works on linux only (macos and windows refuse it) |
| `-r`, `--recursive` | off | erase a directory and everything in it. each path you name is one [target](usage.md#what-an-erase-does); what lies under a directory are its [entries](usage.md#trees) |
| `--exclude <GLOB>` | | keep the entries that match, such as `--exclude .git`. repeatable, and needs `-r`. see [exclude globs](#exclude-globs) |
| `--files-from <FILE>` | | read more paths from `FILE`, one per line, for lists made by `find` or a script. `-` reads stdin. see [path lists](#path-lists) |
| `-0`, `--null` | off | with `--files-from`: each path ends with a nul byte instead of a newline, as `find -print0` writes them. use it for names that contain newlines |
| `-n`, `--dry-run` | off | look first: print the [card](usage.md#reading-the-screen) (the preview screen) on stdout, then `dry run: nothing was erased`, and change nothing. it wins over `-y` without an error. `-n` used to count passes: see [upgrading](#upgrading-from-earlier-versions) |
| `--json` | off | for scripts: print one json object on stdout for every outcome, errors included. see [json output](#json-document) |
| `--read-back` | off | read each file back after writing it and compare it with the random bytes written. a file whose bytes differ is kept under its name, and the run ends with exit code 4. not for devices or free space. after a successful run, `read back: N files matched` follows the result line, with `, most likely from the cache, not the disk` on macos and windows. a match shows only what the filesystem returns now: see [what --read-back proves](guarantees-and-limits.md#what---read-back-proves) |
| `--log <FILE>` | | keep a record of what the run did, as json lines. the file must not exist yet. see [log format](#log-format) |
| `-y`, `--yes` | off | erase without the [confirmation question](usage.md#confirmation), the [typed confirmation](usage.md#typed-confirmation) of a large run included, for scripts and cron. on windows it closes listed holders only with `--kill-holders` and never schedules deletion at reboot. the card is still printed, and every [refusal](safety.md) still applies. a device's path must be typed even with `-y` ([devices](devices.md#confirmation)) |
| `-f`, `--force` | off | the same as `-y`. unlike `rm -f`, it never forces past a refusal |
| `--i-know-what-i-am-doing` | off | lift some refusals: [protected system paths](safety.md#protected-locations), [hard-linked files](safety.md#hard-links) when running as root and some [device refusals](devices.md#refusals). it prints a warning every time, and `-y` does not imply it |
| `--kill-holders` | off | windows only: close the programs that hold a locked file, so it can be erased (see [locked files](usage.md#locked-files-on-windows)). elsewhere it is an argument error (exit code 2) |
| `-v`, `--verbose` | off | show everything. see the list under this table |
| `-q`, `--quiet` | off | for scripts: no spinner, progress bar, progress lines or result line, and no card with `-y`. see [what -q, -y and -n print](#what--q--y-and--n-print) |
| `--color <WHEN>` | `auto` | `auto`, `always` or `never`, decided for stdout and stderr each. every mode takes it. see [colors and glyphs](#colors-and-glyphs) |
| `-h`, `--help` | | print help: `-h` short, `--help` long |
| `-V`, `--version` | | print the version |

`-v` adds three things:

- the card gets the [details](usage.md#details) that `?` shows at the question: every copy with its commands, the facts of each volume, what reaches the old blocks and everything that was not checked. suggested commands are printed, never run.
- during the erase, `pass 1/1: random` is printed before each file is written, and each entry is named once it is done: `erased <path> (<size>)` for a file, `removed <path>` for a directory or a link. on a terminal these lines appear above the progress bar.
- with `free-space -n`, it describes the volume that would be filled ([free-space](free-space.md#the-card)). for a device, it lists every fact read and how the drive's own erase commands work ([devices](devices.md#the-card)).

every erase writes exactly one [pass](usage.md#what-an-erase-does) of random data, and no option changes that: more passes reach nothing that one pass misses.

### what -q, -y and -n print

errors always print. so do the `not finished:` and `interrupted:` lines of a run that did not finish, and the warning that `--i-know-what-i-am-doing` let a protected path or device through. `-q` keeps the other warnings and notes too, such as `kept DIR: N entries excluded by --exclude`; only `--json` with `-y` or `-n` cuts stderr down to errors.

| run | the card | spinner, progress and result line | after the erase |
| --- | --- | --- | --- |
| no flag | on stderr, followed by the question | yes | `still there:` lists copies to check |
| `-y` | on stderr | yes | `still there:` |
| `-n` | on stdout, then `dry run: nothing was erased` | spinner only | nothing is erased |
| `-q` | on stderr, followed by the question | no | `still there:` |
| `-q -y` | not printed | no | one `warning: <path>: still there: ...` per target with copies left, then one `not checked:` line for the run |
| `-q -n` | the whole card on stdout | no | nothing is erased |
| `--json` with `-y` or `-n` | not printed: stderr gets errors only, the document says the rest | no | in the document |
| `--json` with the question | on stderr, followed by the question | yes | the document follows on stdout |

### argument errors

these combinations are refused with exit code 2 before any path is looked at:

| combination | message |
| --- | --- |
| `--exclude` without `-r` | `error: the following required arguments were not provided: --recursive` |
| `-0` without `--files-from` | `error: the following required arguments were not provided: --files-from <FILE>` |
| `--files-from -` without `-y` or `-n`: the answer to the question would have to come from the same stdin | `reading the list from stdin needs -y or -n: the answer to the question cannot come from stdin` |
| an option for erasing paths given to `free-space` (`-r`, `--exclude`, `--files-from`, `-0`, `--read-back`, `--i-know-what-i-am-doing`, `--kill-holders`) | `error: <flag> works only when erasing files`, such as `error: --read-back works only when erasing files` |
| an option that erases, skips a question or records an erase given to `check` (`-y`, `-f`, `-n`, `--log`, `--read-back`, `--i-know-what-i-am-doing`, `--kill-holders`) | `error: <flag> does not work with check, which erases nothing`, such as `error: -y does not work with check, which erases nothing` |
| a `--files-from` file given to `check`, which reads a list only from stdin | `error: check reads --files-from only from stdin (--files-from -)` |
| a mode name run together with more words in one argument, such as `'check x'`. this keeps a sudoers rule for `check` from leading to an erase ([check](check.md#running-check-without-a-password)) | `error: 'check x' is one argument: a mode word must be an argument of its own` |
| the reserved word `vault` | `error: vault is planned and not part of 0.5` |
| a run that would ask its question (no `-y`, no `-n`) while stdin or stderr is not a terminal | `error: cannot ask the question: stdin or stderr is not a terminal` |

## exit codes

codes 1, 2 and 3 mean that mudo stopped before erasing data. code 4 means the run did not finish. check the results before retrying.

| code | meaning |
| --- | --- |
| 0 | done |
| 1 | refused: stopped before anything changed |
| 2 | bad usage, found before anything changed |
| 3 | not confirmed: nothing changed |
| 4 | not finished. some paths may have changed |
| 5 | `check` only: a copy was found |
| 6 | `check` only: no copy was found, but some check gave no full answer |
| 130 | quit at once after a second ctrl+c |

other codes are not used now; treat an unknown code as a failure.

the checks run in this order: sudo (1), the five words (2), every other usage error (2), then the paths (1). so a run without sudo gets no other answer, and every usage error is found before anything changes.

### 0: done

- everything was erased.
- a dry run, also with `--json` or `-v`.
- `free-space` finished.
- `--help` or `--version`.
- directories were kept only because they hold entries that `--exclude` keeps. also `nothing to erase` when `--exclude` keeps every entry.

### 1: refused, nothing changed

`nothing was erased` is printed after the error.

- no sudo (see [invocation](usage.md#invocation)).
- a path you named: a missing path, a directory without `-r`, a [protected path](safety.md#protected-locations), a special file, a mount point, or a hard-linked file under root.
- a tree mudo could not count for confirmation. exclusions and known [depth limits](#depth-limit) are separate.
- a device: a [device refusal](devices.md#refusals), or `--read-back` or `-r` on a device.
- `free-space` on a file, a protected directory, a filesystem root, a read-only volume, or a tmpfs, ramfs, network, fuse or unrecognized filesystem; also a fill that could not write anything.
- a path list: an unreadable `--files-from` list, or an empty list when no other path is given.
- the log: a log file that already exists or lies inside a tree being erased, or a log that could not be created or could not take its `start` record or the first target's record after the answer.

### 2: bad usage

- an unknown flag, a [removed option](#removed-options), a wrong word among the five, or no paths.
- an empty path argument (`""`), or an `--exclude` pattern that is empty, `.` or absolute.
- any combination under [argument errors](#argument-errors), and `--kill-holders` outside windows.
- a question that cannot be asked because stdin or stderr is not a terminal. for a device on linux this holds also with `-f`, and the help line says to run it from a terminal instead of adding `-y`.

### 3: not confirmed

`nothing was erased` is printed.

- an answer other than `y`, `yes` or `?` at the [question](usage.md#confirmation).
- end of input (ctrl+d): `nothing was erased (no answer)`.
- a wrong name or entry count at the [typed confirmation](#typed-confirmation), or a wrong device path. the same for `free-space`.
- ctrl+c, sigterm or sighup at the question or before anything was changed, `-y` included.
- a declined windows lock-holder question while nothing was changed yet.

with `-y` there is no question, so code 3 comes only from a signal before the first change. a ctrl+c while the preview is still being counted, before the question, ends the process the default way, killed by the signal, with nothing erased. see [interrupts](usage.md#interrupts).

### 4: not finished

- the selection changed after the preview. mudo checks every target again before starting, even with `-y`. if this check fails, no target was erased. if a change is detected while working, earlier entries may already be gone.
- at least one path was not erased. this includes a mount point skipped inside a tree, an external hard link under root and a locked file that `-y` left in place.
- a declined windows lock-holder question after something was changed, or a declined reboot-deletion question, which comes only after a file's contents are erased.
- a log record could not be written after changes began, or the final `end` record failed after the work finished.
- a `--read-back` mismatch.
- a file changed size during the overwrite. it is kept under its name.
- `free-space` failed, or stopped because the fill wrote more than the volume size.
- the erase was interrupted. `interrupted:` is printed.

### 5 and 6: check

`check` returns 5 if it found a selected kind of copy. otherwise, 6 means a selected check was incomplete or some entries were unreadable. see [which checks count](check.md#exit-codes).

### 130: quit at once

a second ctrl+c, sigterm or sighup during the work prints `quit at once: ...` and exits at once. the file being erased does not get its name back, so it may stay under its [hidden name](usage.md#what-an-erase-does). on windows, native sudo can return its own exit status when the console is closed.

## json document

`--json` is for scripts and tools. stdout gets exactly one json object, on one line, for every outcome: a dry run, a finished or incomplete erase, a declined question, a refused path, a usage error, a missing sudo. the exit codes are the same as without it.

`--json` is looked for among the arguments before anything else is checked, so even the sudo refusal and a wrong word among the five give a document. `--help` prints text. exit code 130 leaves no document. a signal during `check` or a dry run can stop the process before it writes json. a write or flush error prints a diagnostic on stderr unless the reader closed the pipe. the exit code still describes the operation. reject missing or incomplete json even with exit code 0. `--version --json` prints a document with `mode: "version"` instead of the version line.

stderr keeps the same human errors as without `--json`. when the run asks its question, the card and the question stay on stderr and the document follows the work. with `-y` or `-n`, and in `check`, stderr gets errors only: see [what -q, -y and -n print](#what--q--y-and--n-print). a device is always confirmed by typing its path, so its card is shown also with `-y`.

human output shows names with control characters or bidi overrides (unicode characters that flip the direction of text) escaped, such as `bad\tname`. json and the log keep the real name.

this dry run of a file that git tracks and that has an editor backup next to it prints one line, spread out here for reading:

```sh
sudo mudo apt opt gop stop remove -n --json /home/ann/proj/.env
```

```json
{
  "schema_version": 2, "tool_version": "0.5.0", "mode": "erase", "dry_run": true,
  "outcome": "previewed", "exit_code": 0,
  "targets": [{
    "path": "/home/ann/proj/.env", "kind": "file",
    "counts": {"files": 1, "dirs": 0, "links": 0, "other": 0, "bytes": 9},
    "coverage": {"complete": true, "excluded": 0, "kept_dirs": 0, "skipped_mounts": 0,
                 "refused": 0, "unreadable": 0, "special": 0, "depth_limited": false},
    "hard_linked": 0,
    "verdict": {"level": "unknown", "causes": ["medium_unknown", "lvm"]},
    "facts": {"filesystem": "ext4", "mount": "/", "medium": "unknown", "compression": "not_supported",
              "encryption": "none_detected", "protection": null, "trim": "plain",
              "journal": "ordered", "lvm": true, "key": null},
    "copies": [
      {"kind": "git", "root": "/home/ann/proj", "tracked": true, "staged": false, "in_history": true,
       "erased_with_target": false, "remote": "not_seen", "fails": true},
      {"kind": "editor_backup", "path": "/home/ann/proj/.env~", "fails": true}
    ],
    "not_checked": ["git_clones_and_forks", "earlier_versions_in_free_space", "backup_tools", "swap"],
    "could_not_check": [],
    "result": null
  }],
  "totals": {"targets": 1, "files": 1, "dirs": 0, "links": 0, "bytes": 9},
  "errors": []
}
```

`schema_version` is the version of this format, 2, not of the program, and it is separate from the log's. fields and values may be added within a version, so a reader ignores fields and values it does not know, and treats a `verdict.level` it does not know as `unknown`. a rename or a removal raises the version.

| key | value |
| --- | --- |
| `tool_version` | the program version |
| `mode` | `erase`, `free_space` (`free-space`), `check`, `device` (a disk or partition: erased on linux, refused by its name on macos and windows; also devices mixed with files and a link to a device, both refused), `version`, or `none` for an error before the mode is known (sudo, the five words, the arguments) |
| `dry_run` | whether the run was meant to change nothing. `false` in `check`, which has no dry run and changes nothing anyway |
| `outcome` | the exit code in words: `previewed` (0, dry run), `done` (0), `refused` (1), `usage_error` (2), `declined` (3), `incomplete` (4) or `interrupted` (4 after a signal). for `check`: `none_found` (0), `found` (5) or `not_fully_checked` (6) |
| `exit_code` | the exit code of the process |
| `fail_on` | `check` only: the kinds it fails on, in the order given |
| `targets` | one object per target, once every path and the log passed their checks. empty when a check refused the run. a log that cannot be created after the answer still ends the run with exit code 1, with the targets listed |
| `totals` | `targets`, `files`, `dirs`, `links` and `bytes` over every target of an erase or a check; `null` otherwise |
| `errors` | every error the run printed, in order: `code`, `path` (or `null`), `message` (the human text without the program name) and `help` (or `null`) |

### a target of an erase

`check` uses the same fields, with `result: null`. it applies `fail_on` to each copy and leaves earlier versions in free space out of `not_checked`.

| key | value |
| --- | --- |
| `path`, `path_bytes` | the path as given. `path_bytes` only when the path is not utf-8, on unix: its raw bytes in lowercase hex, as in the log |
| `kind` | `file`, `dir`, `link` or `other` |
| `counts` | `files`, `dirs`, `links`, `other` (special files) and `bytes`, as the walk counted them |
| `coverage` | whether the walk saw every entry. `complete` is false when anything was left out: `excluded`, `kept_dirs`, `skipped_mounts` (other filesystems), `refused`, `unreadable`, `special`, or `depth_limited` (deeper than the [depth limit](#depth-limit)) |
| `hard_linked` | files that also have other names ([hard links](safety.md#hard-links)) |
| `verdict` | whether an overwrite reaches the old blocks on this storage: `level` and `causes`, see [verdict](#verdict) |
| `facts` | what the tool found out about the disk and filesystem, see [facts](#facts). facts never allow an erase by themselves |
| `copies` | [copies of known kinds](guarantees-and-limits.md#copies-of-known-kinds), see [copies](#copies) |
| `not_checked` | places this target was not checked for, in the order the card names them, see [not checked](#not-checked-and-could-not-check) |
| `could_not_check` | checks that ran but gave no answer, see [not checked](#not-checked-and-could-not-check) |
| `result` | `null` in a dry run and for a target the run did not reach. an interrupted entry counts once in `failed` for its target. the counts include `erased` (files overwritten and removed), `removed` (names removed without an overwrite), `kept` (entries left in place, also a directory kept because an entry inside it failed), `failed` and `names_at_reboot` (windows), and `read_back` (`{"match", "mismatch", "cache_dropped"}` with `--read-back`, otherwise `null`; `match` counts successfully erased files whose bytes matched. `cache_dropped` is true only on linux when `match` or `mismatch` is nonzero. it records a request the kernel can ignore. a later delete failure does not count as a match) |

a free-space target has `path`, `kind: "free_space"`, `free_bytes` (or `null`) and a `result` that is `null` unless the fill completed. a completed fill reports `{"written"}` even if the last log record failed. on linux, a positive or incomplete [trash count](free-space.md) adds `trash` with `files`, `logical_bytes` and `incomplete`. when `incomplete` is `true`, the counts cover only the entries mudo could verify. each top-level regular file name contributes its length, so two hard links count twice. folders and their contents do not count. `could_not_check` lists gaps such as `trash` or a failed snapshot count. the field is absent when there are no gaps. an incomplete count does not change the preview's exit code.

a device target has `path`, `kind` (`device` or `partition`), `counts.bytes` and a `result` like an erase target's.

### verdict

the verdict is the one line of the card that says whether overwriting this file on this storage writes over the old physical blocks. the [verdict line](guarantees-and-limits.md#the-verdict-line) explains how to read it. no level says the old data is gone.

| `level` | the card says | meaning |
| --- | --- | --- |
| `in_place` | `· overwrite writes in place: ...` | the filesystem writes the file's current blocks in place, on a disk that reports itself rotational. earlier versions that an editor or a save wrote elsewhere may still sit in free space |
| `may_miss` | `! overwrite may miss old blocks: ...` (`old copies` for memory) | an ssd, a data journal or memory can keep old data elsewhere |
| `will_not_reach` | `! overwrite will not reach old blocks: ...` | the storage writes new data somewhere else |
| `unknown` | `? cannot tell if overwrite reaches old blocks: ...` | the tool cannot tell. readers also treat an unknown level as this |
| `link_only` | `· removes the link only; <target> is not touched` | a symbolic link or a junction |
| `name_only` | `· no local data. removing the name may delete the file online` | every file is a cloud placeholder with no local data |

the causes are checked in groups, from the top of this table down, and the first group that has a cause decides the level, even when a later group would be worse. `causes` lists every cause found in that group, in the order below; the card shows the first one. `<fs>` stands for the filesystem's name.

| cause | level | the card says |
| --- | --- | --- |
| `link` | `link_only` | the link line above |
| `placeholder` | `name_only` | the placeholder line above |
| `copy_on_write` | `will_not_reach` | `<fs> is copy-on-write`, or `<fs> is log-structured` for f2fs, nilfs2 and ubifs |
| `overlay` | `will_not_reach` | `overlay copies the file up; the lower layer is never written` |
| `shared_blocks` | `will_not_reach` | `<fs> keeps them for other files` |
| `compression` | `will_not_reach` | `<fs> compresses this file` (or `these files`) |
| `read_only` | `will_not_reach` | `<fs> is read-only` |
| `network` | `unknown` | `<fs> is a network filesystem; the server writes`; for a windows drive under wsl (`facts.filesystem: "drvfs"`: wsl 1 drvfs, or a wsl 2 9p mount with `aname=drvfs`) `a windows drive seen through wsl; run mudo on windows for its facts` |
| `remote_drive` | `unknown` | `<drive> is a remote drive; the server writes` |
| `fuse_or_unknown` | `unknown` | `<fs> is fuse or unrecognized` |
| `fs_unreadable` | `unknown` | `the filesystem type could not be read` |
| `flash` | `may_miss` | `ssd (<disk>), <fs>` |
| `memory` | `may_miss` | `<fs> lives in ram; old pages may be in swap` |
| `data_journal` | `may_miss` | `<fs> journals file data (data=journal)` |
| `shared_blocks_unknown` | `unknown` | `could not check for shared blocks on <fs>` |
| `medium_unknown` | `unknown` | `<mount> does not report its disk type` |
| `lvm` | `unknown` | `lvm volume; its snapshots are not checked` |
| `device_layer` | `unknown` | `a device-mapper or loop layer sits under <fs>`, or `the device layers under <fs> could not be read` |
| `journal_unknown` | `unknown` | `the journal mode of <fs> could not be read` (ext3 or ext4) |
| `rotational` | `in_place` | `reported rotational, <fs>` |

### facts

| key | values |
| --- | --- |
| `filesystem` | its name, such as `ext4`, or `null` |
| `mount` | the mount point, or `null` |
| `medium` | `rotational` (the disk reports that it spins), `flash` or `unknown` |
| `compression` | `enabled`, `not_supported` (the filesystem has no transparent compression) or `unknown` |
| `encryption` | `dm_crypt`, `ecryptfs`, `fscrypt`, `fscrypt_dm_crypt` (both), `luks_container` (a luks mapping over a loop device, so a container file), `none_detected` or `not_checked` |
| `protection` | macos and windows: `filevault_on`, `filevault_off`, `bitlocker_on`, `bitlocker_off`, `bitlocker_suspended`, `bitlocker_converting`, `bitlocker_used_space_only` or `unknown`. `off` means the system reports key protection off, not that the data is plaintext. `bitlocker_suspended`: the volume is encrypted, but its key is stored unprotected on it until protection is resumed, so anyone with the disk can read it. `bitlocker_converting`: encryption or decryption is running or paused, and part of the volume is plain. `bitlocker_used_space_only`: only the space in use was encrypted and the free space was not wiped since, so blocks freed before encryption may hold plain data. `null` on linux |
| `trim` | linux block filesystems: whether freed blocks can be discarded ([trim](guarantees-and-limits.md#by-kind-of-storage)). `plain` (every layer below accepts discard), `online` (the mount discards freed blocks as they are released), `may_fail` (a layer could not be read or does not pass discard) or `refused` (no layer accepts discard). `null` elsewhere |
| `journal` | the data journal mode of ext3 or ext4: `ordered`, `writeback`, `journal` (file data goes through the journal too) or `unknown`. `null` for a filesystem without this mode |
| `lvm` | `true` when an lvm logical volume is under the filesystem |
| `key` | a key whose destruction would make the target unreadable, see [facts.key](#factskey) |

#### facts.key

`facts.key` names a key whose destruction would make the target unreadable to anyone without a copy of it. it is `null` when none was found, and none found is not proof that no key protects the target. finding it only reads: fscrypt metadata, sysfs, and for a container file on btrfs or zfs the same time-limited snapshot count as `copies`. nothing is written or destroyed. macos reports no key facts yet.

when not `null` it has two members, either of which can be `null`:

- `fscrypt` (linux: ext4, f2fs and ubifs):
  - `folder`: the topmost directory on the target's filesystem with the target's fscrypt policy, which every file below it shares, with links resolved.
  - `key`: `present` or `absent` in the filesystem's keyring, or `unknown` (a v1 key may sit in a keyring the filesystem does not see).
- `container` (linux):
  - `kind`: `luks` (the target's filesystem is on a luks mapping over a loop device).
  - `path`: the container file. `null` when it cannot be named: the loop device's backing file is not a regular file here, or the mapping sits on raid, lvm or several devices over loop devices, so no one file holds it.
  - `mapping` (such as `/dev/mapper/vault`, or `null`) and `mount` (or `null`).
  - `key`: `present` (the container is open), and `confidence`: `high`.
  - `place`: what was found where the container file lives. `sync` is the sync folder above it, or `null`. `snapshots` is `{"tool", "scope", "count"}` like a snapshot copy, or `null`. `could_not_check` lists `btrfs_snapshots` or `zfs_snapshots`.
- `container` (windows):
  - `kind`: `bitlocker_vhdx` (bitlocker protection is on for the target's volume, `bitlocker_on` or `bitlocker_used_space_only`, and every disk under it is a mounted virtual disk file, vhd or vhdx).
  - `path`, `mapping` and `mount`: `null`, since the virtual disk file is not named.
  - `key`: `present` (the volume is unlocked), and `confidence`: `medium`.
  - `place`: empty.

### copies

`copies` lists other places the same data may still exist, of the kinds the tool knows how to look for. a finding never adds a target. copies already selected, including files inside a selected tree, can be erased. an empty list cannot rule out other copies. on unix, a non-utf-8 `path` or `root` also has `path_bytes` or `root_bytes` in lowercase hex. each copy has `kind` and `fails`:

- in an erase, `fails` marks a copy tied to the target. it is false for snapshots, a repository erased with its history or a path inside the trash. the [`anyway` question](usage.md#confirmation) also leaves out local copies covered by this erase. json still lists them.
- in `check`, `fails` is true for a copy that made the run exit 5: a copy tied to the target whose kind is in `fail_on`, or snapshots when `snapshots` is.

| kind | fields and meaning |
| --- | --- |
| `git` | a repository that holds the target's data. see [git copies](#git-copies) |
| `editor_backup` | `path`: a non-empty regular file next to a named file, under a backup, swap or auto-save name: `name~`, `.name.swp`, `.name.swo`, `name.bak`, `name.orig`, `#name#`. links and empty files are not listed. the emacs lock `.#name` means the file is open in an editor; it holds no data, so it is not listed |
| `sync` | `root` and `provider`: a folder of a sync client above the target, or a syncthing folder (one that holds `.stfolder`) above or inside a tree. see [sync folders](#sync-folders) |
| `trash` | `root` alone means the target is inside a trash folder. a [matching entry on linux](check.md#linux-trash-and-thumbnails) also has `path` (the item in the trash) and `trashed_on` (the recorded local date as `yyyy-mm-dd`, or `null` if unknown) |
| `thumbnail` | `path` of the cached png for this exact file address on linux. the image can be out of date |
| `cloud` | `count` of cloud placeholder files and `state`: `no_local_data` (macos: no local data, removing the name may delete the online file), `may_recall` (windows: a plain file marked offline or recall on access, which may be downloaded first) or `refused` (windows: a placeholder that a cloud provider manages as a reparse point, which is not erased). a target can have one `cloud` copy per state |
| `shared_blocks` | linux, on xfs and ocfs2: `count` of files with at least one shared block, for example after `cp --reflink`. the block map cannot identify the other file or tell whether all the bytes match. mudo reads only the block map |
| `snapshots` | only with a count above 0: `scope` `volume` with `tool` `tmutil` (macos) or `vss` (windows), `scope` `subvolume` with `btrfs` (the direct snapshots of the target's subvolume) or `scope` `dataset` with `zfs` (linux: the snapshots of the dataset that holds the target, as the mount table names it), and `count` |

#### git copies

every erase and every `check` asks git about each target inside a work tree. a `git` copy has these fields:

- `root`: the work tree, as its real path (links resolved on unix).
- `tracked`: the path is in the index.
- `staged`: git reports a staged addition at a path absent from history. `git add -N` alone gives `tracked: true` and `staged: false` in a complete check.
- `in_history`: a commit reachable from a ref or reflog entry changed the path. this can include an old stash or a commit replaced by an amend.
- `files`, for a tree: how many distinct paths under it are tracked or in the history.
- `remote`: `seen` when a fetched remote branch has the path, as of the last fetch, `not_seen`, or `unknown`.
- `erased_with_target`: the erase takes the repository's history along.

`tracked`, `staged`, `in_history` and `files` are `null` when git was not asked or could not tell, and `remote` is then `unknown`. a file that git neither tracks nor has in its history is no copy, and neither is a path that merely lies inside a work tree. a git copy counts when `tracked`, `staged` or `in_history` is true or `files` is above 0. for `check`, `fails` also requires `git` in `fail_on`.

`erased_with_target: true` means the walk covers the whole local `.git` directory. the other answers are `null` and `remote` is `unknown`. this finding alone does not fail `check`. linked work trees and submodules can keep their history elsewhere. their `.git` file names that location.

- when that history is inside a `.git` directory that the same erase removes, it goes with the tree too.
- if history lies elsewhere, or the walk skips even part of `.git`, mudo asks git about the files. an exclusion elsewhere in the tree does not by itself keep the history.

how git is asked:

- mudo matches literal paths in `git ls-files` and `git log`. for new index entries it checks for additions with `git diff --cached --ita-invisible-in-index`. spaces and wildcards in file names are data.
- all the queries of one repository share five seconds in a run, all the repositories of a run share fifteen, and a tree's distinct paths are held in bounded memory. past either limit the answer is `could_not_check: git`, never a guessed count. mudo queries up to four nested repositories per tree whose history may remain. additional ones give `git_repository_limit`.
- the history is every ref and every reflog entry (`git log --all --reflog`), so an amended or reset commit and an older stash entry count, side branches that were merged included. renames, objects that nothing reaches any more and changes made in merge commits are not looked at.
- git never fetches: the missing objects of a partial clone make the answer `git_unavailable`.
- on unix git runs as the invoking user, so a repository owned by someone else gives no answer, and neither does a missing git: both are `could_not_check: git_unavailable`.
- on unix the ancestors are read at their real place, so a target reached through a linked directory or `..` is found in its work tree. when the same entry has several names in git, mudo can report the finding without a suggested command.

#### sync folders

`provider` is `dropbox`, `onedrive`, `google_drive`, `icloud_drive`, `nextcloud`, `owncloud`, `syncthing`, `box`, or `unknown` for a macos `~/Library/CloudStorage` folder of another client. roots are known by name:

- `Dropbox`, `Dropbox (…)`, `OneDrive`, `OneDrive - …`, `Google Drive`, `iCloud Drive`, `iCloudDrive`, `Nextcloud` and `ownCloud`.
- `com~apple~CloudDocs` and the folders of `~/Library/Mobile Documents`.
- the macos `~/Library/CloudStorage` folders: `OneDrive-…`, `GoogleDrive-…` and its `My Drive`, `Dropbox…`, `Box-…`.
- the `My Drive` folder of a google drive letter.

a `CloudStorage` or `Mobile Documents` folder counts only inside a folder named `Library`. clients change their folder names, so a root under another name is not found.

### not checked and could not check

`not_checked` lists places this target was not checked for, in the order the card names them:

| code | the card says |
| --- | --- |
| `excluded_entries` | `what --exclude keeps (N entries)` |
| `unreadable_entries` | `N unreadable entries` |
| `other_filesystems` | `N entries on other filesystems` |
| `git_clones_and_forks` | `other clones and forks` |
| `sync_other_devices` | `other devices on this account` |
| `earlier_versions_in_free_space` | `earlier versions in free space` |
| `backup_tools` | `backup tools` |
| `swap` | `swap` |
| `trash` | `the trash` on macos |
| `recycle_bin` | `the recycle bin` |

`could_not_check` lists checks that gave no answer or only a partial one. keep any matches already in `copies`. the card names them first under `not checked:`:

| code | the card says | why |
| --- | --- | --- |
| `local_snapshots`, `shadow_copies`, `btrfs_snapshots`, `zfs_snapshots` | `local snapshots (could not count)`, and so on | the tool was missing, failed, timed out or printed more than its [limit](#time-limits) |
| `target_metadata` | `target metadata (could not read)` | the target disappeared or changed kind after the walk |
| `git_repository_limit` | `git (nested repository limit reached)` | the tree exceeded the [git query limit](#git-copies) |
| `git` | `git (timed out)` | git ran out of its time or printed more than its limits |
| `git_unavailable` | `git (no answer)` | a work tree is there, but git is missing or failed, or the invoking user may not read its repository |
| `git_history_shallow` | `git history (shallow clone)` | a shallow clone, whose older history is not there to look in |
| `path_copies` | `git, editor backups and sync folders (path could not be checked)` | windows could not read the target metadata or the target is a reparse point that mudo cannot safely follow |
| `cloud` | `cloud placeholders (windows may hide their attributes)` | windows could not make the attributes visible. file erasure stops before writing |
| `shared_blocks` | `shared blocks (could not read)` | the block map of some files on xfs or ocfs2 could not be read |
| `trash` | `trash (incomplete search)` | linux could not check a trash location, a record or its entry, or reached a [limit](#time-limits) |
| `thumbnail` | `thumbnails (incomplete search)` | linux could not check a thumbnail folder or candidate png, or reached a [limit](#time-limits) |

### error codes

| group | codes |
| --- | --- |
| invocation and arguments | `not_sudo`, `wrong_words`, `usage`, `removed_option`, `needs_yes`, `needs_terminal`, `windows_sudo_off`, `windows_sudo_new_window`, `windows_sudo_input_disabled`, `windows_sudo_missing`, `windows_sudo_not_parent` |
| the paths | `not_found`, `is_directory`, `protected_path`, `filesystem_root`, `mount_point`, `hard_link`, `special_file`, `device`, `devices_mixed`, `not_a_directory` |
| `free-space` | `memory_filesystem`, `network_filesystem`, `fuse_filesystem`, `unknown_filesystem`, `remote_drive`, `nothing_written` |
| the log and path lists | `log_exists`, `log_inside_target`, `log_create_failed`, `log_write_failed`, `list_unreadable`, `no_paths` |
| during the erase | `selection_changed`, `io`, `locked`, `read_back_mismatch`, `read_back_failed`, `interrupted` |

codes may be added; treat an unknown one like `io`.

```json
{"schema_version":2,"tool_version":"0.5.0","mode":"erase","dry_run":false,"outcome":"refused","exit_code":1,"targets":[],"totals":null,"errors":[{"code":"protected_path","path":"/etc","message":"/etc is a protected system path","help":"add --i-know-what-i-am-doing to erase it anyway"}]}
```

the refusals of a file or tree follow the `error:` / `note:` / `help:` shape on stderr, name the target by its absolute path and end with `nothing was erased`. `message` is the `error:` line and `help` the `help:` line:

| code | message | note and help |
| --- | --- | --- |
| `protected_path` | `<path> is a protected system path` | `help: add --i-know-what-i-am-doing to erase it anyway` |
| `is_directory` | `<path> is a directory` | `help: sudo mudo apt opt gop stop remove -r -- <quoted path>` |
| `filesystem_root` | `/ is a filesystem root`, or `<path> names '.' or '..'` | `note: no option allows erasing a root, '.' or '..'` |
| `hard_link` | `<path> has N other names (hard links)` | `note: erasing the contents empties every name; as root this is done only when every name is inside the same erased tree`, `help: add --i-know-what-i-am-doing to erase it anyway` |
| `mount_point` | `<path> is a mount point (another filesystem starts here)` | preview a fill from a folder on that volume with `free-space -n .` |

## log format

`--log <FILE>` keeps a record of what the run did, for an audit trail or a script that checks it afterwards. it is a record, not proof that the data is unrecoverable: see [what --read-back proves](guarantees-and-limits.md#what---read-back-proves). file contents are never logged.

the log is json lines, one object per line, in log format version 2: every record has `schema_version: 2`, the version of the log format, separate from the program's version and from the json output's. fields and values may be added within a version, so a reader ignores what it does not know; a rename or a removal raises it. this version writes version 2 only; [upgrading](#upgrading-from-earlier-versions) says how a reader of version 1 moves on.

each record has a `type`:

1. one `start` record.
2. for each target, a `target` record, followed by one `entry` per object the erase handles, written after it is handled. on linux and macos, a file's `entry` is preceded by a `started` record, written once the file is under its hidden name and before its first byte is overwritten.
3. one `end` record, once the run has its exit code.

a log without `end` belongs to a process that was killed (exit code 130 included) or crashed, or whose log could not be written to the end. a `started` record without an `entry` for its `path` names the file such a run left behind: it may be partly overwritten under the `hidden` path. check that the path still exists: a kill between the delete and the `entry` leaves a record for a file that is gone, and a kill between the rename and the record leaves a hidden file without one. windows writes no `started` records. without one, check the last error or quit message for a path and look in the original directory, including hidden files. without a reliable record there may be no way to identify the file. leave an uncertain candidate alone.

```json
{"schema_version":2,"type":"start","time":"2026-12-01T10:00:00Z","run_id":"5f0c9a2e4b7d41c8a3e6f0b1d2c3e4f5","tool_version":"0.5.0","mode":"erase","read_back":true,"paths":["/home/ann/keys"]}
{"schema_version":2,"type":"target","path":"/home/ann/keys","kind":"dir","counts":{…},"coverage":{…},"hard_linked":0,"verdict":{"level":"in_place","causes":["rotational"]},"facts":{…},"copies":[],"not_checked":["earlier_versions_in_free_space","backup_tools","swap"],"could_not_check":[]}
{"schema_version":2,"type":"started","time":"2026-12-01T10:00:00Z","path":"/home/ann/keys/id_old","hidden":"/home/ann/keys/.34b8d0abee89a9e2"}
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
| `mode` | `erase`, `free_space` or `device`, as in the json output |
| `read_back` | whether `--read-back` was given |
| `volume` | `free-space` only: the directory whose filesystem is filled |
| `paths` | the targets in the order they are erased, as given. names that are not utf-8 are written with replacement characters (their `target` and `entry` records carry `path_bytes`) |

`target` repeats a [target of the json output](#a-target-of-an-erase) without its `result`: `path`, `kind`, `counts`, `coverage`, `hard_linked`, `verdict`, `facts`, `copies`, `not_checked` and `could_not_check` for a file or tree; `path`, `kind` (`device` or `partition`) and `counts.bytes` for a device. the target is assessed once, before the question, by the same pass that builds the card and the json output. the record is written right before the target's entries, so a target that the run never reached has no record; `start` still names it.

`entry`:

| field | values |
| --- | --- |
| `path` | the path as handled. names that are not utf-8 are written with replacement characters |
| `path_bytes` | only when the path is not utf-8, on unix: its raw bytes in lowercase hex (`61ff62` for `a`, `0xff`, `b`). windows paths stay lossy |
| `kind` | `file`, `dir`, `link`, `other` (fifos, sockets, unsupported windows reparse points, entries that could not be inspected); `device` or `partition` in a device run |
| `size` | bytes |
| `result` | `erased` (the data was overwritten and the name removed), `removed` (the name was removed without an overwrite: directories, links, other names of a file inside the tree, files with no local data), `kept` (a directory that holds an excluded entry, or an entry that failed or was refused), `skipped` (excluded, or a mount point inside a tree), `refused` (refused before it was touched) or `failed` |
| `overwritten` | `true` for a completed overwrite, `false` when nothing was written, `null` if writing may have stopped part way. a read-back mismatch in a named ntfs stream leaves this `null` for the whole file |
| `read_back` | `match` for an erased file with `--read-back`, `mismatch` for a file kept because the bytes read back differed, otherwise `null` |
| `name_removal` | windows only, and only for a file whose name goes at the next reboot: `at_reboot` |
| `detail` | a code or `null`, see below |

`detail` codes:

- `excluded`: `--exclude` kept the entry.
- `holds_excluded`: a directory kept because it holds an excluded entry.
- `holds_failed`: a directory kept because an entry inside it failed or was refused; that entry has its own code.
- `mount_boundary`: a mount point inside a tree, skipped.
- `special_file`: a fifo, socket or device file, refused.
- `internal_hard_link`: another name of a hard-linked file whose every name is inside the erased tree. the data is overwritten through one name and the other names are removed.
- `cloud_placeholder`: a macos file with no local data whose name was removed, or a refused windows placeholder.
- `hard_link_allowed`: a hard-linked file erased under root because `--i-know-what-i-am-doing` allowed it.
- the error code of a failure, as in the json `errors[]`: `interrupted`, `io`, `locked`, `read_back_mismatch`, `hard_link`, and so on. treat an unknown code like `io`.

`started` (linux and macos):

| field | values |
| --- | --- |
| `time` | as in every record but `target` |
| `path`, `path_bytes` | the file, as in its `entry` |
| `hidden`, `hidden_bytes` | the path used during the overwrite. it names the resolved directory, even if a symlink led there, and a random name such as `.34b8d0abee89a9e2` |

if this record fails, mudo leaves the contents untouched and tries to put the name back. if that fails, check the path in the error.

`end`:

| field | values |
| --- | --- |
| `outcome`, `exit_code` | as in the json output |
| `erased`, `removed`, `kept`, `failed` | the entries above by `result`: `kept` counts kept and skipped entries, `failed` failed and refused ones |
| `written` | `free-space` only, instead of the counts: the bytes the fill wrote, `null` when it was interrupted or failed. a `free-space` log has no `target` or `entry` records |

an entry records what was done, not what an overwrite reached: the target's `verdict`, `copies` and `not_checked` say that. an `internal_hard_link` name records `removed` and does not claim that the remaining name was overwritten. a macos file with no local data records `removed` with `cloud_placeholder`: nothing was overwritten locally. deletion can sync to other devices. see [the verdict line](guarantees-and-limits.md#the-verdict-line).

rules for the log file:

- before the question, the log path is checked: it must not exist, and it must not lie inside a tree being erased (compared by the device and inode of its directories, so another spelling of the path does not help). either problem stops the run with exit code 1. a dry run skips these checks, writes no log and says `--log is not written in a dry run`.
- right after the answer, the file is created only if it does not exist, so an existing file is never overwritten. on unix it gets mode 0600, because the names can be sensitive, and the run says so in a note. if the user who invoked sudo owns the enclosing directory, mudo gives that user ownership of the open log file. otherwise the log stays with root. if the transfer fails, mudo stops before erasing. if the log cannot be created or cannot take its `start` record, the run stops with exit code 1 and nothing changed, and a file that was created is removed.
- a failed write stops further erasure, including removal of parent directories. mudo tries to trim the log to its last complete record. a target record that fails before any change or other failure gives exit code 1. a failure after changes gives 4. mudo writes `end` before printing success. if that write fails after the work finished, mudo reports the completed work and exits 4.
- an entry is written after its object is handled. a sigkill in the middle of an object leaves no entry for it, although the object may be partly erased.

## progress

progress goes to stderr. it never changes what is erased or the exit code.

| stderr | what is shown |
| --- | --- |
| a terminal whose `TERM` is not `dumb`, no `-q` | a spinner while the targets and their copies are checked, then one bar for the whole erase, fill or device write |
| not a terminal, or `TERM=dumb` | no animation. a run longer than ten seconds prints a line at each tenth: `progress: 40% 87 of 212 gib, 152 mib/s, 13:40 left` |
| `-q`, or `--json` with `-y` or `-n` | nothing |

- the spinner, `| checking 1,291 entries and nearby copies` (a braille frame where glyphs are unicode), appears after half a second. its count grows only when an entry is counted, so a check that hangs shows a count that stays still. it is erased before the card or any other line.
- the bar appears after half a second and is redrawn at most ten times a second: `erasing  [######----]  61%  1.4/2.3 gib  210 mib/s  0:04 left  blobs/7f3a.pack` (`━─` where glyphs are unicode). the time left appears after three seconds.
- the name at the end of the bar is the entry being written, relative to its target. it is cut in the middle when it does not fit, measured in terminal columns: wide cjk characters and emoji take two, and an accent stays with its letter. it is the only path that is ever shortened.
- the width is read from the terminal at each drawing. when space runs out, the name goes first, then the speed, then the bar; under 15 columns nothing is drawn. `NO_COLOR` takes only the color away. on windows a console that refuses escape sequences gets ascii and no color, and the bar is still redrawn with `\r`.
- every other line is printed after the bar is blanked, so the two never share a line; `-v` lines appear above it. no animation is drawn while a question is open.
- when the run ends, the result takes the bar's place: `erased 1 directory (1,291 entries, 2.3 gib) in 11 s` (no time under a second), or for a fill `erased the free space of /home: 212.0 gib written in 23 min 18 s; temporary files removed`.
- when `--exclude` kept directories because they hold excluded entries, not every target was removed, so the result counts entries instead: `erased 3 of 4 entries in 2 s; 1 directory kept because of --exclude`, or `nothing was erased: 1 directory kept because of --exclude` when every entry was excluded.
- after the result, `still there:` lists copies to check. if the erase failed and the preview found linux trash entries or thumbnails, the heading is `copies to check (original paths):`. a [failed restore](usage.md#reading-the-screen) can leave a different name.
- a run with failed entries prints one `error:` per entry, and then, instead of the result, `not finished: erased 1,286 of 1,291 entries; kept 1 file and the 4 directories that hold it`. the total includes refused fifos, sockets and devices. if the run stopped early, it can also include entries never reached. `help: the disk reported an i/o error; check its health first` follows when the disk reported one.
- the first signal stops the progress bar. while a file is being written, `stopping:` warns that it may be partly overwritten. `interrupted:` gives the counts and the path to inspect, which can be a hidden name. review the remaining paths with `-n` before retrying. see [interrupts](usage.md#interrupts).
- a second signal writes `quit at once: the file being written may stay partly overwritten under a hidden name in its directory` and exits with 130. on linux and macos, while a file is being written under its hidden name, the line ends with that path instead: `... partly overwritten as <dir>/.<hidden name>`.

## card layout

the [card](usage.md#reading-the-screen) is built so that the confirmation question fits on an 80 by 24 terminal. each part has a limit. what does not fit is counted in an `and N more` line, which ends in `(? lists them)` at the question, `(-v lists them)` in a dry run or with `-y`, and `(listed below)` with `-v`:

```
    and 1 more (-v lists them)
```

| part | limit |
| --- | --- |
| targets | up to three, each with its counts and size, then `and N more` |
| fact rows (`·`) under the targets | up to two rows for the whole card: what `--exclude` keeps (with up to three of its patterns), hard links and whether their other names are inside the erased tree, compressed files, the fscrypt folder or luks container that holds the target |
| copies of known kinds | up to three kinds with one suggested action each, in up to seven rows counting the heading, the commands and `and N more`. or `no copies of known kinds found` with the checks that gave a full answer, such as `(git, editor backups, sync)`, and a line for git when it could not check |
| verdict | one line: the worst verdict of the run, with the number of targets it covers when there are several, such as `(2 paths)`, and the number of other verdicts after it. a link or a placeholder with no local data touches no data, so it ranks last |
| not checked | two to four places, the checks that gave no answer first, then `, and N more` |

rows are counted as an 80-column terminal wraps them. paths and commands are never cut or broken, even when they are longer than a row. on a terminal the lines wrap at its width; a pipe gets one line per item.

## colors and glyphs

color only helps the eye; the text says the same without it. on a terminal:

- the question is bold.
- `!`, `?` and the labels that ask for attention are yellow.
- `error:` is red.
- `help:` and commands to copy are cyan.
- the facts of the details are dim.

stdout and stderr are decided apart, so `-n ... | less` keeps color on stderr only. for each stream, the first rule that applies wins:

1. `--color always` or `--color never`.
2. a non-empty `NO_COLOR` turns color off.
3. `FORCE_COLOR` or `CLICOLOR_FORCE`, set to anything but empty or `0`, turns it on.
4. `CLICOLOR=0` turns it off.
5. otherwise color goes only to a terminal whose `TERM` is not `dumb`.

sudo's default `env_reset` drops `NO_COLOR`, `FORCE_COLOR`, `CLICOLOR` and `CLICOLOR_FORCE`; add them to `Defaults env_keep` in sudoers to use them. `--color` is the one control that always reaches the tool.

unicode glyphs (`·`, `→`, the braille spinner, the `━─` bar) are used only on a terminal whose `TERM` is not `dumb`, with a utf-8 locale on unix, and only in windows terminal on windows. everywhere else the glyphs are ascii: `-` for `·`, `->` for `→`. `--color always` colors a pipe too, but the glyphs stay ascii and lines are not wrapped there. a windows console that refuses escape sequences gets ascii and no color. json and logs are never colored.

## typed confirmation

a run of more than 1000 entries or 10 gib in all asks for something to be typed instead of `y`, so a habitual `y` cannot erase something big. [confirmation](usage.md#confirmation) explains it; these are the exact rules:

- one target whose name is printable ascii without spaces at either end except `?`, `y`, `yes`, `n` and `no` in any letter case: type its name, as in `erase 1 directory (1,291 entries, 2.3 gib)? type 2023 to confirm [?]:`.
- several targets, a reserved answer or any other name that cannot be typed as shown: type the entry count of the whole run, as in `type 1,295 to confirm [?]:`. the commas may be left out. the count confirms the whole run at once. names outside ascii are not used because some terminals, a windows console among them, do not pass them through reliably.
- the answer is compared in unicode normalization form c, without spaces, tabs or `\r` at its end. on windows a name is compared without case, as its filesystems do.
- `?` prints the details and asks again.
- end of input or a wrong answer (`the name did not match; nothing was erased`, `the number did not match; nothing was erased`) ends the run with exit code 3.

`-y` skips it. a device asks for its path instead, and `-y` does not skip that: see [devices](devices.md#confirmation).

## exclude globs

`--exclude <glob>` keeps matching entries when erasing a tree with `-r`, for example `--exclude .git` to erase a build tree but leave its repository.

- a pattern without `/` is compared with the name of an entry at any depth, files and directories alike.
- a pattern with `/` is compared with the path of an entry relative to its command-line argument: `--exclude 'src/*.o'` skips `build/src/x.o` when `build` is the argument.
- `*` matches any characters except `/`. `?` matches one character except `/`. there are no other wildcards, so `[` is an ordinary character, and a name that contains `*` or `?` cannot be matched literally.
- matching is case sensitive. windows treats `\` and `/` as separators. `sub\keep.txt` and `sub/keep.txt` select the same path there. unix treats `\` literally.
- mudo removes a leading `./` and a trailing `/`. an empty pattern, `.`, an absolute path or a windows drive prefix on windows gives exit code 2.
- the paths you name on the command line are never excluded.
- an excluded entry is neither erased nor walked. the directories that hold it are kept, and the run still ends with exit code 0. the card names the patterns under the target (`kept by --exclude: ...`) and counts the excluded entries under `not checked:`.
- after an erase, `kept DIR: N entries excluded by --exclude` names each directory that holds excluded entries, also when another entry in it failed.

## path lists

`--files-from <FILE>` adds paths from a file to the ones on the command line, for lists that `find` or a script makes. `-` reads stdin. with `-0` the paths are separated by nul bytes, as `find -print0` writes them.

- a line is taken as it is: spaces belong to the path. one `\r` at the end of every line is dropped, the last line included, so crlf lists work. names that end in `\r` or contain a newline need `-0`, where nothing is dropped.
- empty entries are skipped. `note: N paths read from FILE` is printed on stderr.
- a path that another target already erases is left out with a `note:`, as for paths on the command line: see [trees](usage.md#trees).
- `-` without `-y` is exit code 2, refused before stdin is read, because the question could not be answered from stdin. with `-n` it is allowed.
- an unreadable list is exit code 1, and so is an empty list when no other path is given. on windows a path that is not utf-8 is refused (exit code 1); on unix paths are bytes.

## depth limit

recursive walks stop beyond 64 levels below the path you named. the preview reports deeper entries as not checked. the erase keeps them, can erase shallower entries and exits 4. if mudo cannot count a tree, for example because it runs out of file descriptors, it refuses the erase before starting. `-y` does not lift these limits.

## time limits

before it prints the card, every erase and `check` runs a few read-only system tools to count snapshots and read the volume encryption, once per volume while the tree is counted. each has a limit, so a hung tool cannot stall the run. they get paths as arguments, never through a shell.

| tool | when | limit |
| --- | --- | --- |
| `tmutil`, `diskutil` | macos | two seconds and 64 kib of output each |
| one powershell cim query | windows: the shadow copies and bitlocker of every volume | eight seconds |
| `btrfs`, `zfs` | linux, on a btrfs subvolume or zfs dataset | two seconds and 64 kib of output each |
| `git` | a target inside a work tree | five seconds shared by all the queries of one repository in a run, and fifteen by all the repositories of the run ([git copies](#git-copies)) |

on linux and macos mudo stops the tool's process group at the time limit. pressing ctrl+c during a check also stops registered groups. a signal just as a tool starts may leave it running. a query that fails, times out or prints too much leaves its answer unknown. the card names it under `not checked:`, and the json output lists it under [`could_not_check`](#not-checked-and-could-not-check).

`btrfs`, `zfs` and the `zpool` query of a device run are not looked up in `PATH`, which sudo may keep from the caller. they are taken only from `/usr/sbin`, `/usr/bin`, `/sbin`, `/bin`, `/usr/local/sbin`, `/usr/local/bin` and `/run/current-system/sw/bin` (nixos), and only when root owns the file, the links and every directory on the way. the tool and its directory must reject group and other writes. a writable ancestor needs the sticky bit, as on a multi-user nix store. an untrusted tool counts as missing. the snapshot count stays unknown. a device check that needs the tool can refuse the device. a tool installed elsewhere, such as under `/opt`, is used once root links it into one of these directories: `sudo ln -s /opt/zfs/bin/zfs /usr/local/sbin/zfs`.

the [linux desktop checks](check.md#linux-trash-and-thumbnails) share two seconds of search time. mudo checks the clock between operations. a single filesystem call can take longer. the search covers up to 64 mount points and uses these limits per run.

- trash at `~/.local/share/Trash`, `.Trash/<uid>` and `.Trash-<uid>` at the volume root. up to 4,096 directory entries and 4,096 matches, at most 64 kib per record and 8 mib of records in total. the free-space count also stops at 4,096 entries.
- thumbnails in `normal`, `large`, `x-large` and `xx-large`. up to 16,384 lookups, 8 mib per png and 32 mib of png data in total.

## upgrading from earlier versions

this version changes some options and both machine formats. a script written for an earlier version needs these changes.

### removed options

these options are gone. they stay hidden through 0.5.x: each one ends the run with exit code 2 and json error code `removed_option`, before the paths are looked at, so a removed option with a missing path is exit code 2, not 1. when several are given, the first one's message is printed. after `--` the same words are paths.

| option | message | instead |
| --- | --- | --- |
| `--passes <N>` | `error: --passes was removed in 0.5` / `note: one pass of random data is written; more passes reach nothing it misses` | nothing: one pass is always written |
| `--zero` | `error: --zero was removed in 0.5` / `note: the final bytes are random` | nothing |
| `--verify` | `error: --verify was renamed in 0.5` / `help: --read-back` | `--read-back`. `check --verify` gets the `check` message, since check refuses `--read-back` too |
| `--explain` | `error: --explain was removed in 0.5: every preview shows the verdict and copies` / `help: sudo mudo apt opt gop stop remove -n -v <paths>` | `-n -v`. the old `--explain --wipe-free`, which described the free space, is now `free-space -n -v` |
| `--wipe-free` | `error: --wipe-free was replaced in 0.5` / `help: sudo mudo apt opt gop stop remove free-space <dir>` | the [free-space](free-space.md) mode |

### -n now means --dry-run

`-n` used to count passes. in `-n 3 file`, `3` is now a path. when no such path exists, the error adds `note: -n now means --dry-run; --passes was removed in 0.5`. the same note follows `devices cannot be mixed with files` for `-n 3 /dev/sdb`, and the extra-argument error of `free-space -n 3 <dir>`.

### json output

`--json` used to work only with `--dry-run` and printed a different object, with `paths`, per-entry `assessments` and `passes`. that object is gone. `--json` now works in every run and prints the [`--json` output, format version 2](#json-document).

### log version 1

the version 1 log of 0.2 had one record per object and no header. a reader moves to version 2 this way:

- read the `type`, and take the `entry` records for what was done.
- `passes` is now `overwritten`.
- `result` `ok` is now `erased` for a written file and `removed` for anything else. `error` is now `failed`. `skipped`, `kept` and `refused` stay.
- `detail` is now a code or `null` instead of a text.
- the per-entry `verdict`, `reasons` and `facts` are gone. the target's verdict and copies are in its `target` record: `verdict` with `level` and `causes`, `facts`, `copies` and `not_checked`.
- a missing `end` is how a killed run shows.

### ntfs streams

on windows, give the path to the file itself. mudo refuses a named stream as a target or log path. versions before 0.2.0 overwrote only the default data stream of an ntfs file, not its named streams ([other limits](guarantees-and-limits.md#other-limits)).

## man page and completions

the release archives, the homebrew formula and the aur package already include the man page and shell completions ([distribution](distribution.md)). a build from source or `cargo install` has neither. generate them from a checkout with the `gen_docs` example program, which is not part of the binary:

```sh
cargo run --example gen_docs -- man target/docs
cargo run --example gen_docs -- completions bash target/docs
```

`completions` takes `bash`, `zsh`, `fish` or `powershell`. the directory is created if missing, and the path of each file is printed.
