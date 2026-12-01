# usage

for flags, refusals and limits, see [reference](reference.md#flags), [safety](safety.md) and [guarantees and limits](guarantees-and-limits.md).

## invocation

every command, including help and version, requires `sudo mudo apt opt gop stop remove` in that order. put options after `remove`:

```sh
sudo mudo apt opt gop stop remove --help
sudo mudo apt opt gop stop remove --version
```

unix requires root plus sudo's user markers, checked against the account database. a shell started through sudo (`sudo -s`, `sudo -i`) keeps those markers and is accepted; a root login that did not go through sudo is refused. both the invoking user's home and the elevated home stay protected. ordinary unix runs therefore use the root hard-link refusal too.

on windows 11 24h2 or later, enable uac and inline sudo: `sudo config --enable normal` in an elevated console, or settings > system > for developers, turn on sudo and choose inline. from an elevated console, run `sudo mudo apt opt gop stop remove ...`. native system `sudo.exe` must be an ancestor, including through a node launcher. an administrator shell alone, third-party sudo and unverifiable ancestry are refused; the ordinary non-elevated uac handoff can also lose the required parent. other sudo modes do not fit: a new window takes the output with it, and with input disabled the question cannot be answered. a refusal names the cause and the fix. review [microsoft's security considerations](https://learn.microsoft.com/en-us/windows/advanced-settings/sudo/#security-considerations) for inline sudo.

the invocation check is a cooperative guard against mistakes, not an authentication or security boundary.

## what an erase does

each file is renamed to a random hidden name, overwritten, then deleted. on unix its identity is checked after the rename and a file that cannot be removed is refused before overwrite. on windows the rename and the delete go through the open file handle (on filesystems without posix delete, such as fat, the file goes when the handle closes); if the rename fails, the file is overwritten under its own name, and a file that cannot be deleted is found only after the overwrite. the overwrite is one pass of random data; more passes add wear and reach nothing that one pass misses on flash, copy-on-write or compressed storage. symlinks are removed without following them; inaccessible and read-only entries are made accessible to their owner first and get their permissions back if they are kept.

```sh
sudo mudo apt opt gop stop remove venom.exe # ask, then erase
sudo mudo apt opt gop stop remove -n venom.exe # look first, change nothing
sudo mudo apt opt gop stop remove --read-back -y venom.exe # read the bytes back and compare
```

`--read-back` is explained in [guarantees and limits](guarantees-and-limits.md#what---read-back-proves). `--passes`, `--zero` and `--verify` are gone: see [removed options](reference.md#removed-options).

## before anything is erased

every path is validated first. one refused path aborts the whole run with exit code 1 before anything is touched.

then every erase, with or without `-y`, `-n` or `--json`, reads the snapshots and the volume encryption of each target volume once, while it counts the tree, and waits for them before it prints or writes anything: `tmutil` and `diskutil` on macos (two seconds and 64 kib of output each), one powershell cim query for the shadow copies and bitlocker of every volume on windows (up to eight seconds), and `btrfs` or `zfs` on a linux subvolume or dataset (two seconds and 64 kib each). they are read-only and get paths as arguments, never through a shell. a query that fails, times out or prints too much leaves its answer unknown, and the json document lists it under `could_not_check`.

the confirmation lists the targets, a summary (counts, size, `1 pass`, and any skipped, excluded or unreadable entries) and the risks, then asks. `-n` (`--dry-run`) prints the same list and summary and changes nothing; with `-y` too, it is still a dry run. `--json` prints one [document](reference.md#json-document) with the per-target [verdict](guarantees-and-limits.md#assessments), the copies of known kinds and what was not checked, for every outcome, errors included. for a target inside a git work tree it asks git about the index and the history, up to five seconds per repository for the whole run. on macos a 2-second `diskutil info` runs once per volume for the flash warning.

`--explain` is a dry run with advice. it lists what was found for these paths first: flash or copy-on-write storage, trim, encryption (also filevault and bitlocker when they are reported on), compression, editor backups by name, git history, sync and trash folders, cloud placeholders, snapshots. the general limits come last. for git it says whether a recursive erase also removes the repository's `.git` or leaves its history in place. commands are printed, never run. read-only `git`, `btrfs`, `zfs`, `diskutil` and `tmutil` queries may run for each command-line target, limited to two seconds and 64 kib of output each; on windows one powershell cim query for every volume may take up to eight seconds. failures stay unknown. on unix `git` runs as the invoking user, so a repository owned by someone else gives "could not tell". git checks the index and reachable history, not renames, reflogs, unreachable objects or remotes. btrfs checks direct snapshots of the subvolume, zfs the snapshots of the containing dataset; the log's snapshot fact stays `unknown`. for a device it also gives advice. with `--wipe-free` it describes the volume instead, see [wipe-free](wipe-free.md#advice). it cannot be combined with `--json`.

with `-y` and no `-n`, nothing is counted and no summary is shown: the notes come first, then the result. unix root runs still inspect a tree for internal hard links. the result names a single target and counts several; targets kept only because of `--exclude` are counted separately. on windows it says `processed`, because deletion may be queued for reboot.

`-q` hides the progress line, the general notes and the success line. warnings about the given paths, errors and questions remain. a storage warning shared by several paths is printed once, with the first path and the number of others (`a.txt and 22 more paths: ...`). `-v` prints each target and its pass line (`pass 1/1: random`). `--log` keeps per-entry facts.

on a terminal, headings are cyan, warnings yellow, errors red and results green. `NO_COLOR` (even empty) or `TERM=dumb` turns color off. redirected output, json and logs are always plain.

## confirmation

without `-y` the tool lists the first 20 paths (then `... and N more`) and asks for `y` or `yes`. anything else ends the run with exit code 3 and `nothing was erased`; end of input (ctrl+d) prints `nothing was erased (no answer)`.

the question is asked only when stdin and stderr are both terminals. an answer is never read from a pipe, and a question is never asked where nobody sees it (`2>/dev/null`). without them, a run without `-y` or `-n` stops before it looks at the paths, with exit code 2:

```
error: cannot ask the question: stdin or stderr is not a terminal
  help: add -y to erase without a question, or -n to only look
```

with `-r`, a path over 1000 objects or 10 GiB requires its exact last name component instead of `y`.

- the limits are checked for each path. when only the whole run is above them, the path with the most objects is asked.
- when not every path is named, `continue?` follows.
- spaces at both ends of what is typed are removed, so a name that starts or ends with a space cannot be confirmed.
- end of input or a wrong name (`the name did not match; nothing was erased`): exit code 3.

`-y` (`--yes`) skips every question: this confirmation, the strict one, the windows lock-holder question and the reboot-deletion question. warnings are still printed. `-y` never lifts a refusal: see [safety](safety.md). `-f` and `--force` are the same as `-y`.

## trees

a directory needs `-r`. the tool walks it depth-first and erases the contents before the directory.

- `--exclude <glob>` skips matching entries; the directories that hold them are kept and the run still ends with exit code 0. rules: [reference](reference.md#exclude-globs).
- a mount point or another filesystem inside the tree is skipped and reported, the directory that holds it is kept, and the run ends with exit code 4. see [safety](safety.md#mount-points).
- a directory whose parent cannot be modified is not removed: its contents are erased first, then the error is reported for the directory.
- a path given twice is erased once.

## recipes

a list from stdin needs `-y` (or `-n`), because confirmation also reads stdin. preview it first:

```sh
find build -name '*.tmp' -print0 | sudo mudo apt opt gop stop remove -n --json -0 --files-from - | jq .totals
find build -name '*.tmp' -print0 | sudo mudo apt opt gop stop remove -y -0 --files-from -
```

for unused volume space, see [wipe-free](wipe-free.md). a [log](reference.md#log-format) is a record, not proof of erasure.

## in scripts

cron and ci have no terminal, so they need `-y`; without it the run stops with exit code 2 before it looks at the paths. `-q` keeps only warnings about the paths and errors. branch on the exit code:

```sh
sudo mudo apt opt gop stop remove -q -y -r /srv/scratch/old-run
case $? in
  0) echo erased ;;
  1|2|3) echo "stopped, nothing was changed" ;;
  4) echo "not everything was erased" ;;
  *) echo "failed" ;;
esac
```

codes and formats: [reference](reference.md).

## interrupts

the handlers are installed just before the question (with `-y`, before the erase). the walk that counts the preview comes earlier: ctrl+c there ends the process at once, and nothing is erased.

at the question, a ctrl+c, sigterm or sighup (on windows ctrl+c, ctrl+break or closing the console) moves to a new line, prints `nothing was erased` and ends the run with exit code 3. the signal is checked after the answer is read, so a signal that arrived before the first change wins over a typed `y`.

during an erase, the first ctrl+c, sigterm or sighup (a closing terminal) stops the write loops at the next write. the file being overwritten gets its name back (on unix only through an exclusive rename, see [safety](safety.md#paths-and-symlinks); on windows when the rename worked), but its contents may already be partly overwritten. closing the console window on windows waits up to four seconds for this stop. `interrupted: ...` is printed, paths not reached are not touched, and the run ends with exit code 4. a signal before anything in the first path is changed ends with `nothing was erased` and exit code 3, on unix also during the hard-link inventory of a tree under root; on a later path, that path is reported as not erased.

a second signal exits at once with code 130 and does not restore the name, so a file can stay under its hidden name. a kill or a power loss has the same result, and a directory can be left partly erased under its original name.

## locked files on windows

a file held open by another program is not erased by default.

- `--kill-holders` closes the programs that hold the file. it asks first unless `-y` is given. the tool asks the windows restart manager to shut the holders down and forces it when they do not close (`RmForceShutdown`), so services among them are stopped too. the holders are listed again just before closing: if a program that was not shown in the question holds the file by then (a listed program is matched by its process identity, so a reused process id counts as not shown), nothing is closed (a listed program that has exited meanwhile does not matter), the file is kept and the run ends with exit code 4. that check and the closing are separate steps, so a program that opens the file in between can be closed too. if the question is declined or gets no answer, the file is kept and the run stops as on an interrupt: nothing after it is touched, and the exit code is 3 when nothing was changed yet, otherwise 4.
- after holders close, the overwrite uses the size of the file opened on retry.
- ctrl+c during either windows question ends the wait for input and stops the operation before closing holders or scheduling reboot deletion. an interrupt observed after an answer also prevents the action; signal delivery and the action are not atomic.
- if the file still cannot be deleted after its contents are erased, the tool asks whether to delete it at the next reboot. with `-y` nothing is scheduled, the file stays and the run goes on. a declined question leaves it in place too and stops the run as on an interrupt. both end with exit code 4, since the contents are already erased.

`--kill-holders` outside windows is an argument error (exit code 2). the lock scenarios run in a windows 11 virtual machine under native sudo; hosted ci runners lack native sudo and skip them. they have not been tested on real windows hardware; see [verification limits](guarantees-and-limits.md#what-is-not-verified).
