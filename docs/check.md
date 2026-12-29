# check

a secret file rarely lives in one place. it may be committed to git, an editor may have left `.env~` next to it, or it may sit in a dropbox folder. erasing the file touches none of those copies. `check` tells you where else the file may live, and erases nothing.

use it before erasing something sensitive, to see what else to clean up, and in a pre-commit hook or a ci job, to catch a secret that is about to leak. it changes no file, asks no question and needs no terminal.

```sh
# where else do these files live?
sudo mudo apt opt gop stop remove check .env config/prod.key

# only editor backups, sync folders and cloud placeholders count; one line per finding
sudo mudo apt opt gop stop remove check -q --fail-on editor_backup,sync,cloud .env

# every .pem file below the current directory
find . -name '*.pem' -print0 | sudo mudo apt opt gop stop remove check -q -0 --files-from -
```

`check` needs sudo like every other run of the tool (see [invocation](usage.md#invocation)). running as root also means it can look into directories that your user cannot read.

`check` is a [mode](reference.md#flags): it counts only as the first word after `remove`. to erase a file named `check`, write `./check` or put it after `--`. when such a file exists in the current directory, `check` reminds you: `note: ./check exists; to erase that file, write ./check`.

## what it prints

for each path you name, `check` prints its absolute path and one line per copy it found. it looks for the same [copies of known kinds](guarantees-and-limits.md#copies-of-known-kinds) that the preview of an erase shows. when it finds none, it says so and names the checks that gave a full answer. then come one `not checked:` line, with places it did not look at, and one result line.

```
/home/ann/proj/.env
  git: tracked and in the history of /home/ann/proj; not seen on fetched remotes
  editor backup: /home/ann/proj/.env~
/home/ann/proj/config/prod.key
  no copies of known kinds found (git, editor backups, sync)
not checked: other clones and forks, backup tools, swap
found: copies of known kinds for 1 of 2 paths
```

the result line is one of:

| result line | meaning | exit code |
| --- | --- | --- |
| `found: copies of known kinds for 1 of 2 paths` | a copy that counts was found | 5 |
| `none found: no copies of known kinds for 2 paths` | the selected checks answered and found no copy that counts | 0 |
| `not fully checked: git history (shallow clone); nothing else found` | nothing was found, but some check gave no full answer | 6 |

which copies count is set by [`--fail-on`](#what-counts). a copy of a kind left out of `--fail-on` is still listed under its path, but it does not count. when `--fail-on` leaves out any of `git`, `editor_backup`, `sync`, `cloud` or `shared_blocks`, the result line speaks of `the kinds in --fail-on` instead of `known kinds`. the same two paths with `--fail-on sync`:

```
/home/ann/proj/.env
  git: tracked and in the history of /home/ann/proj; not seen on fetched remotes
  editor backup: /home/ann/proj/.env~
/home/ann/proj/config/prod.key
  no copies of known kinds found (git, editor backups, sync)
not checked: other clones and forks, backup tools, swap
none found: no copies of the kinds in --fail-on for 2 paths
```

when a check gave no full answer, the line reads `not fully checked: git history (shallow clone); no copies of the kinds in --fail-on found`.

some lines are notes about the path, not copies of it, so they never count toward exit code 5. when a path has no real copy, the `no copies of known kinds found` line comes first and the notes follow it:

- a `git: could not check (...)` line when git gave no answer. it can make the result [not fully checked](#exit-codes).
- snapshots of the whole volume, printed as `snapshots: ...` lines. they belong to a volume or subvolume, not to one file.
- a repository that is part of the path you named. erasing the path would take the history with it, so it is not a copy left behind:

  ```
  /home/ann/proj
    git: the repository /home/ann/proj is part of this path; erasing it takes the history, clones and remotes keep theirs
    editor backup: /home/ann/proj/.env~
  ```

  this happens when the path is the whole work tree, or a tree that holds a repository's `.git` directory. the editor backup in the same sample does count.

more about what is printed:

- directories are always walked; `-r` is accepted and changes nothing. `--exclude` leaves entries out of the walk as it does for an erase, and `not checked:` counts them: `not checked: what --exclude keeps (1 entry), ...`.
- the trash is listed only in the [`--json` output](#json).
- every path must exist before anything is looked at. a missing path is exit code 1, and nothing is checked. nothing else is refused, since nothing is erased: protected paths, filesystem roots and mount points are looked at like any other path.

### `-v`: what to do about each copy

`-v` adds what to do about each copy, and the [verdict](guarantees-and-limits.md#the-verdict-line) about overwriting on the path's volume (the `--json` output always has the verdict):

```
/home/ann/proj/.env
  git: tracked and in the history of /home/ann/proj; not seen on fetched remotes
    → if ever pushed or copied, change exposed passwords or revoke tokens
  editor backup: /home/ann/proj/.env~
    → to erase it:
      sudo mudo apt opt gop stop remove '.env~'
  ? cannot tell if overwrite reaches old blocks: / does not report its disk type
not checked: other clones and forks, backup tools, swap
found: copies of known kinds for 1 path
```

the suggested command for an editor backup erases only the backup, and the file you checked stays. the preview of an erase suggests a command that erases both (`sudo mudo apt opt gop stop remove .env '.env~'`). the tool only prints these commands and never runs them.

### `-q`: one line per finding

`-q` prints one line per copy that counts, as `<path>: <copy>`, then the `not fully checked:` line when that is the result, and always `not checked:` last. copies that do not count and the other result lines are left out:

```
/home/ann/proj/.env: git: tracked and in the history of /home/ann/proj; not seen on fetched remotes
/home/ann/proj/.env: editor backup: /home/ann/proj/.env~
not checked: other clones and forks, backup tools, swap
```

this is handy for `grep`. scripts should read [`--json`](#json) instead.

## what counts

`--fail-on <kinds>` names the kinds of copies that make `check` exit 5, separated by commas. the default is `git,editor_backup,sync,cloud,shared_blocks`. the kinds, named as in `copies[].kind` of the [json](#json), are:

- `git`: the file is tracked, staged or in the history of its repository, or a tree you named has files that are. merely being inside a work tree is not a finding.
- `editor_backup`: a non-empty backup, swap or auto-save file that an editor left next to a file you named (`name~`, `.name.swp`, `name.bak`, `#name#`, ...), or next to a file inside a tree you named. inside a tree, backups are found from the directory listings that the walk already reads, with no further lookup, so a backup whose file is not in the same directory is not reported.
- `sync`: the path is in a sync folder. a sync folder is one that a client such as dropbox, onedrive, google drive, icloud drive, nextcloud or syncthing keeps in step with a server or with other devices. deletion can sync to other devices. the provider may keep deleted files and old versions.
- `cloud` (macos and windows): the path holds [cloud placeholders](guarantees-and-limits.md#by-kind-of-storage), files marked as dataless on macos, or offline or subject to recall on windows. windows can refuse to erase a downloaded cloud file even when it has none of these flags.
- `shared_blocks` (linux, on xfs and ocfs2): the filesystem reports at least one shared block, for example after `cp --reflink`. another file may keep those bytes. the block map does not identify that file or say whether the whole file matches. this is the one check that opens a file: read-only, to read its block map, never its contents.
- `snapshots`: counts only when you name it. [snapshots](guarantees-and-limits.md#by-kind-of-storage) belong to a whole volume or subvolume, not to one file, so they would count on almost every mac.

finding no copies does not prove there are no others. the `not checked:` line names places that `check` did not look at.

## exit codes

`check` has two exit codes of its own, 5 and 6. scripts and hooks should treat every code other than 0 as a failure, including codes they do not know.

| code | when |
| --- | --- |
| 0 | the selected checks answered and found no copy that counts |
| 5 | a copy of a kind in `--fail-on` was found, even if some check gave no full answer |
| 6 | no such copy was found, but a check gave no full answer (see below) |
| 1 | a path does not exist, the tool was not run through sudo, or the `--files-from` list could not be read |
| 2 | bad arguments, among them every option that erases or records an erase (see [what check refuses](#what-check-refuses)) |

a check gives no full answer, and the result is 6, when:

- git is missing, timed out, printed too much or could not read the repository. this counts only when `git` is in `--fail-on`.
- the repository is a shallow clone, so its older history is missing. this also counts only with `git`.
- some entries could not be read. this counts whatever `--fail-on` names, since an unreadable entry may hide a copy of any kind.
- windows could not inspect the target path safely. `path_copies` counts when you select `git`, `editor_backup` or `sync`.
- windows could not show cloud placeholder attributes. this counts only when `cloud` is in `--fail-on`.
- a snapshot tool failed or gave no answer. this counts only when `snapshots` is in `--fail-on`.
- the block map of some files could not be read. this counts only when `shared_blocks` is in `--fail-on`.

in `--json`, look for `unreadable_entries` in `not_checked` and for failed checks in `could_not_check`, for example `git_unavailable` when git gave no answer. the other exit codes are described in [reference](reference.md#exit-codes).

## what check refuses

`check` never erases, so the options that erase or record an erase are argument errors (exit code 2): `-y`, `-f`, `-n`, `--log`, `--read-back`, `--i-know-what-i-am-doing` and `--kill-holders`, and the old `--verify`. they are refused before the rest of the command line is read:

```
error: -y does not work with check, which erases nothing
  help: sudo mudo apt opt gop stop remove check --help
```

after `--` these words are paths like any other.

`check` reads a list of paths only from stdin, as `--files-from -`. a list file is an argument error:

```
error: check reads --files-from only from stdin (--files-from -)
  note: a list file would be read with root rights, and lines that are no paths are printed
  help: sudo mudo apt opt gop stop remove check --help
```

the reason: `check` runs as root, so it could read a list file your user cannot, and it prints every line that is not an existing path. stdin is opened by your shell, with your own rights.

## running check without a password

a hook or a ci job cannot type a sudo password, so you may want a sudoers rule that lets `check` run without one. write it only in this form, and only for a binary that root owns:

```
ann ALL=(root) NOPASSWD: /usr/local/bin/mudo apt opt gop stop remove check *
```

- a rule for a binary your user can write, such as `~/.cargo/bin/mudo`, gives root to every process of that user: any of them can replace the binary.
- a rule for all of `mudo` lets any process of that user erase anything with `-y`.
- even the narrow rule lets `check` look as root at paths your user cannot see.

the narrow rule never leads to an erase, because `check` refuses every option that erases (see [what check refuses](#what-check-refuses)). one more trick is closed off: sudoers joins the arguments with spaces before it matches them, and `*` matches spaces too, so a single argument `'check x'` would pass the rule above. the tool therefore refuses, in every mode, a first argument that is a mode name followed by a space or other whitespace:

```
error: 'check x' is one argument: a mode word must be an argument of its own
  note: a path named like this is written with ./ or after --
  help: sudo mudo apt opt gop stop remove --help
```

## pre-commit

this hook catches what lies next to secret files and may leak next: an editor backup, a copy in a sync folder, a cloud placeholder. it leaves `git` out of `--fail-on`: pre-commit passes the staged files, and a staged file is already a git finding, so with `git` the hook would fail on every commit of such a file.

```yaml
repos:
  - repo: local
    hooks:
      - id: mudo-check
        name: no editor backups or sync copies next to secret files
        entry: sudo /usr/local/bin/mudo apt opt gop stop remove check -q --fail-on editor_backup,sync,cloud
        language: unsupported
        files: '\.(env|pem|key)$'
```

- the path to `mudo` is absolute: sudo searches only its own `secure_path`, which does not include `~/.cargo/bin` or the npm prefix, and pre-commit runs `entry` without a shell, so `$(command -v mudo)` does not work there.
- older pre-commit versions name this language `system` instead of `unsupported`.
- sudo must not ask for a password. either run `sudo -v` in the same terminal before you commit, so sudo remembers you for a while, or use the [sudoers rule](#running-check-without-a-password). sudo remembers you only in that terminal, so commits from an ide do not see it.
- the hook blocks the commit on any exit code other than 0, not only on 5.

## ci

this job catches files of a git-ignored directory that once got into the history. a fresh checkout has no such directory, and every path must exist, so the job creates it empty first:

```sh
# actions/checkout needs fetch-depth: 0, or the history is not checked (exit code 6)
mkdir -p private
sudo "$(command -v mudo)" apt opt gop stop remove check --json --fail-on git private/ > mudo.json
```

fail the job on any exit code other than 0; an unknown code is a failure too. windows server has no inline sudo, so `check` does not run in windows ci.

## json

`check --json` prints the [`--json` output](reference.md#json-document) with `mode: "check"`, an `outcome` of `none_found` (exit 0), `found` (exit 5) or `not_fully_checked` (exit 6), and `fail_on` with the kinds in the order given. each target has its verdict, facts, copies, `not_checked` and `could_not_check`. a copy's `fails` is true when it made the run exit 5. `result` is always `null`.
