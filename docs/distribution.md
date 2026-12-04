# distribution

this page lists every way to install `sudo mudo apt opt gop stop remove` and what each one puts on your machine. every method gives you one command, `mudo`, which you always run through sudo with the [five words](../README.md#use): `sudo mudo apt opt gop stop remove ...`.

## which one to pick

| you are on | use | you get |
| --- | --- | --- |
| macos, or linux on x86_64 or arm64 | [homebrew](#homebrew) | the binary, the man page and shell completions |
| arch linux | [aur](#aur) | the binary, the man page and shell completions |
| windows 11 24h2 or later | [scoop](#scoop), or [winget](#winget) once it is listed there | the binary |
| any system with rust 1.88 or newer | [cargo](#cargo) | the binary, built on your machine |
| any system with node 18 or newer | [npm](#npm) | the binary, behind a small node launcher |
| none of the above, or no package manager | [release archives](#release-archives) | the binary, the man page and shell completions, unpacked by hand |

## check the install

```sh
sudo mudo apt opt gop stop remove --version
```

it prints `sudo mudo apt opt gop stop remove` followed by the version. if sudo answers `command not found`, the binary is installed but sudo cannot see it: sudo usually searches only its own `secure_path`, which often leaves out `~/.cargo/bin`, a user npm prefix and homebrew's prefix on linux. pass the full path instead:

```sh
sudo "$(command -v mudo)" apt opt gop stop remove --version
```

on windows the tool also needs native system sudo, which comes with windows 11 24h2 or later and has to be turned on first. the steps are in [usage: invocation](usage.md#invocation).

## cargo

```sh
cargo install sudo-mudo-apt-opt-gop-stop-remove
```

this builds the tool from crates.io and needs rust 1.88 or newer. it installs only the executable `mudo`, without the man page or completions. it lands in `~/.cargo/bin`, so see [check the install](#check-the-install) if sudo cannot find it.

## release archives

each [github release](https://github.com/thisislinuxmasterrace/sudo-mudo-apt-opt-gop-stop-remove/releases) has an archive for each of these systems, each with a `.sha256` file next to it:

- linux x86_64 and aarch64, each as a glibc build and as a static musl build. the glibc builds need glibc 2.39 or newer (the version on the build machine at the time of writing); check yours with `ldd --version`. the musl builds need no particular glibc, so use them on older distributions.
- macos x86_64 and arm64.
- windows x86_64 (msvc), as a `.zip`. the c runtime is linked in, so nothing else needs to be installed, but native system sudo still requires windows 11 24h2 or later and the [invocation setup](usage.md#invocation).

each archive holds the binary, the license, the readme, the man page in `man/man1/` and shell completions in `completions/` (bash, zsh, fish and powershell). you can read the man page in place with `man -l man/man1/mudo.1`.

check the download with `sha256sum -c <archive>.sha256` (on macos, `shasum -a 256 -c <archive>.sha256`). this only detects a corrupted download. it cannot tell you whether the release itself was replaced, because the checksum comes from the same place as the archive.

the macos binaries are not signed or notarized, so macos may block a binary unpacked from a downloaded archive. remove the quarantine mark with `xattr -d com.apple.quarantine mudo`.

## npm

```sh
# run once without installing
sudo npx --package=sudo-mudo-apt-opt-gop-stop-remove mudo apt opt gop stop remove --dry-run venom.exe

# or install it
npm install -g sudo-mudo-apt-opt-gop-stop-remove
sudo mudo apt opt gop stop remove --help
```

npm needs node 18 or newer. it installs a small node launcher named `mudo` and, as an optional dependency, a platform package with the prebuilt binary for linux x64 or arm64, macos x64 or arm64, or windows x64. on a musl linux such as alpine the launcher picks the static musl build. it leaves the terminal to the binary, so the confirmation question works, and passes termination signals on to it. if the launcher says the platform package is not installed, npm skipped the optional dependency: reinstall without `--omit=optional`.

a global install into a user prefix has the same sudo problem as cargo: see [check the install](#check-the-install).

## homebrew

```sh
brew install archhaze24/tap/sudo-mudo-apt-opt-gop-stop-remove
```

installs the binary, the man page and completions on macos and linux, on arm64 and x64. linux gets the static musl build, so no particular glibc is required.

## scoop

```powershell
scoop bucket add archhaze24 https://github.com/archhaze24/scoop-bucket
scoop install sudo-mudo-apt-opt-gop-stop-remove
```

installs the windows x64 executable. native sudo needs windows 11 24h2 or later and the [invocation setup](usage.md#invocation).

## winget

```powershell
winget install thisislinuxmasterrace.SudoMudoAptOptGopStopRemove
```

installs the windows x64 executable as `mudo`. native sudo needs windows 11 24h2 or later and the [invocation setup](usage.md#invocation). winget gets stable versions only. the package appears there only after its first submission to the winget-pkgs repository is merged: if winget cannot find it, use [scoop](#scoop) or a [release archive](#release-archives).

## aur

```sh
yay -S sudo-mudo-apt-opt-gop-stop-remove-bin
```

any other aur helper works too. this installs the static musl binary, the man page and completions on x86_64 and aarch64. the aur gets stable versions only.

## from source

```sh
cargo build --release   # target/release/mudo
```

a source build produces only the binary. the man page and completions are generated separately from a checkout: see [reference: man page and completions](reference.md#man-page-and-completions). to work on the code, see [development](development.md).
