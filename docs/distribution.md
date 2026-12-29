# distribution

the command is `mudo`. run it in a terminal with sudo and the [five words](../README.md#use) in order, even for `--version`. see [uninstall](#uninstall) to remove a copy.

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

if you downloaded a release archive, [verify it](#verify-a-release-archive) before running anything from it. on windows, [set up native sudo](usage.md#invocation) first.

```sh
sudo mudo apt opt gop stop remove --version
```

it prints `sudo mudo apt opt gop stop remove` followed by the version. on unix, sudo's `secure_path` may leave out `~/.cargo/bin`, a user npm prefix or homebrew's prefix on linux. if sudo reports `command not found`, check that `command -v mudo` prints the full path of the copy you installed. only then pass that path to sudo.

```sh
sudo "$(command -v mudo)" apt opt gop stop remove --version
```

## cargo

```sh
cargo install sudo-mudo-apt-opt-gop-stop-remove
```

this builds the tool from crates.io and needs rust 1.88 or newer. it installs only the executable `mudo`, without the man page or completions. it lands in `~/.cargo/bin`, so see [check the install](#check-the-install) if sudo cannot find it.

## release archives

each [github release](https://github.com/thisislinuxmasterrace/sudo-mudo-apt-opt-gop-stop-remove/releases) has an archive for each of these systems, each with a `.sha256` file next to it:

- linux x86_64 and aarch64, each as a glibc build and as a static musl build. the glibc builds need glibc 2.39 or newer. check yours with `ldd --version`. the musl builds need no particular glibc, so use them on older distributions.
- macos x86_64 and arm64.
- windows x86_64 (msvc), as a `.zip`. the c runtime is linked in, so nothing else needs to be installed, but native system sudo still requires windows 11 24h2 or later and the [invocation setup](usage.md#invocation).

each archive holds the binary, the license, the readme, the guides and their assets under `docs/`, the man page in `man/man1/` and shell completions in `completions/` (bash, zsh, fish and powershell). you can read the man page in place with `man -l man/man1/mudo.1`.

### verify a release archive

run `uname -m` on linux or macos. pick the filename with `x86_64` for that result, or `aarch64` for either `aarch64` or `arm64`. the windows archive is for x64.

download the archive for your system and its matching `.sha256` file into the same directory. run the checks there without sudo, before unpacking the archive or running `mudo` as root. the examples use the planned `v0.5.0` release. set the tag and archive name to match your download.

the linux example uses x86_64 musl. on macos, use your `apple-darwin` archive and replace the last line with `shasum -a 256 -c "$archive.sha256"`. look for your archive name followed by `OK`.

```sh
tag=v0.5.0
repo=thisislinuxmasterrace/sudo-mudo-apt-opt-gop-stop-remove
archive="sudo-mudo-apt-opt-gop-stop-remove-$tag-x86_64-unknown-linux-musl.tar.gz"
sha256sum -c "$archive.sha256"
```

in windows powershell, the comparison must print `True`.

```powershell
$tag = "v0.5.0"
$repo = "thisislinuxmasterrace/sudo-mudo-apt-opt-gop-stop-remove"
$archive = "sudo-mudo-apt-opt-gop-stop-remove-$tag-x86_64-pc-windows-msvc.zip"
$expected = (Get-Content -LiteralPath "$archive.sha256" -Raw) -split '\s+'
(Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -eq $expected[0]
```

the checksum detects a damaged download. anyone who replaces the archive could replace the checksum too. versions through `v0.2.1` have no build attestation. if you require that proof, wait for an attested release. to control the build yourself, [build from source](#from-source).

for `v0.5.0` and later, including prereleases such as `v0.5.0-rc.1`, also [verify the build](https://cli.github.com/manual/gh_attestation_verify) in the same terminal. [install the github cli and sign in](https://docs.github.com/en/github-cli/github-cli/quickstart) first. this command checks the archive against the attestation signed by this repository's release workflow for your tag.

```
gh attestation verify "$archive" --repo "$repo" --source-ref "refs/tags/$tag" --signer-workflow "$repo/.github/workflows/release.yml"
```

by default, `gh` fetches the attestation from github. if you downloaded `provenance.sigstore.json` from the same release, you can append `--bundle provenance.sigstore.json` to use that file. with a local bundle, `gh` checks the repository name as it was at signing time.

`gh` must report a verified attestation. run `echo $?` on unix or `$LASTEXITCODE` in powershell immediately afterward and look for `0`. if a check fails or an expected attestation is missing, do not unpack or run the download.

after verification, unpack the archive with `tar -xzf "$archive"` on unix or extract all in windows explorer. open the extracted directory that holds the executable. run the following test only with a 0.5 archive. for earlier versions, follow the readme for that tag. in 0.5, `-n` prints a preview ending in `dry run: nothing was erased`. the next line lists the empty test file. the last command removes it.

on linux or macos:

```sh
if sample=$(mktemp); then
    sudo ./mudo apt opt gop stop remove -n "$sample"
    ls -l "$sample"
    rm -- "$sample"
fi
```

in an elevated windows powershell with [native sudo](usage.md#invocation):

```powershell
if ($sample = [System.IO.Path]::GetTempFileName()) {
    sudo .\mudo.exe apt opt gop stop remove -n $sample
    Get-Item -LiteralPath $sample
    Remove-Item -LiteralPath $sample
}
```

to install it, copy `mudo` or `mudo.exe` to a directory on your `PATH`.

the macos binaries lack an apple developer signature and notarization. if macos blocks a binary you have verified and trust, follow [apple's instructions for opening unnotarized software](https://support.apple.com/en-us/102445).

## npm

on unix, `sudo npx` can run code from the current project or a downloaded package as root. use it only if you trust both.

```sh
# run once without a global install
sudo npx --package=sudo-mudo-apt-opt-gop-stop-remove mudo apt opt gop stop remove --dry-run venom.exe

# or install it
npm install -g sudo-mudo-apt-opt-gop-stop-remove
sudo mudo apt opt gop stop remove --help
```

npm needs node 18 or newer. the `mudo` launcher uses a platform package of the same version for linux x64 or arm64, macos x64 or arm64, or windows x64. linux needs glibc 2.39 or newer for the dynamic build. on older glibc, musl or an unknown version, the launcher looks for the static musl build. if it cannot find a compatible package, reinstall without `--omit=optional`.

sudo must find both `mudo` and `node` on its path. if it cannot find node, use a [release archive](#release-archives).

on unix, node can turn different file names into the same string. the launcher refuses arguments containing the replacement character `U+FFFD`. use the native binary or pass the paths on stdin with `-0 --files-from -` and a nul byte after each path.

on unix with node 26.1 or later and `process.execve`, the binary replaces the launcher. otherwise the launcher forwards terminal signals to a separate process. killing the launcher with `SIGKILL` can leave the binary running. use ctrl+c and wait for the result.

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

installs the windows x64 executable as `mudo`. native sudo needs windows 11 24h2 or later and the [invocation setup](usage.md#invocation). winget gets stable versions only. if winget cannot find it, use [scoop](#scoop) or a [release archive](#release-archives).

## aur

```sh
yay -S sudo-mudo-apt-opt-gop-stop-remove-bin
```

any other aur helper works too. this installs the static musl binary, the man page and completions on x86_64 and aarch64. the aur gets stable versions only.

## from source

open the root of the [source tree](https://github.com/thisislinuxmasterrace/sudo-mudo-apt-opt-gop-stop-remove) for the version you want, where `Cargo.toml` lives.

```sh
cargo build --release   # target/release/mudo
```

a source build produces only the binary. the man page and completions are generated separately from a checkout: see [reference: man page and completions](reference.md#man-page-and-completions). to work on the code, see [development](development.md).

## uninstall

use the package manager and installation prefix you used to install this copy. run only the command for that package.

| installed with | command |
| --- | --- |
| homebrew | `brew uninstall archhaze24/tap/sudo-mudo-apt-opt-gop-stop-remove` |
| aur | `sudo pacman -R sudo-mudo-apt-opt-gop-stop-remove-bin` |
| scoop | `scoop uninstall sudo-mudo-apt-opt-gop-stop-remove` |
| winget | `winget uninstall --id thisislinuxmasterrace.SudoMudoAptOptGopStopRemove --exact` |
| cargo install | `cargo uninstall sudo-mudo-apt-opt-gop-stop-remove` |
| npm install -g | `npm uninstall -g sudo-mudo-apt-opt-gop-stop-remove` |

npm removes the `mudo` launcher and the platform package it installed alongside the launcher. a one-time `npx` run can leave a cached copy but installs no global command.

if you only tried an archive in place, discard its extracted files, archive, checksum and bundle.

for a release archive or a source build, remove only the `mudo` or `mudo.exe` you copied or linked. if you installed the man page or completions by hand, remove those copies of `mudo.1`, `mudo.bash`, `_mudo`, `mudo.fish` or `_mudo.ps1` and any lines you added to your shell profile to load them. leave shared directories and other installs in place.
