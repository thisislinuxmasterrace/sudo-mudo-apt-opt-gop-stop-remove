# releasing

publish in order: github release, crates.io, npm, then homebrew and scoop, then winget and the aur. ci creates only the github release; publish the rest manually. replace `X.Y.Z` with the version (for example `0.2.0-rc.1` for a prerelease).

run the tag and publishing commands from a machine authenticated with github, crates.io and npm. stable versions go to all seven channels; a prerelease goes only to the github release, crates.io and npm (`--tag next`). release binaries are unsigned; macos notarization and windows authenticode are not configured.

## 0. prerequisites

- crates.io publishing access and npm login as `archhaze24`; npm may request a one-time password.
- node 18 or newer, python 3.11 or newer, `tar` and the [github cli](https://cli.github.com/) with `gh attestation verify`.
- access to `archhaze24/homebrew-tap` and `archhaze24/scoop-bucket`.
- for stable versions: an aur account with an ssh key, and a fork of `microsoft/winget-pkgs` (`gh repo fork microsoft/winget-pkgs --clone=false`, once).

## 1. prepare

1. bump `version` in `Cargo.toml` and run `cargo check --locked --all-targets` after `cargo update -w` so `Cargo.lock` follows. on linux, re-bless `tests/output_golden/linux.json` ([golden output](docs/development.md#golden-output)); only the version line changes.
2. finish `CHANGELOG.md`: the section `## [X.Y.Z] - <date>` must exist with the notes (they become the github release text). keep an empty `## [Unreleased]` above it and update the link references at the bottom. preview with `.github/scripts/release-notes.sh vX.Y.Z`.
3. check the install section of `README.md`: it lists only channels that work after the release.
4. run the checks: `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`, the non-device tests in an isolated machine using the [sudo test runner](docs/development.md#checks), and a check on the oldest supported rust version (`cargo +1.88.0 check --all-targets --locked`).
5. commit as `release: X.Y.Z`. run `cargo package --locked` in the clean checkout. if it passes, push `main` and wait until `ci` and `windows locks` are green. hosted windows runners have no native sudo, so `windows locks` skips its lock scenarios with a warning; run them with `tests/windows/vm/run.sh` (see [development](docs/development.md#windows-vm)) and expect `all windows checks passed`.
6. optionally run `gh workflow run release.yml --ref main` to validate seven target archives and packaging without a release. check that the `sbom` artifact has seven cyclonedx dependency lists (`.cdx.json`). `packaging-validation` uses fixture versions and urls. a manual run does not sign files, create a draft or publish anything. manual runs check `Unreleased`, or the cargo version's notes if it is empty.

## 2. github release

```
git tag -s vX.Y.Z -m "vX.Y.Z"
git push origin vX.Y.Z
```

the workflow checks the tag and changelog, runs the tests and builds seven targets. tags containing `-` create prereleases. for each target, check the archive, its `.sha256` file and its cyclonedx dependency list (`sudo-mudo-apt-opt-gop-stop-remove_<target>.cdx.json`, no version). each archive contains the binary, `LICENSE`, `README.md`, the linked guides and assets under `docs/`, `man/man1/` and `completions/`.

github signs a build attestation covering those 21 files. the workflow uploads them and the attestation bundle `provenance.sigstore.json` to a new draft. it compares all 22 uploaded file digests with the local files and checks the tag again before publishing that draft.

wait for success. a missing attestation stops package publication even for a prerelease. check all 22 asset names and [verify the archive for your platform](docs/distribution.md#verify-a-release-archive) before publishing packages.

if an upload or check fails, inspect the release and the workflow log. a rerun stops if a release or draft already exists for the tag. if the failed run left an incomplete draft, confirm its tag and commit, [delete only that draft](https://docs.github.com/en/repositories/releasing-projects-on-github/managing-releases-in-a-repository#deleting-a-release) and keep the tag. [rerun the failed jobs](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/re-run-workflows-and-jobs) on the original tag push. if a release is already public or the tag moved, stop and investigate.

## 3. crates.io

```
cargo publish
```

a published version cannot be overwritten. use `cargo yank --version X.Y.Z sudo-mudo-apt-opt-gop-stop-remove` if something is badly wrong.

## 4. npm

```
node npm/build.mjs vX.Y.Z            # downloads the release assets, checks their checksums, writes npm/dist/*
for p in sudo-mudo-apt-opt-gop-stop-remove-linux-x64 sudo-mudo-apt-opt-gop-stop-remove-linux-x64-musl sudo-mudo-apt-opt-gop-stop-remove-linux-arm64 sudo-mudo-apt-opt-gop-stop-remove-linux-arm64-musl sudo-mudo-apt-opt-gop-stop-remove-darwin-x64 sudo-mudo-apt-opt-gop-stop-remove-darwin-arm64 sudo-mudo-apt-opt-gop-stop-remove-win32-x64; do
  (cd "npm/dist/$p" && npm publish --dry-run --access public)   # look at the file list, then repeat without --dry-run
done
(cd npm/dist/sudo-mudo-apt-opt-gop-stop-remove && npm publish --dry-run)
```

publish the seven scoped platform packages with `--access public` first, then the unscoped launcher. add `--tag next` to every prerelease publication. `build.mjs` replaces its output directory and refuses unsafe or unmarked non-empty destinations. after 72 hours use `npm deprecate` instead of unpublishing.

## 5. verify

run in a clean, trusted directory. check that both version lines end in `X.Y.Z`, then remove the temporary cargo installation at `$root`.

```
sudo npx --package=sudo-mudo-apt-opt-gop-stop-remove@X.Y.Z mudo apt opt gop stop remove --version
if root=$(mktemp -d); then
  cargo install --locked --root "$root" sudo-mudo-apt-opt-gop-stop-remove --version "=X.Y.Z" &&
    sudo "$root/bin/mudo" apt opt gop stop remove --version
fi
```

## 6. homebrew and scoop

download the workflow's `packaging` artifact with `gh run download <run-id> -n packaging -D packaging-out`, or render it with `.github/scripts/render-packaging.sh vX.Y.Z`. both put the files in `packaging-out/`.

copy the `.rb` file to `Formula/` in `archhaze24/homebrew-tap` and the `.json` file to `bucket/` in `archhaze24/scoop-bucket`, commit and push. check with `brew install archhaze24/tap/sudo-mudo-apt-opt-gop-stop-remove` and `scoop bucket add archhaze24 https://github.com/archhaze24/scoop-bucket && scoop install sudo-mudo-apt-opt-gop-stop-remove`. skip this step for a prerelease. the templates are in `packaging/`.

## 7. winget and aur

stable versions only; skip this step for a prerelease. take `winget/` and `aur/` from the `packaging` artifact, or render them:

```
gh release download vX.Y.Z --pattern '*.sha256' --dir packaging-out/sums
python3 .github/scripts/render-winget.py vX.Y.Z packaging-out/sums packaging-out/winget
python3 .github/scripts/render-aur.py vX.Y.Z packaging-out/sums packaging-out/aur
```

the generators need a new or empty output directory. use fresh clone destinations; if these paths exist, choose others.

aur (the first push creates the package):

```
git clone ssh://aur@aur.archlinux.org/sudo-mudo-apt-opt-gop-stop-remove-bin.git /tmp/aur
cp packaging-out/aur/PKGBUILD packaging-out/aur/.SRCINFO /tmp/aur/
git -C /tmp/aur add PKGBUILD .SRCINFO
git -C /tmp/aur commit -S -m "X.Y.Z"
git -C /tmp/aur push origin HEAD:master
```

for winget, replace `archhaze24` in the commands below with the account that owns your fork.

```
gh repo sync archhaze24/winget-pkgs
git clone --depth 1 --sparse git@github.com:archhaze24/winget-pkgs.git /tmp/winget-pkgs
git -C /tmp/winget-pkgs sparse-checkout set manifests/t/thisislinuxmasterrace
git -C /tmp/winget-pkgs switch -c mudo-X.Y.Z
mkdir -p /tmp/winget-pkgs/manifests/t/thisislinuxmasterrace/SudoMudoAptOptGopStopRemove/X.Y.Z
cp packaging-out/winget/* /tmp/winget-pkgs/manifests/t/thisislinuxmasterrace/SudoMudoAptOptGopStopRemove/X.Y.Z/
git -C /tmp/winget-pkgs add manifests
git -C /tmp/winget-pkgs commit -S -m "New version: thisislinuxmasterrace.SudoMudoAptOptGopStopRemove version X.Y.Z"
git -C /tmp/winget-pkgs push -u origin HEAD
gh pr create --repo microsoft/winget-pkgs --head archhaze24:mudo-X.Y.Z --title "New version: thisislinuxmasterrace.SudoMudoAptOptGopStopRemove version X.Y.Z" --body ""
```

the first submission uses `New package:` instead of `New version:` in both messages. the winget-pkgs checks validate the pr; after it is merged, check with `winget install thisislinuxmasterrace.SudoMudoAptOptGopStopRemove`. check the aur with `yay -S sudo-mudo-apt-opt-gop-stop-remove-bin`.

`winget install` works only after the first winget-pkgs submission is merged; add the winget line to the install section of `README.md` then.

## notes

- see [distribution](docs/distribution.md#verify-a-release-archive) if macos blocks a verified download.
- the musl platform packages carry a fully static binary; the launcher also detects musl at runtime and falls back to it when the glibc package is missing.
