# architecture

a code map for contributors. user behaviour is described in the [topic pages](README.md).

## overview

one binary crate, executable `mudo`; there is no library. `src/invocation/` checks sudo before parsing, including help and version, and protects the invoking unix home. `examples/gen_docs.rs` generates the man page and completions from `src/cli.rs`; fish uses a phrase predicate because clap's generator limits subcommand depth.

the code has three erase paths: files and trees (`src/erase/`), whole block devices on linux (`src/device/`) and the free space of a volume (`src/wipe/`). they share validation (`safety`), warnings (`storage`), the overwrite patterns, the interrupt flag and the log.

## module map

| path | role |
| --- | --- |
| `src/main.rs`, `cli.rs`, `paths.rs`, `run.rs` | invocation, arguments, path lists and dispatch |
| `src/invocation/` | the sudo check before parsing; `windows_sudo.rs` reads the native sudo mode and windows build after a failed check, `windows_advice.rs` picks the refusal's cause and fix (no windows calls, tested everywhere) |
| `src/confirm.rs`, `prompt.rs` | confirmations and prompts |
| `src/preview/`, `preview.rs`, `assessment.rs`, `assessment/` | summaries, json and per-entry assessments |
| `src/explain.rs`, `copies.rs` | advice and possible copies |
| `src/advisory.rs`, `copies/git.rs`, `snapshots.rs` | bounded read-only tool lookups for explicit explanations |
| `src/safety.rs`, `safety/unix.rs`, `safety/windows.rs`, `storage/`, `entry.rs` | path and opened-ancestor protection, windows protected directory identities, storage facts (medium and verdict are enums; `storage/mountinfo.rs` is the shared byte-based mountinfo parser) and windows reparse classification |
| `src/storage/facts/` | read-only per-platform observations with their source (`linux.rs` discard, `macos/` diskutil and tmutil, `windows/` disk descriptors, vss and bitlocker; cloud placeholder flags on macos and windows); unknown stays unknown |
| `src/erase/`, `verify.rs` | file and tree erasure, read-back verification |
| `src/wipe/`, `device/` | free-space and linux device erasure; wipe is `mod.rs` (passes), `fill.rs` (fill loop and size bound), `release.rs` (wait until a pass's space is freed), `temp.rs` (unnamed fill files, or named ones in a private `.fill-*` directory), `facts.rs` (observations of the volume a wipe would fill), `windows.rs` (fill files and free space through the opened directory) |
| `src/device/linux/topology/` | internal model of block devices, holders and mounted filesystems; no caller yet |
| `src/fault.rs` | test-only: one-shot syscall failures and hooks for the current test thread, reached through `fault_io!` and `fault_errno!` |
| `src/log.rs`, `json.rs`, `progress.rs` | reports and progress |
| `src/ui.rs` | human output, stream-specific terminal colors, headings, prompts and result summaries |
| `src/ui/` | the output core: color, unicode and width decided per stream (`stream`, `terminal`), styles, glyphs with ascii stand-ins, word wrapping that keeps paths and commands whole, and the `error:`/`note:`/`help:` shape |
| `src/platform/` | windows restart manager, file handle rename, posix delete, file identity and link count, console handler, reboot deletion |

`src/erase/` separates unix descriptor-based and windows path-based walks, mount and hard-link checks, overwrite patterns, sparse ranges, interrupts and reports. its tests include unix entry substitution through test-only hooks. the windows side is `win/mod.rs` (walk and protected directories), `win/file.rs` (rename, overwrite and delete through one handle) and `win/locked.rs` (lock holders).

`erase/streams.rs` enumerates windows named data streams, opens them before writing and compares their file identities with the main stream. directory streams are refused. recursive walks share a 64-level bound; the unix hard-link inventory does not count deeper entries, which only makes more hard links refused, and the walk keeps them.

## data flow

`main` parses the command line, rejects `--kill-holders` outside windows, reads `--files-from`, normalizes and de-duplicates the paths, then calls one of two runs.

`run_erase`:

1. a block device among the paths hands the whole run to `device::run`.
2. validate every path (`safety`, hard link rule, mount-point target) and retain unix parents and entry identities (`erase/selected.rs`); any failure ends with exit code 1 before anything is touched.
3. check the `--log` location, print storage warnings.
4. count the tree (`preview`), unless `-f` and no dry run.
5. dry run: print the summary or json and return.
6. install the interrupt handlers, print the notes, ask the confirmation (strict where needed), create the log.
7. erase each selection (`erase::erase_selected` on unix, `erase::erase_path` on windows), collecting each entry's advisory facts before rename or deletion for the json log; map the outcome to an exit code. text prints risks once and keeps per-entry errors. unix root runs inventory internal hard links (`erase/tree_links.rs`) through checked directory descriptors, unlink redundant selected names, then overwrite the last name only after a fresh handle link-count check.

`run_wipe_free` retains and validates the directory, refuses network, memory and unknown filesystems, shows the space, installs the handlers, asks and calls `wipe::wipe_selected`. unix fill files use `openat` and `unlinkat` on the retained directory, with protection and filesystem checks before each creation.

## invariants

- `main` checks in a fixed order: sudo (exit 1), the five words and every other usage error, including a question without a terminal (exit 2), then the paths (exit 1). nothing is erased before every path is validated, and nothing before the confirmation. a question is asked only when stdin and stderr are terminals. the interrupt handlers exist from just before the question to the end of the erase; a signal before the first change ends with exit 3.
- symlinks are never followed. paths are normalized with `components()` first, so `link/` is a link.
- unix renames each entry and checks its identity before deletion; files that cannot be removed are refused before overwrite. the descriptor-based recursive walk cannot be redirected by a swapped directory. the hidden entry is checked again just before the unlink, but the unlink is not atomic with the check. a name is put back only with an exclusive rename (`RENAME_NOREPLACE` on linux, `RENAME_EXCL` on macos); without one the entry stays under its hidden name and the error names it. the rename to the hidden name falls back to check-then-rename and leaves a small window. linux opens a regular file for writing through an `O_PATH` handle checked first, reopened via `/proc/self/fd`; when that reopen fails (procfs hidden or denied, no descriptor left) it falls back to an `O_NOFOLLOW` open by name whose identity is checked right after. it also compares each opened entry's mount id with its parent's. an emptied directory whose rename fails with `EXDEV` on overlay (a lower-layer directory without `redirect_dir=on`) is checked by name and removed with `unlinkat(AT_REMOVEDIR)` (`erase/at.rs`).
- before opening an entry, the owner's bits needed for access are added. on linux through an `O_PATH` handle and `/proc/self/fd`; elsewhere by name with the identity checked first.
- anything that cannot be read fails closed: the mount table, sysfs for devices, the filesystem type for `--wipe-free`.
- walk entries are checked by identity against the protected identities; each command-line target also gets the full ancestor check.
- advisory `git` runs as the invoking user (`run_as_sudo_user`).
- a protected-path comparison on unix is by `(dev, ino)`, not by spelling. `is_system_protected` reads no environment variable on unix.
- `--log` is created with `create_new`, flushed per line, and a failed write stops the erase.
- the requested pass sequence ends with random data; `--zero` adds one final zero pass. `--verify` reproduces the final bytes from a seed held in memory or checks zeros.
- no `unwrap()` or `expect()` outside tests; every `unsafe` block carries a `// safety:` comment.

## where each concern lives

use the module map above. exit codes are defined in `src/main.rs` and mapped in `src/run.rs` and `src/device/linux/mod.rs`. update the matching topic page when behaviour changes.

## tests

integration tests in `tests/*.rs` run the real binary; helpers are in `tests/common/mod.rs`. unit tests sit next to the code. see [development](development.md#tests) for test requirements and scripts.
