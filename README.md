# sudo mudo apt opt gop stop remove

when you really want to nuke the shit out of some files

`sudo mudo apt opt gop stop remove` erases files. it renames each file to a random hidden name, overwrites its contents with random data, then deletes it. it also erases directory trees and the free space of a volume. on linux it can overwrite a whole disk or partition. that mode is experimental, and its preview can point to the drive's own erase (such as nvme sanitize or ata security erase), which reaches blocks an overwrite cannot.

**it is best effort.** it overwrites the bytes the filesystem hands it and removes the name. it cannot reach copies kept elsewhere: blocks an ssd remaps inside the drive, the old blocks of a copy-on-write filesystem, snapshots, git history, sync services and backups. before erasing, it tells you which of these it found and what it could not check, and it never claims that data is unrecoverable. `--read-back` checks the new contents, not whether every old copy is gone. [guarantees and limits](docs/guarantees-and-limits.md).

[selling or giving away a device?](docs/giving-away.md) check which drives a reset covers and when to keep the device. [keeping secrets you will erase later](docs/keeping-secrets.md) explains how to protect files before the first save.

<img src="docs/demo/demo.gif" width="940" alt="check finds the git history and an editor backup of proj/.env; the erase card lists them, ? adds the details, y erases the file and names what is still there">

these examples require mudo 0.5. check `sudo mudo apt opt gop stop remove --version` first. on earlier versions `-n` could mean a pass count. in 0.5 a dry run (`-n`) prints the preview and erases nothing:

```
$ sudo mudo apt opt gop stop remove -n proj/.env
  /home/ann/proj/.env  18 bytes

  copies of known kinds:
    git: tracked, in the history of /home/ann/proj and on a fetched remote
      → change exposed passwords or revoke tokens. clones may have a copy
    editor backup: /home/ann/proj/.env~
      → to erase it too:
        sudo mudo apt opt gop stop remove -- proj/.env 'proj/.env~'
  ? cannot tell if overwrite reaches old blocks: / does not report its disk type
  not checked: other clones and forks, earlier versions in free space, backup tools, swap

dry run: nothing was erased
```

what each line means: [reading the screen](docs/usage.md#reading-the-screen).

## install

download a [release archive](https://github.com/thisislinuxmasterrace/sudo-mudo-apt-opt-gop-stop-remove/releases/latest) and [verify it before use](docs/distribution.md#verify-a-release-archive), or install with a package manager. check the version before using the examples.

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

cargo needs rust 1.88 or newer. the package is `sudo-mudo-apt-opt-gop-stop-remove`; the binary is `mudo`. sudo usually searches its own `secure_path`, not your `PATH`, so it may not find a binary in `~/.cargo/bin` or a user npm prefix. then run `sudo "$(command -v mudo)" apt opt gop stop remove ...`. the npm launcher also needs `node` on sudo's path. [platforms and setup](docs/distribution.md).

## build from source

in a checkout of the 0.5 source, use the built binary by its path.

```sh
cargo build --release
sudo ./target/release/mudo apt opt gop stop remove --help
```

## use

options and paths go after `remove`:

```sh
# dry run: show the preview you would see before the confirmation question; erase nothing
sudo mudo apt opt gop stop remove -n -r build/

# the same with the details: every copy found, what the tool learned about the disk
# and filesystem, and the commands it suggests (it prints them, never runs them)
sudo mudo apt opt gop stop remove -n -v venom.exe

# erase a file after the confirmation question (answer ? to see the details first)
sudo mudo apt opt gop stop remove venom.exe

# erase a tree but keep every .git in it; old-project itself stays, since it still holds .git
sudo mudo apt opt gop stop remove -r --exclude .git old-project/

# where else a secret lives: committed to git, an editor backup such as .env~, a sync folder.
# erases nothing, and exits with code 5 when it finds a copy, so it fits a pre-commit hook
sudo mudo apt opt gop stop remove check .env config/
```

yes, `sudo` and all five words, `apt opt gop stop remove` in that order, are required, even for `--help` and `--version`. the sudo check is a guard against running the tool by mistake, not a security boundary. [check](docs/check.md) has the exit codes and a pre-commit recipe.

on windows, use the native `sudo.exe` of windows 11 24h2 or later, with uac on and sudo set to inline, from an elevated console. an administrator console alone is not enough. [setup](docs/usage.md#invocation).

after the erase, the tool repeats what it did and names the copies it left, for example `erased 1 file (18 bytes)` and then `still there: git history, /home/ann/proj/.env~ (editor backup)`. nothing it prints proves that the data is unrecoverable.

## what -y does not do

`-y` (or `-f`) answers the questions for you. unlike `rm -f`, it does not force past refusals. the preview screen is still printed (unless `-q` is given too), and these are still refused:

- protected locations: system directories such as `/usr` and `/etc`, the filesystem root and your home directory as a whole (files inside it can be erased).
- on unix, a mount point given as a target.
- on unix, a hard-linked file whose other names are not all inside the tree being erased: overwriting one name would also wipe the data under the others.

naming a symlink removes only the link. if `link` points to a directory, naming `link/notes.txt` selects the real file inside it. a run of more than 1000 entries or 10 gib asks you to type the target's name or the entry count instead of `y`, so a reflexive `y` cannot erase something big. `-y` skips that too, except for a disk or partition, whose path must always be typed. [safety](docs/safety.md) lists every refusal and the option that lifts some of them.

## more

- [usage](docs/usage.md): reading the screen, confirmation, scripts, interrupts and windows locks
- [reference](docs/reference.md): flags, exit codes and json formats
- [free-space wiping](docs/free-space.md) and [linux devices](docs/devices.md)
- [check](docs/check.md): copies of secrets, for pre-commit hooks and ci
- [all documentation](docs/README.md), including build and contribution notes

[mit license](LICENSE).
