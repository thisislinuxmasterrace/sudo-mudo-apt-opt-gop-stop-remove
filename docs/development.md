# development

the code map is in [architecture](architecture.md).

## toolchain

rust 1.88 or newer (`rust-version = "1.88"`, edition 2024). the code uses let-chains, so the minimum must not be lowered. re-check the minimum with `cargo check --all-targets --locked` on a 1.88 toolchain when dependencies or the edition change.

```sh
cargo build --release   # target/release/mudo
```

## checks

the same commands run in ci:

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo --config "target.$(rustc -vV | sed -n 's/^host: //p').runner=['sudo','-n']" test --all-targets --locked
```

the windows and macos code only compiles on those systems or with their targets. to check that it still builds from another os (needs `rustup target add x86_64-pc-windows-gnu aarch64-apple-darwin`; it compiles, it does not run):

```sh
cargo clippy --all-targets --target x86_64-pc-windows-gnu -- -D warnings
cargo clippy --all-targets --target aarch64-apple-darwin -- -D warnings
```

## tests

tests erase data. run them in a throwaway container or vm, never against real data. unix integration tests use genuine sudo and the runner above. some tests require unix or linux; root is needed for the root hard-link branch. use an ext4 image, for example through `fuse2fs`, to check in-place overwrites; copy-on-write filesystems cannot prove them.

the tool asks its question only when stdin and stderr are terminals, so a test that answers it runs the binary on a pseudo-terminal: `tests/common/terminal.rs` (unix) types each answer once its question appears and returns what the terminal showed, the echo included.

windows hosted ci runs unit and direct-invocation refusal tests. positive cli integration needs native sudo, which hosted runners lack: run it in a [windows vm](#windows-vm). no tests erase a real block device: ci tests device functions and refusals only.

### fast linux vm checks

keep the default `target/` warm between checks in the same checkout. cargo enables incremental compilation in development and test builds by default. these builds keep file and line numbers for backtraces in project code and omit dependency debuginfo.

with `cargo-nextest` installed, run the non-device suite on an isolated linux vm where `/var/tmp` is on ext4:

```sh
host=$(rustc -vV | sed -n 's/^host: //p')
cargo nextest run --all-targets --locked --profile vm \
  --config "target.$host.runner=['sudo','-n','TMPDIR=/var/tmp','CI=1']"
```

the runner sets the temp directory after sudo and makes mount setup failures fail the tests. the vm profile skips test names containing `device` and starts the slowest tests first. each erased file costs an fsync, so large test trees that only need an object count use empty directories.

### golden output

`tests/output_golden/` holds the exact cli output per platform: `linux.json` (checked by `cargo test`), `macos.json` (hosted macos ci) and `windows.json` (the [windows vm](#windows-vm)). the macos and windows corpora store the `--version` number as `<version>`; linux checks the exact version. a pipe never answers the question, so the question cases stop with exit code 2 there; linux also runs every case with stdin and stderr on one terminal, and macos runs its question cases that way (`decline-terminal`, `wipe-decline-terminal`). a change to user-facing output updates every platform whose output changed. set `MUDO_GOLDEN_BLESS=1` to write the actual output instead of comparing, then review the diff:

- linux: `cargo --config "target.$host.runner=['sudo','-n','MUDO_GOLDEN_BLESS=1','TMPDIR=/var/tmp']" test --locked --test output_golden`
- macos: a failed ci comparison uploads the `macos-golden-actual` artifact; `gh run download <run id> -n macos-golden-actual -D tests/output_golden`
- windows: `MUDO_GOLDEN_BLESS=1 tests/windows/vm/run.sh`; a failed comparison keeps the output in `<shared>/results/<id>-windows.json`

### demo

`docs/demo/demo.gif` in the readme is recorded with [vhs](https://github.com/charmbracelet/vhs) from `docs/demo/demo.tape`, which sources `docs/demo/setup.sh` for its made-up files. it erases one file, so record it on a test machine: `cargo build --release --locked --bin mudo`, then `vhs docs/demo/demo.tape` from the repository root (`VHS_NO_SANDBOX=true` where the browser cannot start its sandbox). it creates `/home/ann` with sudo and removes it at the end, and uses the jetbrains mono font and the nord theme. the gif is recorded at twice the width the readme shows it at, then shrunk with `gifsicle -O3 --batch docs/demo/demo.gif`. re-record it when the card's output changes; the crate leaves `docs/demo/` out.

## windows vm

`tests/windows/vm/run.sh` runs the windows checks in a local windows 11 vm under native sudo: the unit and invocation tests that windows ci runs, the locked-file scenarios (`tests/windows/locks.ps1`), the fat32 volume checks (`tests/windows/fat32.ps1`) and the [golden output](#golden-output) corpus (`tests/output_golden/windows.ps1`). it cross-builds with the `x86_64-pc-windows-gnu` target (needs mingw-w64 and `jq`), copies the binaries into the vm's shared folder and prints the vm's output; the exit code is 0 when every check passed. results are kept in `<shared>/results/`.

the vm is a [dockurr/windows](https://github.com/dockur/windows) container on a linux host with `/dev/kvm`. set it up once:

```sh
mkdir -p ~/win/storage ~/win/shared
docker run -d --name mudo-windows --device /dev/kvm --device /dev/net/tun --cap-add NET_ADMIN \
  -p 127.0.0.1:8006:8006 -e VERSION=11 -e RAM_SIZE=4G -e CPU_CORES=4 \
  -v ~/win/storage:/storage -v ~/win/shared:/shared --stop-timeout 120 dockurr/windows
```

wait for the install to finish (the screen is at `http://127.0.0.1:8006`), copy `tests/windows/vm/runner.ps1` and `install-runner.ps1` to `~/win/shared/runner/`, and run once in the vm, from an administrator powershell: `powershell -ExecutionPolicy Bypass -File \\host.lan\Data\runner\install-runner.ps1`. it installs pwsh 7, turns on native sudo in inline mode and registers a logon task that runs the runner with the highest privileges. the runner watches `\\host.lan\Data\jobs` and runs one job at a time in the logged-on console. `MUDO_WIN_CONTAINER`, `MUDO_WIN_SHARED`, `MUDO_WIN_TARGET_DIR` and `MUDO_WIN_TIMEOUT` change the defaults of `run.sh`.

the checks run the gnu build; release archives use msvc. the fat32 checks create, fill and delete two virtual disks inside the vm.

## scripts

run by hand or by a ci job, outside `cargo test`:

| script | what it checks | how it runs |
| --- | --- | --- |
| `npm/tests.mjs` | offline release archive, package and launcher checks (needs node, python 3, tar and unzip) | `node --test npm/tests.mjs` |
| `tests/windows/locks.ps1` | locked-file scenarios on windows, including unicode paths, json logging, a holder that shares delete and read-only files (needs pwsh 7+ and native sudo; touches only a fresh temp directory) | `tests/windows/vm/run.sh`, the `windows locks` workflow when the runner has native sudo, or `pwsh -File tests/windows/locks.ps1 -Binary <path>` |
| `tests/windows/fat32.ps1` | free-space wipe on disposable 128 mib and 5 gib fat32 virtual disks (administrator, vm only) | `tests/windows/vm/run.sh` |
| `tests/output_golden/macos.py capture\|check [--actual <path>] <binary> <corpus>` | exact macos pipe output through sudo, with and without `-q`, and the questions on a terminal | the macos ci job |
| `tests/output_golden/windows.ps1` | exact windows pipe output through native sudo, with and without `-q` (vm only) | `tests/windows/vm/run.sh` |
| `tests/windows/vm/run.sh` | every windows check above plus the windows unit tests, in a local windows vm; `MUDO_GOLDEN_BLESS=1` rewrites `windows.json` | see [windows vm](#windows-vm) |
| `tests/network/network_fs.sh <binary> <mount dir> <nfs\|cifs>` | a file on a network mount gets the warning and is still erased; `free-space` there is refused | the manual `network filesystems` workflow (linux, root) |
| `.github/scripts/release-build.sh <target>` | the release build: remaps the `CARGO_HOME` and local rust-src paths that rustc embeds, so the binary does not depend on the build user, directory or rust-src. checked on linux gnu and musl: the same rustc and, for gnu, the same system c toolchain give the same bytes; macos and windows are not checked | the release workflow, or by hand |
| `tests/repro/run.sh [target...]` | builds the linux gnu and musl release binaries twice from two clean copies of `HEAD` (different directories, target dirs and `CARGO_HOME`) and compares their sha256 (needs network for the second registry) | by hand |
| `.github/scripts/sbom.sh [out dir]` | a cyclonedx json sbom per release target, timestamped with the commit time (needs `cargo install --locked cargo-cyclonedx`) | the release workflow's `sbom` artifact, never a release asset |
| `tests/manual/macos_bind_mount.sh [binary]` | a `-r` walk on macos does not enter a bind mount (`mount_nullfs`) or touch its source | by hand, macos only, needs `sudo` |

## harnesses

measurements and campaigns, run by hand outside `cargo test`. the guest runs build the static musl binary and boot a disposable ubuntu kvm guest in docker (needs `/dev/kvm`); writes stay inside the guest.

| harness | what it does | how it runs |
| --- | --- | --- |
| `tests/fs-matrix/` | erases files, trees, `--read-back` and `free-space` fixtures on ext4 (ordered and journal), xfs, btrfs (also with a snapshot), f2fs, zfs, vfat, exfat, ntfs3 and overlayfs, and counts raw marker copies left in each filesystem image | `tests/fs-matrix/run.sh` |
| `tests/interrupts/` | sends sigint, sigterm and sighup after seeded random delays to real erases on fresh ext4 and vfat loop mounts, plus the seam test at each erase stage. the erase is one pass, so the fixtures are files of 8 to 32 mib, and the `later` profile on one file waits until half of it is written (`wchar` in `/proc/<pid>/io`). like `tests/signals.rs` and the windows console test, it waits for the `-v` line `pass 1/1: random`, printed once the file is hidden and before the first write; a change to that line moves all three | `tests/fs-matrix/run.sh interrupts` (`MUDO_INTERRUPT_ITERATIONS`, `MUDO_INTERRUPT_SEED`) |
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
| `release.yml` | `v*` tags, manual | checks that the tagged commit is on main and that the tag matches `Cargo.toml` and `CHANGELOG.md`, runs clippy and tests, generates the man page and completions, and builds archives for seven targets with a `.sha256` each, and renders the homebrew, scoop, winget and aur files. a tag push also creates a github release; a manual run builds but does not release. see [releasing](../RELEASING.md) |

every action is pinned to a full commit sha with a version comment, and dependabot updates both. dependabot ignores rand 0.x major and minor updates; the toolchain versions (`stable`, the 1.88 msrv) are `toolchain:` inputs changed by hand. check node versions before bumping actions.

## conventions

tracked prose and messages are public, english and lowercase; identifiers and external names keep their case. comments explain intent or constraints; each `unsafe` block needs a `// safety:` invariant and a test that reaches it (known gaps: the windows reboot-deletion call and the success path of the disk sequence ioctl, which need a real system change or a real disk). no `unwrap()` or `expect()` outside tests, `todo!`, `dbg!` or `TODO`. use rustfmt defaults and clippy `-D warnings`.

update the relevant docs when flags, refusals or `-y` behaviour change. errors should name the path and reason; clean temporary files on error and kill. keep tests grouped by topic and split large files by responsibility.
