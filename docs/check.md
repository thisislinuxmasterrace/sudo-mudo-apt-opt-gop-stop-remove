# check

a secret file may also be in git history or an editor backup such as `.env~`. erasing the original can leave those copies behind. in a sync folder, deletion can spread to other devices. `check` reports possible copies and erases nothing.

use it before erasing something sensitive, to see what else to clean up, and in a pre-commit hook or a ci job, to catch a secret that is about to leak. it changes no file, asks no question and needs no terminal.

```sh
# where else do these files live?
sudo mudo apt opt gop stop remove check .env config/prod.key

# only editor backups, sync folders and cloud placeholders count; one line per finding
sudo mudo apt opt gop stop remove check -q --fail-on editor_backup,sync,cloud .env

# every .pem file below the current directory
find . -name '*.pem' -print0 | sudo mudo apt opt gop stop remove check -q -0 --files-from -
```

in the last example, `-0` reads paths separated by a nul byte, as `find -print0` writes them. this works even for names with a newline.

`check` needs sudo like every other run of the tool (see [invocation](usage.md#invocation)). running as root also means it can look into directories that your user cannot read.

`check` is a [mode](reference.md#flags): put it immediately after `remove`. `-y check file` is a usage error. to erase a file named `check`, write `./check` or put it after `--`. when such a file exists in the current directory, `check` reminds you: `note: ./check exists; to erase that file, write ./check`.

## what it prints

for each path you name, `check` prints its absolute path and one line per copy it found. it looks for the same [copies of known kinds](guarantees-and-limits.md#copies-of-known-kinds) that the preview of an erase shows. when it finds none, it can also name some checks that gave a full answer. then come one `not checked:` line, with places it did not look at, and one result line.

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
| `none found: no copies of known kinds for 2 paths` | the applicable checks found no copy that counts and reported no gap that affects the result | 0 |
| `not fully checked: git history (shallow clone); nothing else found` | nothing was found, but some check gave no full answer | 6 |

which copies count is set by [`--fail-on`](#what-counts). a copy of a kind left out of `--fail-on` is still listed under its path, but it does not count. when `--fail-on` leaves out any default kind, the result line speaks of `the kinds in --fail-on` instead of `known kinds`. the same two paths with `--fail-on sync`:

```
/home/ann/proj/.env
  git: tracked and in the history of /home/ann/proj; not seen on fetched remotes
  editor backup: /home/ann/proj/.env~
/home/ann/proj/config/prod.key
  no copies of known kinds found (git, editor backups, sync)
not checked: other clones and forks, backup tools, swap
none found: no copies of the kinds in --fail-on for 2 paths
```

a shallow clone cannot cause exit 6 with `--fail-on sync`. with `--fail-on git` and no matching copy, you would see `not fully checked: git history (shallow clone); no copies of the kinds in --fail-on found`.

when there is no finding tied to the path, `no copies of known kinds found` can be followed by these notes:

- a `git: could not check (...)` line when git gave no answer. it can make the result [not fully checked](#exit-codes).
- snapshots of the volume or subvolume. these count only with `snapshots` in `--fail-on`.
- a repository that is part of the path you named. erasing the path would take the history with it, so it is not a copy left behind:

  ```
  /home/ann/proj
    git: the repository /home/ann/proj is part of this path; erasing it takes the history, clones and remotes keep theirs
    editor backup: /home/ann/proj/.env~
  ```

  this requires a walk that covers the whole local `.git` directory. if some history can remain, mudo checks the repository. the editor backup in the same sample does count.

more about what is printed:

- directories are always walked; `-r` is accepted and changes nothing. `--exclude` leaves entries out of the walk as it does for an erase, and `not checked:` counts them: `not checked: what --exclude keeps (1 entry), ...`.
- being inside a trash folder is only a note in [json](#json). a separate [trash entry for the path](#linux-trash-and-thumbnails) counts.
- every path must exist before anything is looked at. a missing path is exit code 1, and nothing is checked. nothing else is refused, since nothing is erased: protected paths, filesystem roots and mount points are looked at like any other path.

### `-v`: what to do about each copy

`-v` adds what to do about each copy, and the [verdict](guarantees-and-limits.md#the-verdict-line) about overwriting on the path's volume (the `--json` output always has the verdict):

```
/home/ann/proj/.env
  git: tracked and in the history of /home/ann/proj; not seen on fetched remotes
    → if ever pushed or copied, change exposed passwords or revoke tokens
  editor backup: /home/ann/proj/.env~
    → to erase it:
      sudo mudo apt opt gop stop remove -- '.env~'
  ? cannot tell if overwrite reaches old blocks: / does not report its disk type
not checked: other clones and forks, backup tools, swap
found: copies of known kinds for 1 path
```

`check` suggests erasing only the backup. an erase preview suggests both files (`sudo mudo apt opt gop stop remove -- .env '.env~'`). mudo prints commands for a posix shell on unix or powershell on windows. if it cannot represent a name safely, it omits the command and keeps the finding.

### `-q`: one line per finding

`-q` prints one line per copy that counts, as `<path>: <copy>`, then the `not fully checked:` line when that is the result, and always `not checked:` last. copies that do not count and the other result lines are left out:

```
/home/ann/proj/.env: git: tracked and in the history of /home/ann/proj; not seen on fetched remotes
/home/ann/proj/.env: editor backup: /home/ann/proj/.env~
not checked: other clones and forks, backup tools, swap
```

for scripts, use [`--json`](#json).

## what counts

`--fail-on <kinds>` names the kinds of copies that make `check` exit 5, separated by commas. the default is `git,editor_backup,sync,cloud,shared_blocks,trash,thumbnail`. your list replaces it. the kinds, named as in `copies[].kind` of the [json](#json), are:

- `git`: the file is tracked, staged or in the history of its repository, or a tree you named has files that are. `git add -N` marks a path in the index without staging its contents. the index entry still counts. merely being inside a work tree is not a finding.
- `editor_backup`: a non-empty backup, swap or auto-save file that an editor left next to a file you named (`name~`, `.name.swp`, `name.bak`, `#name#`, ...), or next to a file inside a tree you named. inside a tree, backups are found from the directory listings that the walk already reads, with no further lookup, so a backup whose file is not in the same directory is not reported.
- `sync`: the path is in a sync folder. a sync folder is one that a client such as dropbox, onedrive, google drive, icloud drive, nextcloud or syncthing keeps in step with a server or with other devices. deletion can sync to other devices. the provider may keep deleted files and old versions.
- `cloud` (macos and windows): the path holds [cloud placeholders](guarantees-and-limits.md#by-kind-of-storage), files marked as dataless on macos, or offline or subject to recall on windows. windows can refuse to erase a downloaded cloud file even when it has none of these flags.
- `shared_blocks` (linux, on xfs and ocfs2): the filesystem reports at least one shared block, for example after `cp --reflink`. another file may keep those bytes. the block map does not identify that file or say whether the whole file matches. mudo opens the original read-only for its block map. it reads no file contents.
- `trash` (linux) counts an existing trash entry whose record names the target as its original path.
- `thumbnail` (linux) counts a cached preview whose metadata names the target.
- `snapshots`: counts only when you name it. [snapshots](guarantees-and-limits.md#by-kind-of-storage) cover a volume, subvolume or dataset, so they would count on almost every mac.

exit 0 does not prove there are no other copies. some checks only apply on certain systems. for example, `--fail-on cloud` can return 0 for a readable file on linux even though the cloud check cannot run there. json has no separate flag for an unsupported check.

### linux trash and thumbnails

name the file or directory itself while it still exists. mudo skips symbolic links at the end of the path. it looks for the resolved path and, when it can verify the same entry without `..`, the name you gave. a match may belong to an older file with that name.

```sh
sudo mudo apt opt gop stop remove check --fail-on trash,thumbnail scan.jpg
```

this command lists the matching paths and erases nothing. if the original is already gone, mudo cannot look it up.

a directory check does not look up desktop records for every file inside. an erase preview can also drop a file from the list when a parent directory already covers it. to see every matching path before erasing a tree, run `check` on the individual files first.

- **trash.** mudo reads [freedesktop trash records](https://specifications.freedesktop.org/trash/latest/) in `~/.local/share/Trash/info` and the user's trash at the top of the target volume. it matches `Path=` and checks that the corresponding file or directory exists in `files`. it does not read the discarded file. erasing `files/scan.jpg` leaves `info/scan.jpg.trashinfo` with the original path and, when available, the date. if your file manager offers permanent deletion for a single item in the trash, use that to remove the item and its record. this does not overwrite the data.
- **thumbnails.** mudo looks up the [freedesktop thumbnail](https://specifications.freedesktop.org/thumbnail/latest/) for the file address in the four size folders under `~/.cache/thumbnails`. it reads the matching png and checks its `Thumb::URI` field. a scan or photo may still be legible in a preview. for a deleted file such as `/home/ann/scan.jpg`, run `printf '%s' 'file:///home/ann/scan.jpg' | md5sum` with your own file address. use `%20` for a space. look for the printed hash followed by `.png` under `normal`, `large`, `x-large` and `xx-large`. check the image before acting on the name. the command can put the path in [shell history](usage.md#file-names-in-logs-and-shell-history).

`~` is the home directory of the user who ran sudo. mudo uses the default folders even if a desktop uses custom locations. mudo does not add copies to an erase. for an erase preview, use `sudo mudo apt opt gop stop remove -n -v scan.jpg` or enter `?` at the erase question. after an erase, you may see only a count. check for private paths before sharing output or logs.

a symbolic link in the cache path, a folder writable by other users, invalid metadata or a [search limit](reference.md#time-limits) can leave a check incomplete. matches already found still count.

## exit codes

`check` has two exit codes of its own, 5 and 6. scripts and hooks should treat every code other than 0 as a failure, including codes they do not know.

| code | when |
| --- | --- |
| 0 | the applicable checks found no copy that counts and reported no gap that affects the result |
| 5 | a copy of a kind in `--fail-on` was found, even if some check gave no full answer |
| 6 | no such copy was found, but a check gave no full answer (see below) |
| 1 | a path does not exist, the tool was not run through sudo, or the `--files-from` list could not be read |
| 2 | bad arguments, among them every option that erases or records an erase (see [what check refuses](#what-check-refuses)) |

if nothing counts as a finding, these gaps cause exit 6.

- git is missing, timed out, printed too much or could not read a repository. mudo asks at most four nested repositories per tree about history that will remain. reaching a fifth leaves a gap. these gaps count only when `git` is in `--fail-on`.
- the repository is a shallow clone, so its older history is missing. this also counts only with `git`.
- some entries could not be read, or a target disappeared or changed type after the walk. this counts for every `--fail-on` list.
- windows could not inspect the target path safely. `path_copies` counts when you select `git`, `editor_backup` or `sync`.
- windows could not show cloud placeholder attributes. this counts only when `cloud` is in `--fail-on`.
- the linux trash or thumbnail search was incomplete. each counts only if you select its kind.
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

fail the job on any exit code other than 0. windows server has no inline sudo, so `check` does not run in windows ci.

## json

`check --json` prints one [json document](reference.md#json-document). for a completed check, look for `mode: "check"` and the `outcome` of `none_found` (0), `found` (5) or `not_fully_checked` (6). `fail_on` lists the selected kinds in order, without duplicates. each target has its verdict, facts, copies, `not_checked` and `could_not_check`. a copy's `fails` is true when it counts toward exit 5. `result` is always `null`.

for `refused` (1) or `usage_error` (2), read [`errors`](reference.md#error-codes).
