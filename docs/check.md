# check

`check <path>...` looks for the copies of known kinds of each path, the way the card of an erase does, and erases nothing. it changes no file, asks no question and needs no terminal, so it fits a pre-commit hook or a ci job.

```sh
sudo mudo apt opt gop stop remove check .env config/prod.key
sudo mudo apt opt gop stop remove check -q --fail-on editor_backup,sync,cloud .env
find . -name '*.pem' -print0 | sudo mudo apt opt gop stop remove check -q -0 --files-from -
```

`check` is a mode only as the first word after `remove`. a file named `check` is written `./check` or put after `--`; when such a file exists in the current directory, the mode prints `note: ./check exists; to erase that file, write ./check`.

## what it prints

on stdout, per path: its absolute path and one line per copy, or the detectors that found none. snapshots of the volume and a repository that an erase of the path would take are not copies of the path, so their lines follow the line that none was found. then the run's `not checked:` line and one line with the result.

```
/home/ann/proj/.env
  git: tracked and in the history of /home/ann/proj; not seen on fetched remotes
  editor backup: /home/ann/proj/.env~
/home/ann/proj/config/prod.key
  no copies of known kinds found (git, editor backups, sync)
not checked: other clones and forks, backup tools, swap
found: copies of known kinds for 1 of 2 paths
```

the other result lines are `none found: no copies of known kinds for 2 paths` and `not fully checked: git history (shallow clone); nothing else found`. when `--fail-on` leaves out one of `git`, `editor_backup`, `sync` or `cloud`, a copy of that kind is still listed under its path, so the result line speaks of `the kinds in --fail-on` instead: `none found: no copies of the kinds in --fail-on for 1 path`, `not fully checked: git history (shallow clone); no copies of the kinds in --fail-on found`.

- directories are always walked; `-r` is accepted and changes nothing. `--exclude` leaves entries out of the walk as it does for an erase, and they are counted in `not checked:`.
- `-v` adds each copy's actions and commands, and the verdict about overwriting on the path's volume. the json document always has the verdict. the command for editor backups names the backups alone: the path that was checked stays.
- `-q` prints one line per copy that counts, `<path>: <copy>`, then `not fully checked: ...` when that is the result, and always `not checked:` last. it is handy for `grep`; scripts should read `--json`.
- snapshots are printed as `snapshots: ...` lines. the trash is listed only in the json document.
- the whole work tree, or a tree that holds a repository's `.git` directory, is reported as `git: the repository <root> is part of this path; ...`: an erase would take its history, so it does not count.
- every path must exist before anything is looked at: a missing one is exit code 1 and nothing is checked. nothing else is refused, since nothing is erased: protected paths, roots and mount points are looked at like any other path.

## what counts

`--fail-on <kinds>` names the kinds that make `check` exit 5, comma-separated, with the json names of `copies[].kind`: `git`, `editor_backup`, `sync`, `cloud`, `snapshots`. the default is `git,editor_backup,sync,cloud`.

- `git`: the file is tracked, staged or in the history of its repository, or a tree has files that are. being inside a work tree is not a finding.
- `editor_backup`: a non-empty editor backup, swap or auto-save file next to a named file, or next to its file inside a walked tree. in a tree they are found from the directory listings the walk reads, with no further lookup; a backup name whose file is not in the same directory is not taken.
- `sync`: the path is in a sync folder.
- `cloud`: placeholders of a cloud provider (macos and windows).
- `snapshots`: only when named. snapshots belong to a volume or subvolume, not to one file, so they would count on almost every mac.

## exit codes

| code | when |
| --- | --- |
| 0 | every detector answered, and no copy of a named kind was found |
| 5 | a copy of a named kind was found, also when some check gave no answer |
| 6 | no such copy was found, but a check gave no full answer: git timed out, printed too much or could not read the repository (`git_unavailable`), a shallow clone, unreadable entries, or a snapshot probe without an answer. git counts only when `git` is named, a snapshot probe only when `snapshots` is |
| 1 | a path does not exist, no sudo, or an unreadable `--files-from` list |
| 2 | bad arguments, among them every option that erases or records an erase |

`-y`, `-f`, `-n`, `--log`, `--read-back`, `--i-know-what-i-am-doing` and `--kill-holders` are argument errors in `check` (`error: -y does not work with check, which erases nothing`), found before clap parses the rest; `--verify`, renamed to `--read-back`, is refused the same way. after `--` they are paths. sudoers joins the arguments with spaces before it matches them, and `*` matches spaces too, so a single argument `'check x'` would pass a rule for `... remove check *`: a first argument that is a mode word followed by whitespace is an argument error as well (`error: 'check x' is one argument: a mode word must be an argument of its own`). so a sudoers line for `check` never leads to an erase.

`check` reads a list only from stdin, `--files-from -`, since there is no question to answer. a list file is an argument error (`error: check reads --files-from only from stdin (--files-from -)`): `check` runs as root, so it could read a file the user cannot, and it prints every line that is not an existing path. stdin is opened by the user's shell with the user's rights.

## pre-commit

the hook catches what lies next to secret files and may leak next: an editor backup, a copy in a sync folder, a cloud placeholder. `git` is left out: pre-commit passes the staged files, and a staged file already counts.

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

- the path is absolute: sudo's `secure_path` does not see `~/.cargo/bin` or the npm prefix, and pre-commit runs `entry` without a shell, so `$(command -v mudo)` does not work there.
- the hook needs a cached sudo ticket. it is tied to the terminal, so commits from an ide do not see it.
- a NOPASSWD rule only in this form, and only for a binary that root owns: `ann ALL=(root) NOPASSWD: /usr/local/bin/mudo apt opt gop stop remove check *`. a rule for a file the user can write (`~/.cargo/bin/mudo`) gives root to every process of that user. a rule for all of `mudo` lets any process erase anything with `-y`. even the narrow rule lets `check` look as root at paths the user cannot see.
- the hook blocks the commit on any exit code other than 0, not only on 5.

## ci

this catches files of a git-ignored directory that once got into the history. a fresh checkout has no such directory, and every path must exist, so the job creates it empty first:

```sh
# actions/checkout needs fetch-depth: 0, or the history is not checked (exit code 6)
mkdir -p private
sudo "$(command -v mudo)" apt opt gop stop remove check --json --fail-on git private/ > mudo.json
```

fail the job on any exit code other than 0; an unknown code is a failure too. windows server has no inline sudo, so `check` does not run in windows ci.

## json

`check --json` prints the [document](reference.md#json-document) with `mode: "check"`, `outcome` `none_found` (0), `found` (5) or `not_fully_checked` (6), and `fail_on` with the kinds in the order given. each target has its verdict, facts, copies, `not_checked` and `could_not_check`; a copy's `fails` is true when it made the run exit 5. `result` is always `null`.
