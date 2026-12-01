# architecture

a code map for contributors. user behaviour is described in the [topic pages](README.md).

## overview

one binary crate, executable `mudo`; there is no library. `src/invocation/` checks sudo before parsing, including help and version, and protects the invoking unix home. `examples/gen_docs.rs` generates the man page and completions from `src/cli.rs`; fish uses a phrase predicate because clap's generator limits subcommand depth.

the code has three erase paths: files and trees (`src/erase/`), whole block devices on linux (`src/device/`) and the free space of a volume (`src/wipe/`). they share validation (`safety`), warnings (`storage`), the overwrite patterns, the interrupt flag and the log.

## module map

| path | role |
| --- | --- |
| `src/main.rs`, `cli.rs`, `paths.rs`, `run.rs`, `run/free_space.rs`, `run/refusal.rs`, `run/screen.rs` | invocation, arguments, path lists and dispatch; `cli.rs` is shared with the documentation generator, so it reports a stop (`cli::Stop`) and `main` prints it. `cli.rs` also looks for the removed options (`cli::Removed`, `--explain` among them) before clap parses, and remembers a number after `-n` for the note on a missing path, a device mixed with it, or a conflict of the paths with `--wipe-free`. `run/refusal.rs` words the errors of a file or tree erase in the `error:`/`note:`/`help:` shape; the free-space and device runs still print `<name>: <text>` (`run::fail`). `run/screen.rs` prints the dry run's card and the copies `still there:` after an erase |
| `src/card.rs`, `card/` | the card printed before every file or tree erase: on stdout for a dry run, on stderr before the question or with `-y`. `Card::build` reads each target's facts, runs one copies pass for the run and makes each `TargetReport`; the json document is written from the same reports. `layout.rs` lays the lines out per stream with `ui::wrap`, `copies.rs` writes the copies block, the copies of the details and `still there:`, `depth.rs` the details of `-v` and `?`. the line budgets are constants in `card.rs`, counted in rows at 80 columns (`layout::rows`); the question and its typed name or count come from `Card::question` in `question.rs` |
| `src/document.rs`, `document/` | the `--json` document, schema version 2: the run records its mode, targets, results and errors as it goes, and `main` prints one line at the end of every run (`document::finish`). `code.rs` holds the stable error codes and `Refusal`, which carries a code through `String` and `io::Error` results; `target.rs` writes `targets[]` from a `TargetReport` |
| `src/invocation/` | the sudo check before parsing; `windows_sudo.rs` reads the native sudo mode and windows build after a failed check, `windows_advice.rs` picks the refusal's cause and fix (no windows calls, tested everywhere) |
| `src/confirm.rs`, `prompt.rs` | the card's question (`confirm_card`: `?` prints the details and asks again; a typed name or count gets one try, compared in normalization form c), the free-space question, the typed device path, and the terminal reads |
| `src/preview/`, `preview.rs`, `assessment.rs`, `assessment/` | summaries and per-entry assessments |
| `src/assessment/target.rs`, `verdict.rs`, `not_checked.rs`, `report.rs`, `known_copies.rs` | the per-target model of the card, the json document and the log's `target` records: volume facts read once per target (`target`), the verdict level and its causes, worst row first (`verdict`), the `not checked` and `could not check` items with their codes (`not_checked`), the copies pass (`known_copies`: one `Pass` per run reads each target's ancestors once, editor backups of named files, the repositories and syncthing folders the walk met inside a tree (`Summary.repositories`, `Summary.sync_markers`), the placeholder count, git answers and the volume's snapshots, and records which detectors gave a full answer; `known_copies/git.rs` opens each repository once with one time budget), and `TargetReport`, which joins them for the card, json and log; `storage/layers.rs` reads the lvm, other device-mapper, loop and luks layers below a linux filesystem, and names a luks container over a loop device |
| `src/explain.rs`, `explain/` | the advice of `--wipe-free -n -v` about the volume a fill would use (`wipe.rs`, `volume.rs`), the linux trim facts and the quoting of printed commands, which the card's details share |
| `src/copies.rs`, `copies/sync.rs` | possible copies: the ancestors of a path (git work tree, sync folder, trash), editor backups and locks next to a file, and the sync roots and their provider by name (`sync`, a pure function of names) |
| `src/advisory.rs`, `copies/git.rs`, `copies/git/`, `snapshots.rs`, `snapshots/tools.rs` | bounded read-only tool lookups: two seconds and 64 kib by default, with a timeout told apart from a missing or failed tool and from output over the cap, and `advisory::stream` for listings read as they arrive under a deadline and a byte limit, with the tool in a process group of its own that is stopped as a whole; the git command with its protections and the `.git` file pointers of linked work trees and submodules (`copies/git.rs`), the repository engine (`copies/git/repository.rs`: index, history, remote branches and the distinct paths of a tree, five seconds per repository, for the copies pass now and `check` later) and its bounded path set (`copies/git/paths.rs`); the explanation lines for snapshots, and the btrfs and zfs snapshot counts |
| `src/assessment/key.rs`, `document/key.rs` | the key facts of a target and their card texts: the fscrypt folder that shares its key (`storage/fscrypt.rs`, two read-only ioctls behind a reader that tests replace), the luks container from the layers walk with the sync folder and snapshots where its file lives, and on windows a bitlocker volume on a file-backed virtual disk (`storage/facts/windows/disks.rs`), whose detector is off until it is checked on windows; `document/key.rs` writes `facts.key`. the container file is usually on a volume the probes did not claim, so its snapshot probe runs when the target report is made, after the probes are joined |
| `src/storage/loop_device.rs` | the backing file of a linux loop device, read the same way by the layers walk and the device topology |
| `src/probes.rs` | the volume probes of a file or tree erase: started once per target volume before the walk, on a pool of at most four threads, and joined before the output. `storage/facts/cache.rs` holds each volume's answers for the run; a reader that asks for an answer still being probed waits for it instead of probing again |
| `src/safety.rs`, `safety/unix.rs`, `safety/windows.rs`, `storage/`, `entry.rs` | path and opened-ancestor protection, windows protected directory identities, storage facts (medium and verdict are enums; `storage/mountinfo.rs` is the shared byte-based mountinfo parser) and windows reparse classification |
| `src/storage/facts/` | read-only per-platform observations with their source (`linux.rs` discard, `tool_snapshots.rs` btrfs and zfs snapshot counts per subvolume or dataset, `macos/` diskutil and tmutil, `windows/` disk descriptors, vss and bitlocker in one powershell process whose output `volume_query.rs` parses on every platform; cloud placeholder flags on macos and windows); unknown stays unknown |
| `src/erase/`, `verify.rs` | file and tree erasure, `--read-back`; `erase/pattern.rs` fills the one pass with random data |
| `src/wipe/`, `device/` | free-space and linux device erasure; wipe is `mod.rs` (the pass), `fill.rs` (fill loop and size bound), `release.rs` (wait until the fill's space is freed), `temp.rs` (unnamed fill files, or named ones in a private `.fill-*` directory), `facts.rs` (observations of the volume a wipe would fill), `windows.rs` (fill files and free space through the opened directory) |
| `src/device/linux/topology/` | internal model of block devices, holders and mounted filesystems; no caller yet |
| `src/fault.rs` | test-only: one-shot syscall failures and hooks for the current test thread, reached through `fault_io!` and `fault_errno!` |
| `src/log.rs`, `log/record.rs`, `json.rs`, `progress.rs` | reports and progress: `--log` schema 2 (`Log` writes `start` when it is opened, a `target` per target, an `entry` per object and keeps itself open so `log::finish` in `main` writes `end` with the exit code; `record.rs` holds the record text, the run id and the time), the json escaper |
| `src/ui.rs` | human output, stream-specific terminal colors, headings, prompts, result summaries, and the writers of laid-out blocks (`block`), errors (`refusal`, `print_error`) and labelled lines (`warning`, `attention`) |
| `src/ui/` | the output core: color, unicode and width decided per stream (`stream`, `terminal`), styles, glyphs with ascii stand-ins, word wrapping that keeps paths and commands whole, and the `error:`/`note:`/`help:` shape |
| `src/platform/` | windows restart manager, file handle rename, posix delete, file identity and link count, console handler, reboot deletion |

`src/erase/` separates unix descriptor-based and windows path-based walks, mount and hard-link checks, overwrite patterns, sparse ranges, interrupts and reports. its tests include unix entry substitution through test-only hooks. the windows side is `win/mod.rs` (walk and protected directories), `win/file.rs` (rename, overwrite and delete through one handle) and `win/locked.rs` (lock holders).

`erase/streams.rs` enumerates windows named data streams, opens them before writing and compares their file identities with the main stream. directory streams are refused. recursive walks share a 64-level bound; the unix hard-link inventory does not count deeper entries, which only makes more hard links refused, and the walk keeps them.

## data flow

`main` looks for `--json` in the arguments first, then parses the command line, rejects `--kill-holders` outside windows, reads `--files-from`, normalizes and de-duplicates the paths, then calls one of two runs. every failure is printed and recorded with its code (`run::fail`); the document is printed when `main` returns.

`run_erase`:

1. a block device among the paths hands the whole run to `device::run`.
2. validate every path (`safety`, hard link rule, mount-point target) and retain unix parents and entry identities (`erase/selected.rs`); every refusal is printed (`run/refusal.rs`), then `nothing was erased`, exit code 1, before anything is touched.
3. check the `--log` location and start the volume probes (`probes::start`).
4. count every tree (`preview`), join the probes and build the card (`Card::build`: facts, one copies pass, the reports). with `--json`, the document's targets come from the same reports, and with `--log` so do the log's `target` records.
5. dry run: print the card on stdout, or with `--json` leave it to the document, and return.
6. install the interrupt handlers, then print the card and ask its question (`confirm_card`), or with `-y` print the card unless `-q`; create the log and write its `start` (`run::open_log`).
7. erase each selection (`erase::erase_selected` on unix, `erase::erase_path` on windows) after its `target` record, writing an `entry` for each object and counting what happened to it for the document's `result` (`erase/report.rs`); map the outcome to an exit code, which `main` also writes to the log's `end`, then print the result and the copies `still there:`. unix root runs inventory internal hard links (`erase/tree_links.rs`) through checked directory descriptors, unlink redundant selected names, then overwrite the last name only after a fresh handle link-count check.

`run_wipe_free` retains and validates the directory, refuses network, memory and unknown filesystems, shows the space, installs the handlers, asks and calls `wipe::wipe_selected`. unix fill files use `openat` and `unlinkat` on the retained directory, with protection and filesystem checks before each creation.

## invariants

- `main` checks in a fixed order: sudo (exit 1), the five words and every other usage error, including a question without a terminal (exit 2), then the paths (exit 1). nothing is erased before every path is validated, and nothing before the confirmation. a question is asked only when stdin and stderr are terminals. the interrupt handlers exist from just before the question to the end of the erase; a signal before the first change ends with exit 3.
- with `--json`, stdout carries the document and nothing else; without a question to ask, stderr keeps the errors only (`ui::set_errors_only`).
- symlinks are never followed. paths are normalized with `components()` first, so `link/` is a link.
- unix renames each entry and checks its identity before deletion; files that cannot be removed are refused before overwrite. the descriptor-based recursive walk cannot be redirected by a swapped directory. the hidden entry is checked again just before the unlink, but the unlink is not atomic with the check. a name is put back only with an exclusive rename (`RENAME_NOREPLACE` on linux, `RENAME_EXCL` on macos); without one the entry stays under its hidden name and the error names it. the rename to the hidden name falls back to check-then-rename and leaves a small window. linux opens a regular file for writing through an `O_PATH` handle checked first, reopened via `/proc/self/fd`; when that reopen fails (procfs hidden or denied, no descriptor left) it falls back to an `O_NOFOLLOW` open by name whose identity is checked right after. it also compares each opened entry's mount id with its parent's. an emptied directory whose rename fails with `EXDEV` on overlay (a lower-layer directory without `redirect_dir=on`) is checked by name and removed with `unlinkat(AT_REMOVEDIR)` (`erase/at.rs`).
- before opening an entry, the owner's bits needed for access are added. on linux through an `O_PATH` handle and `/proc/self/fd`; elsewhere by name with the identity checked first.
- anything that cannot be read fails closed: the mount table, sysfs for devices, the filesystem type for `--wipe-free`.
- walk entries are checked by identity against the protected identities; each command-line target also gets the full ancestor check.
- advisory `git` runs as the invoking user (`run_as_sudo_user`), without inherited `GIT_*` variables, system or global configuration, pager, fsmonitor, signature checks, replace refs, lazy fetch, transports or prompts, with literal pathspecs after `--`, never through a shell, and with the root's parent as its ceiling, so a broken `.git` never makes it answer for a repository further up.
- the volume probes are read-only and bounded, get paths as arguments or through the environment and never through a shell, and are joined before the output, so no probe starts between writes.
- a protected-path comparison on unix is by `(dev, ino)`, not by spelling. `is_system_protected` reads no environment variable on unix.
- `--log` is created with `create_new` and takes its `start` before anything changes (otherwise exit 1 and the file is removed); every record is flushed on its own, and a failed write cuts the partial line and stops the erase.
- every overwrite is one pass of random data; no option changes what is written. `--read-back` reproduces the written bytes from a seed held in memory.
- `main` checks in a fixed order within the usage errors too: the removed options first, before clap, so they win over a missing or unknown argument.
- no `unwrap()` or `expect()` outside tests; every `unsafe` block carries a `// safety:` comment.

## where each concern lives

use the module map above. exit codes are defined in `src/main.rs` and mapped in `src/run.rs` and `src/device/linux/mod.rs`. update the matching topic page when behaviour changes.

## tests

integration tests in `tests/*.rs` run the real binary; helpers are in `tests/common/mod.rs`. unit tests sit next to the code. see [development](development.md#tests) for test requirements and scripts.
