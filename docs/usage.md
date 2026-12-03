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

every run counts the trees and prints one card: on stdout for a dry run, on stderr before the question or the erase. the question and `-y` show the same card. for a target inside a git work tree it asks git about the index, the history and the fetched remote branches, up to five seconds per repository for the whole run; on unix `git` runs as the invoking user.

```
  /home/ann/proj/.env  312 bytes

  copies of known kinds:
    git: tracked, in the history of /home/ann/proj and on a fetched remote
      → if it holds a secret, rotate it now: every clone has a copy
    editor backup: /home/ann/proj/.env~
      → to erase it too:
        sudo mudo apt opt gop stop remove proj/.env proj/.env~
  ! overwrite will not reach old blocks: btrfs is copy-on-write
  not checked: other clones and forks, backup tools, swap

erase 1 file (312 bytes) anyway? [y/N/?]
```

the card names up to three targets with their counts and size, then `and N more`; up to two rows of facts under them (what `--exclude` keeps, with up to three of its patterns; hard links, and whether their other names are inside the erased tree; compressed files; the fscrypt folder or luks container that holds the target); up to three kinds of [copies](guarantees-and-limits.md#copies-of-known-kinds) with one action each in up to seven rows, or `no copies of known kinds found` with the detectors that gave a full answer, and a line for git when it could not check; one verdict line about overwriting in place on this storage, the worst of the run (a link or a placeholder with no local data touches no data, so it comes last), with the number of targets it covers when there are several and the number of other verdicts after it; and `not checked:` with two to four places, the checks that gave no answer first. rows are counted as an 80-column terminal wraps them, so the question fits in 80 by 24. paths and commands are never cut or broken. on a terminal the lines wrap at its width; a pipe gets one line per item.

`-n` (`--dry-run`) prints the card and `dry run: nothing was erased` and changes nothing; with `-y` too, it is still a dry run. with `--log` the card says `--log is not written in a dry run`. a tree whose every entry `--exclude` keeps prints `nothing to erase: every entry under <name> matches --exclude` instead, also before a question and with `-y`, and ends with exit code 0. `--json` prints one [document](reference.md#json-document) with the per-target [verdict](guarantees-and-limits.md#assessments), the copies of known kinds and what was not checked, for every outcome, errors included; with `-y` or `-n` stderr then keeps only errors and the card is not printed.

`-v` and `?` at the question add the details: every target, every copy with every action and its exact command (git, editor backups, sync folders, the trash, snapshots with the command that lists them for the target's own filesystem), a dim line with the filesystem, mount point, medium, compression and encryption of each target, its verdict, what reaches the old blocks there (trim, the free-space erase of the volume, the disk report), and everything not checked, the places no run ever looks at included. commands are printed, never run. git checks the index and reachable history, not renames, reflogs, unreachable objects or other clones. btrfs checks direct snapshots of the subvolume, zfs the snapshots of the containing dataset.

with `-y` the card is printed, then the erase runs, then the result. unix root runs still inspect a tree for internal hard links. while the erase runs, a [progress bar](reference.md#progress) is drawn on a terminal; the result takes its place and repeats the question in the past tense: `erased 1 directory (1,291 entries, 2.3 gib) in 11 s`. when `--exclude` kept directories, the result counts entries instead: `erased 3 of 4 entries; 1 directory kept because of --exclude`. a run with failed entries ends with `not finished:` and the counts instead. after the result, `still there:` names the copies the erase left: a git history, editor backups, sync copies, snapshots.

`-q` hides the spinner, the progress bar and the result line. with a question the card and the question stay; with `-n` the whole card stays. with `-q -y` the card is not printed: what stays is errors, a `warning:` per target whose copies are still there, and one `not checked:` line for the whole run. `-v` also prints the pass line (`pass 1/1: random`) before each file is written and names each entry once it is done (`erased <path> (<size>)`, `removed <path>` for a directory or a link). `--log` keeps an entry for every object and the assessment of each target.

on a terminal the question is bold, `!` and `?` and the labels that ask for attention are yellow, `error:` is red, `help:` and commands to copy are cyan, and the facts of the details are dim. stdout and stderr are decided apart, so `-n ... | less` keeps color on the question's stream only. `--color auto|always|never` wins over everything else; it is the one control sudo always passes on, because its default `env_reset` drops `NO_COLOR`, `FORCE_COLOR`, `CLICOLOR` and `CLICOLOR_FORCE` (add them to `Defaults env_keep` to use them). when they arrive, a non-empty `NO_COLOR` turns color off, `FORCE_COLOR` or `CLICOLOR_FORCE` turns it on, `CLICOLOR=0` off, and `TERM=dumb` off. `--color always` colors a pipe too, but glyphs stay ascii and lines are not wrapped there. redirected output is plain otherwise, and json and logs always are, with ascii stand-ins for the glyphs (`-` for `·`, `->` for `→`).

## confirmation

the last line names the action and its size: `erase 1 file (2.1 mib)? [y/N/?]`, `erase 3 files and 1 directory (1,295 entries, 2.4 gib)? [y/N/?]`. only `y` or `yes`, in any case, confirms; `?` prints the details and asks again; anything else ends the run with exit code 3 and `nothing was erased`; end of input (ctrl+d) prints `nothing was erased (no answer)`. when a copy tied to a target was found (a git index or history, an editor backup, a sync folder, cloud placeholders), the question says `anyway`: `erase 1 file (312 bytes) anyway? [y/N/?]`. snapshots, the verdict and checks that gave no answer never do.

the question is asked only when stdin and stderr are both terminals. an answer is never read from a pipe, and a question is never asked where nobody sees it (`2>/dev/null`). without them, a run without `-y` or `-n` stops before it looks at the paths, with exit code 2:

```
error: cannot ask the question: stdin or stderr is not a terminal
  help: add -y to erase without a question, or -n to only look
```

a run of more than 1000 entries or 10 gib in all, with or without `-r`, asks for something to be typed instead of `y`, once:

- one target whose name is printable ascii without spaces at either end: its name, `erase 1 directory (1,291 entries, 2.3 gib)? type 2023 to confirm [?]:`.
- several targets, or a name with other characters: the entry count of the whole run, `type 1,295 to confirm [?]:`; the commas may be left out. the count confirms the whole run; no target is confirmed by another's name.
- the answer is compared in unicode normalization form c, without spaces or `\r` at its end, and on windows without case. `?` prints the details and asks again.
- end of input or a wrong answer (`the name did not match; nothing was erased`, `the number did not match; nothing was erased`): exit code 3.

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

for unused volume space, see [free-space](free-space.md). a [log](reference.md#log-format) is a record, not proof of erasure.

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

`check` erases nothing and needs no `-y`; it adds exit codes 5 (a copy found) and 6 (not fully checked), see [check](check.md).

codes and formats: [reference](reference.md).

## interrupts

the handlers are installed just before the question (with `-y`, before the erase). the walk that counts the preview comes earlier: ctrl+c there ends the process at once, and nothing is erased.

at the question, a ctrl+c, sigterm or sighup (on windows ctrl+c, ctrl+break or closing the console) moves to a new line, prints `nothing was erased` and ends the run with exit code 3. the signal is checked after the answer is read, so a signal that arrived before the first change wins over a typed `y`.

during an erase, the first ctrl+c, sigterm or sighup (a closing terminal) stops the write loops at the next write. the file being overwritten gets its name back (on unix only through an exclusive rename, see [safety](safety.md#paths-and-symlinks); on windows when the rename worked), but its contents may already be partly overwritten. closing the console window on windows waits up to four seconds for this stop. the progress bar goes, `stopping: the current file gets its name back but may be partly overwritten (ctrl+c again quits at once)` is printed, then one `interrupted:` line with the entries erased so far and the file that may be partly overwritten, and `help: run the same command again to erase the rest`. paths not reached are not touched, and the run ends with exit code 4. a signal before anything in the first path is changed ends with `nothing was erased` and exit code 3, on unix also during the hard-link inventory of a tree under root; on a later path, the `interrupted:` line names that path and says the paths after it are untouched.

a second signal prints `quit at once: the file being written may stay partly overwritten under a hidden name in its directory` and exits at once with code 130. it does not restore the name, so a file can stay under its hidden name. a kill or a power loss has the same result, and a directory can be left partly erased under its original name.

## locked files on windows

a file held open by another program is not erased by default.

- `--kill-holders` closes the programs that hold the file. it asks first unless `-y` is given. the tool asks the windows restart manager to shut the holders down and forces it when they do not close (`RmForceShutdown`), so services among them are stopped too. the holders are listed again just before closing: if a program that was not shown in the question holds the file by then (a listed program is matched by its process identity, so a reused process id counts as not shown), nothing is closed (a listed program that has exited meanwhile does not matter), the file is kept and the run ends with exit code 4. that check and the closing are separate steps, so a program that opens the file in between can be closed too. if the question is declined or gets no answer, the file is kept and the run stops as on an interrupt: nothing after it is touched, and the exit code is 3 when nothing was changed yet, otherwise 4.
- after holders close, the overwrite uses the size of the file opened on retry.
- ctrl+c during either windows question ends the wait for input and stops the operation before closing holders or scheduling reboot deletion. an interrupt observed after an answer also prevents the action; signal delivery and the action are not atomic.
- if the file still cannot be deleted after its contents are erased, the tool asks whether to delete it at the next reboot. with `-y` nothing is scheduled, the file stays and the run goes on. a declined question leaves it in place too and stops the run as on an interrupt. both end with exit code 4, since the contents are already erased.

`--kill-holders` outside windows is an argument error (exit code 2). the lock scenarios run in a windows 11 virtual machine under native sudo; hosted ci runners lack native sudo and skip them. they have not been tested on real windows hardware; see [verification limits](guarantees-and-limits.md#what-is-not-verified).
