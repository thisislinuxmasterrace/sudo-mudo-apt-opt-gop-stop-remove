# development

this page is for working on the code: building it, running the checks and tests, and the scripts and workflows around them. the code map is in [architecture](architecture.md), and the release procedure is in [releasing](../RELEASING.md).

**the tests erase and mount things.** run `cargo test` and the other test commands below only in a throwaway container or vm, never on a machine with data you care about.

## first steps

```sh
git clone https://github.com/thisislinuxmasterrace/sudo-mudo-apt-opt-gop-stop-remove
cd sudo-mudo-apt-opt-gop-stop-remove
cargo build --locked --bin mudo

# a dry run on a scratch file: it prints the preview and erases nothing
d=$(mktemp -d /var/tmp/mudo.XXXXXX) && echo secret > "$d/notes.txt"
sudo ./target/debug/mudo apt opt gop stop remove -n "$d/notes.txt"
rm -r "$d"
```

the lines depend on the storage. on a vm disk that does not report its type, the dry run prints:

```
  /var/tmp/mudo.xUcKSw/notes.txt  7 bytes

  no copies of known kinds found (git, editor backups, sync)
  ? cannot tell if overwrite reaches old blocks: / does not report its disk type
  not checked: earlier versions in free space, backup tools, swap

dry run: nothing was erased
```

before sending a change, run the format and lint [checks](#checks), which are safe anywhere, then the [tests](#tests) in a vm.

## toolchain

the minimum is rust 1.88 (`rust-version = "1.88"`, edition 2024). the code uses let-chains, which need 1.88, so the minimum must not be lowered. when dependencies or the edition change, re-check the minimum with `cargo check --all-targets --locked` on a 1.88 toolchain.

```sh
cargo build --release   # target/release/mudo
```

## checks

ci runs these same commands:

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo --config "target.$(rustc -vV | sed -n 's/^host: //p').runner=['sudo','-n']" test --all-targets --locked
```

the first two only read the code and are safe anywhere. the third runs the tests (see the warning at the top). the tool refuses to run without sudo, so the unix integration tests need real sudo: the `--config` part sets a cargo runner for your host target that starts every test binary through `sudo -n`. `-n` makes sudo fail instead of asking for a password, so run `sudo -v` first, or use a vm where sudo needs no password.

the windows and macos code only compiles on those systems or with their targets. to check that it still builds from another os, add the targets once with `rustup target add x86_64-pc-windows-gnu aarch64-apple-darwin`, then run the commands below. they compile the code; they do not run it.

```sh
cargo clippy --all-targets --target x86_64-pc-windows-gnu -- -D warnings
cargo clippy --all-targets --target aarch64-apple-darwin -- -D warnings
```

## tests

run the tests only in a throwaway container or vm. the unix integration tests use genuine sudo through the runner in [checks](#checks). some tests need unix or linux. the hard-link refusal applies only under root, so its tests need root. to check that an overwrite really happens in place, run the tests on an ext4 image, for example mounted through `fuse2fs`: a copy-on-write filesystem writes new data elsewhere, so it cannot prove an in-place overwrite.

the tool asks its confirmation question only when stdin and stderr are both terminals. a test that answers the question therefore runs the binary on a pseudo-terminal: `tests/common/terminal.rs` (unix) types each answer once its question appears and returns what the terminal showed, the echo included.

hosted windows ci runs the unit tests and the invocation tests, which check that a run without native sudo is refused. the positive cli integration tests need native sudo, which hosted runners lack: run them in a [windows vm](#windows-vm). no test erases a real block device: ci tests the device functions and the refusals only.

### fast linux vm checks

keep the default `target/` warm between checks in the same checkout. cargo enables incremental compilation in development and test builds by default. these builds keep file and line numbers for backtraces in project code and leave out the debug info of dependencies.

with `cargo-nextest` installed, run the non-device suite on an isolated linux vm where `/var/tmp` is on ext4:

```sh
host=$(rustc -vV | sed -n 's/^host: //p')
cargo nextest run --all-targets --locked --profile vm \
  --config "target.$host.runner=['sudo','-n','TMPDIR=/var/tmp','CI=1']"
```

the runner sets the temp directory after sudo, so the tests run on ext4, and `CI=1` makes a test fail instead of skipping itself when a setup step such as a mount fails. the `vm` profile in `.config/nextest.toml` skips tests whose names contain `device` and starts the slowest tests first. each erased file costs an fsync, so large test trees that only need many objects use empty directories.

### golden output

`tests/output_golden/` holds the exact cli output for each platform, so any change to what users see shows up as a diff:

- `linux.json` is checked by `cargo test`.
- `macos.json` is checked by the hosted macos ci job.
- `windows.json` is checked in the [windows vm](#windows-vm).

the macos and windows files store the `--version` number as `<version>`; linux checks the exact version.

each case runs with stdin, stdout and stderr on pipes. a pipe never answers the question, so the cases that reach the question stop there with exit code 2. linux also runs every case with stdin and stderr on one terminal, and macos runs its question cases that way (`decline-terminal`, `wipe-decline-terminal`).

a change to user-facing output must update every platform whose output changed. set `MUDO_GOLDEN_BLESS=1` to write the actual output instead of comparing, then review the diff:

- linux: `cargo --config "target.$host.runner=['sudo','-n','MUDO_GOLDEN_BLESS=1','TMPDIR=/var/tmp']" test --locked --test output_golden`
- macos: a failed ci comparison uploads the `macos-golden-actual` artifact. fetch it with `gh run download <run id> -n macos-golden-actual -D tests/output_golden`.
- windows: `MUDO_GOLDEN_BLESS=1 tests/windows/vm/run.sh`. a failed comparison keeps the output in `<shared>/results/<id>-windows.json`.

### demo

`docs/demo/demo.gif` in the readme is recorded with [vhs](https://github.com/charmbracelet/vhs) from `docs/demo/demo.tape`, which sources `docs/demo/setup.sh` for its made-up files. the recording erases one file, so make it on a test machine:

1. build with `cargo build --release --locked --bin mudo`.
2. run `vhs docs/demo/demo.tape` from the repository root. set `VHS_NO_SANDBOX=true` where the browser cannot start its sandbox.
3. shrink the result with `gifsicle -O3 --batch docs/demo/demo.gif`.

the tape creates `/home/ann` with sudo and removes it at the end. it uses the jetbrains mono font and the nord theme, and records at twice the width the readme shows, so the gif stays sharp. re-record it when the output of the preview changes. the published crate leaves `docs/demo/` out.

## windows vm

hosted windows runners have no native sudo, so the windows checks that need it run in a local windows 11 vm. `tests/windows/vm/run.sh` runs, under native sudo:

- the unit and invocation tests that windows ci runs,
- the locked-file scenarios (`tests/windows/locks.ps1`),
- the fat32 volume checks (`tests/windows/fat32.ps1`),
- the cloud placeholders of a sync root registered with the cloud filter api (`tests/windows/placeholders.ps1`),
- the bitlocker states on a virtual disk (`tests/windows/bitlocker.ps1`),
- the [golden output](#golden-output) corpus (`tests/output_golden/windows.ps1`).

it cross-builds with the `x86_64-pc-windows-gnu` target (needs mingw-w64 and `jq`), copies the binaries into the vm's shared folder and prints the vm's output. it exits with 0 when every check passed. results are kept in `<shared>/results/`.

the vm is a [dockurr/windows](https://github.com/dockur/windows) container on a linux host with `/dev/kvm`. set it up once:

```sh
mkdir -p ~/win/storage ~/win/shared
docker run -d --name mudo-windows --device /dev/kvm --device /dev/net/tun --cap-add NET_ADMIN \
  -p 127.0.0.1:8006:8006 -e VERSION=11 -e RAM_SIZE=4G -e CPU_CORES=4 \
  -v ~/win/storage:/storage -v ~/win/shared:/shared --stop-timeout 120 dockurr/windows
```

then:

1. wait for the windows install to finish. the screen is at `http://127.0.0.1:8006`.
2. copy `tests/windows/vm/runner.ps1` and `install-runner.ps1` to `~/win/shared/runner/`.
3. in the vm, from an administrator powershell, run once: `powershell -ExecutionPolicy Bypass -File \\host.lan\Data\runner\install-runner.ps1`.

the install script installs pwsh 7, turns on native sudo in inline mode and registers a logon task that starts the runner with the highest privileges. the runner watches `\\host.lan\Data\jobs` and runs one job at a time in the logged-on console. `MUDO_WIN_CONTAINER`, `MUDO_WIN_SHARED`, `MUDO_WIN_TARGET_DIR` and `MUDO_WIN_TIMEOUT` change the defaults of `run.sh`.

the checks run the gnu build, while the release archives use msvc. the fat32 checks create, fill and delete two virtual disks inside the vm; the bitlocker checks encrypt, suspend, decrypt and encrypt again one more.

## scripts

these run by hand or in a ci job, outside `cargo test`:

| script | what it checks | how it runs |
| --- | --- | --- |
| `npm/tests.mjs` | offline release archive, package and launcher checks (needs node, python 3, tar and unzip) | `node --test npm/tests.mjs` |
| `tests/windows/locks.ps1` | locked-file scenarios on windows, including unicode paths, json logging, a holder that shares delete and read-only files (needs pwsh 7+ and native sudo; touches only a fresh temp directory) | `tests/windows/vm/run.sh`, the `windows locks` workflow when the runner has native sudo, or `pwsh -File tests/windows/locks.ps1 -Binary <path>` |
| `tests/windows/fat32.ps1` | free-space wipe on disposable 128 mib and 5 gib fat32 virtual disks (administrator, vm only) | `tests/windows/vm/run.sh` |
| `tests/windows/placeholders.ps1` | in-sync, pinned and dehydrated placeholders of a sync root registered for the test are refused and keep their bytes, and a plain file there is erased (administrator, vm only) | `tests/windows/vm/run.sh` |
| `tests/windows/bitlocker.ps1` | the json `facts.protection` of a file on a disposable 2 gib bitlocker virtual disk: off, used space only, suspended, converting and on (administrator, vm only; skipped where windows has no bitlocker) | `tests/windows/vm/run.sh` |
| `tests/output_golden/macos.py capture\|check [--actual <path>] <binary> <corpus>` | exact macos pipe output through sudo, with and without `-q`, and the questions on a terminal | the macos ci job |
| `tests/output_golden/windows.ps1` | exact windows pipe output through native sudo, with and without `-q` (vm only) | `tests/windows/vm/run.sh` |
| `tests/windows/vm/run.sh` | every windows check above plus the windows unit tests, in a local windows vm; `MUDO_GOLDEN_BLESS=1` rewrites `windows.json` | see [windows vm](#windows-vm) |
| `tests/network/network_fs.sh <binary> <mount dir> <nfs\|cifs>` | a file on a network mount gets the warning and is still erased; `free-space` there is refused | the manual `network filesystems` workflow (linux, root) |
| `.github/scripts/release-build.sh <target>` | the release build: remaps the `CARGO_HOME` and local rust-src paths that rustc embeds, so the binary does not depend on the build user, directory or rust-src. checked on linux gnu and musl: the same rustc and, for gnu, the same system c toolchain give the same bytes; macos and windows are not checked | the release workflow, or by hand |
| `tests/repro/run.sh [target...]` | builds the linux gnu and musl release binaries twice from two clean copies of `HEAD` (different directories, target dirs and `CARGO_HOME`) and compares their sha256 (needs network for the second registry) | by hand |
| `.github/scripts/sbom.sh [out dir]` | a cyclonedx json sbom per release target, timestamped with the commit time (needs `cargo install --locked cargo-cyclonedx`) | the release workflow's `sbom` artifact, never a release asset |
| `tests/manual/macos_bind_mount.sh [binary]` | a `-r` walk on macos does not enter a bind mount (`mount_nullfs`) or touch its source | by hand, macos only, needs `sudo` |

the homebrew, scoop, winget and aur package files are rendered from templates during a release; [releasing](../RELEASING.md) has the commands.

## harnesses

harnesses are measurements and test campaigns, run by hand outside `cargo test`. the guest runs build the static musl binary and boot a disposable ubuntu kvm guest in docker (needs `/dev/kvm`), so their writes stay inside the guest.

| harness | what it does | how it runs |
| --- | --- | --- |
| `tests/fs-matrix/` | erases files, trees, `--read-back` and `free-space` fixtures on ext4 (ordered and journal), xfs, btrfs (also with a snapshot), f2fs, zfs, vfat, exfat, ntfs3 and overlayfs, and counts raw marker copies left in each filesystem image | `tests/fs-matrix/run.sh` |
| `tests/interrupts/` | sends sigint, sigterm and sighup after seeded random delays to real erases on fresh ext4 and vfat loop mounts. it also raises each signal at every erase stage through the seam hook, a test-only hook in `src/erase/at.rs` that runs between a check and the action it guards (`tests/interrupts/seams.rs`; unit tests use the same hook to swap an entry). the erase is one pass, so the fixtures are files of 8 to 32 mib, and the `later` profile on one file waits until half of it is written (`wchar` in `/proc/<pid>/io`). like `tests/signals.rs` and the windows console test, it waits for the `-v` line `pass 1/1: random`, printed once the file is hidden and before the first write; a change to that line moves all three | `tests/fs-matrix/run.sh interrupts` (`MUDO_INTERRUPT_ITERATIONS`, `MUDO_INTERRUPT_SEED`) |
| `tests/performance/` | `files.py`: overwrite, 100,000-file dry-run walk and `--read-back` timings on ext4 `/var/tmp`; `free-space.sh`: `free-space` timings in the guest | `python3 tests/performance/files.py <binary>` (uses `sudo -n`); `tests/fs-matrix/run.sh performance` |
| `tests/parser-campaign.py <test binary> <property> [seconds]` | repeats one parser property test with fresh seeds, ten minutes by default | the `parser campaigns` workflow, or by hand with the `cargo test --no-run` binary |
| `tests/sanitizers/run.sh [miri\|asan\|tsan\|layout]...` | miri on the unit tests it can interpret (the `default-miri` profile in `.config/nextest.toml` says why the others are left out), address and thread sanitizers on the whole linux suite with `-Zbuild-std`, and the suite with `-Zrandomize-layout` (needs nightly with `miri` and `rust-src`, and cargo-nextest; runs as root like the checks) | by hand on linux; not a ci gate |

## ci

| workflow | trigger | content |
| --- | --- | --- |
| `ci.yml` | push to main and `dev-*`, pull request to main | fmt (ubuntu only), clippy and tests on ubuntu, macos and windows, the macos golden output and the packaging scripts; a `msrv` job on 1.88 (host, `x86_64-pc-windows-gnu` and `aarch64-apple-darwin` check); a `cargo audit` job on the committed `Cargo.lock` |
| `windows-locks.yml` | push to main and `dev-*`, pull request to main, manual | builds release and runs `tests/windows/locks.ps1` on windows-latest |
| `parser-campaigns.yml` | push to main and `dev-*` touching the parsers, manual | ten-minute generated-input runs of the macos plist and windows stream parsers on hosted runners |
| `network-fs.yml` | manual | mounts nfs and samba on localhost and runs `tests/network/network_fs.sh` |
| `release.yml` | `v*` tags, manual | checks that the tagged commit is on main and that the tag matches `Cargo.toml` and `CHANGELOG.md`, runs clippy and tests, generates the man page and completions, builds archives for seven targets with a `.sha256` each, and renders the homebrew, scoop, winget and aur files. a tag push also creates a github release; a manual run builds but does not release. see [releasing](../RELEASING.md) |

every action is pinned to a full commit sha with a version comment, and dependabot updates both for tagged actions. `dtolnay/rust-toolchain` is pinned to a commit on its master branch, which dependabot does not follow, so refresh it by hand. the toolchain versions (`stable`, the 1.88 msrv) are `toolchain:` inputs, also changed by hand. check node versions before bumping actions.

dependabot ignores major and minor updates of `rand`. rand is still 0.x, so a minor bump can break the api (0.9 to 0.10 renamed `RngCore` to `Rng`), and the code stays on 0.10 until it is ported to a later minor.

## conventions

- tracked prose and messages are public, english and lowercase; identifiers and external names keep their case.
- comments explain intent or constraints, not what the code already says.
- each `unsafe` block needs a `// safety:` comment with its invariant and a test that reaches it. known gaps: the windows reboot-deletion call and the success path of the disk sequence ioctl, which need a real system change or a real disk.
- no `unwrap()` or `expect()` outside tests, and no `todo!`, `dbg!` or `TODO`.
- use rustfmt defaults and clippy `-D warnings`.
- update the relevant docs when flags, refusals or `-y` behaviour change.
- errors name the path and the reason. temporary files are cleaned up on error and when the process is killed.
- keep tests grouped by topic, and split large files by responsibility.
