# sudo mudo apt opt gop stop remove

when you really want to nuke the shit out of some files

`sudo mudo apt opt gop stop remove` hides file names, overwrites the contents, then deletes the files. it handles directory trees and free space too. linux block-device erasure is experimental; its card also names the drive's own erase, which can reach blocks an overwrite does not.

**overwriting is best effort.** ssds, snapshots, copy-on-write filesystems and backups can keep old data. `--read-back` checks the new contents, not whether every old copy is gone. [limits](docs/guarantees-and-limits.md).

<img src="docs/demo/demo.gif" width="940" alt="check finds the git history and an editor backup of proj/.env; the erase card lists them, ? adds the details, y erases the file and names what is still there">

## install

download a [release archive](https://github.com/thisislinuxmasterrace/sudo-mudo-apt-opt-gop-stop-remove/releases/latest), or install with a package manager:

```sh
cargo install sudo-mudo-apt-opt-gop-stop-remove
# or
npm install -g sudo-mudo-apt-opt-gop-stop-remove
# or, on macos and linux
brew install archhaze24/tap/sudo-mudo-apt-opt-gop-stop-remove
```

on windows (🤮🤮🤮):

```powershell
scoop bucket add archhaze24 https://github.com/archhaze24/scoop-bucket
scoop install sudo-mudo-apt-opt-gop-stop-remove
```

on arch linux: `yay -S sudo-mudo-apt-opt-gop-stop-remove-bin` (or any aur helper).

cargo needs rust 1.88 or newer. the package is `sudo-mudo-apt-opt-gop-stop-remove`; the binary is `mudo`. if sudo cannot find it (`~/.cargo/bin`, a user npm prefix), run `sudo "$(command -v mudo)" apt opt gop stop remove ...`. [platforms and setup](docs/distribution.md).

## build from source

```sh
cargo build --release
sudo ./target/release/mudo apt opt gop stop remove --help
```

## use

once the `mudo` binary is on sudo's path:

```sh
# inspect first: the same screen as the question, nothing changes
sudo mudo apt opt gop stop remove -n -r build/

# the same with every copy found, the facts and the commands behind them
sudo mudo apt opt gop stop remove -n -v venom.exe

# erase a file, after confirmation (? at the question shows the details)
sudo mudo apt opt gop stop remove venom.exe

# erase a tree, keeping .git
sudo mudo apt opt gop stop remove -r --exclude .git old-project/

# copies of secrets in git, editor backups or sync folders; erases nothing, exit code 5 if found
sudo mudo apt opt gop stop remove check .env config/
```

yes, `sudo` and all five words are required, even for `--help` and `--version`.

on windows, use native system `sudo.exe` from an elevated console, with windows 11 24h2 or later, uac and inline sudo enabled. an admin console alone is insufficient. [setup](docs/usage.md#invocation).

before the question the tool shows the copies it found nearby (git, editor backups, sync folders, cloud placeholders, snapshots), whether an overwrite can reach old blocks on that storage, and what it did not check. nothing it prints proves that data is unrecoverable.

`-y` (or `-f`) skips questions, not protections, and still prints that screen. symlinks are removed without following their targets. protected paths and unix hard links still have safeguards. [safety](docs/safety.md).

## more

- [usage](docs/usage.md): confirmation, scripts, interrupts and windows locks
- [reference](docs/reference.md): flags, exit codes and json formats
- [free-space wiping](docs/free-space.md) and [linux devices](docs/devices.md)
- [check](docs/check.md): copies of secrets, for pre-commit hooks and ci
- [all documentation](docs/README.md), including build and contribution notes

[mit license](LICENSE).
