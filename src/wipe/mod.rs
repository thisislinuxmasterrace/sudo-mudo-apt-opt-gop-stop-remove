//! erases the free space of a filesystem: one pass per pass count, each pass fills the free blocks
//! with temporary files that disappear by themselves.

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub(crate) mod facts;
mod fill;
mod release;
mod temp;
#[cfg(windows)]
mod windows;

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

#[cfg(unix)]
use crate::document::Code;
use crate::document::Refusal;
use crate::erase::{Options, Pattern};
use crate::preview::human_bytes;
use crate::progress::Progress;

/// keeps every fill file on the directory selected before confirmation.
pub struct Directory {
    path: PathBuf,
    file: File,
    allow_protected: bool,
    /// the directory is a protected system path that `--i-know-what-i-am-doing` let through.
    protected: bool,
}

impl Directory {
    pub fn open(path: &Path, allow_protected: bool) -> io::Result<Self> {
        #[cfg(unix)]
        let file = fault_io!("open", open_directory(path))?;
        #[cfg(windows)]
        let file = windows::open_directory(path)?;
        let mut selected = Self {
            path: path.to_path_buf(),
            file,
            allow_protected,
            protected: false,
        };
        selected.protected = selected.check()?;
        Ok(selected)
    }

    pub fn is_protected(&self) -> bool {
        self.protected
    }

    /// free bytes of the opened volume, including the blocks reserved for root.
    pub fn free_bytes(&self) -> Option<u64> {
        #[cfg(unix)]
        {
            crate::storage::free_bytes_of_open(&self.file)
        }
        #[cfg(windows)]
        {
            windows::volume_space(&self.file).map(|(_, free)| free)
        }
    }

    /// refuses a directory that must not be filled. returns true for a protected path that was let through.
    /// runs again before every fill file: the check is on the opened directory, not on the path.
    fn check(&self) -> io::Result<bool> {
        #[cfg(unix)]
        {
            // the safety checks word their refusal for erasing; this is a fill.
            crate::safety::unix::check_wipe(&self.file, self.allow_protected).map_err(|err| {
                Refusal::new(
                    Code::of_io(&err, Code::Io),
                    err.to_string()
                        .replacen("refusing to change", "refusing to fill", 1),
                )
                .into_io_kind(err.kind())
            })?;
            if let Some((code, reason)) = crate::storage::opened_wipe_refusal(&self.file, false) {
                return Err(Refusal::new(code, format!("refusing to fill {reason}")).into_io());
            }
            // with the flag the first check passes anything but a root; ask again without it.
            Ok(self.allow_protected && crate::safety::unix::check_wipe(&self.file, false).is_err())
        }
        #[cfg(windows)]
        {
            let remote = windows::is_remote(&self.file)?;
            if let Some((code, reason)) = crate::storage::opened_wipe_refusal(&self.file, remote) {
                return Err(Refusal::new(code, format!("refusing to fill {reason}")).into_io());
            }
            let location = windows::checked_location(&self.file)?;
            crate::safety::validate_wipe_location(&self.path, &location, self.allow_protected)
                .map_err(Refusal::into_io)
        }
    }
}

/// opens `path` as a directory. a symlink is followed on purpose: the filesystem behind it is the one that gets filled.
#[cfg(unix)]
fn open_directory(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;

    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC)
        .open(path)
        .map_err(|err| {
            if err.raw_os_error() == Some(libc::ENOTDIR) {
                Refusal::new(Code::NotADirectory, "not a directory").into_io()
            } else {
                err
            }
        })
}

/// how a wipe ended.
pub struct Outcome {
    /// bytes written over all passes.
    pub written: u64,
    /// the pass that wrote more than the volume holds, which ends the run: the data never reached free blocks.
    pub exceeded_pass: Option<u32>,
}

/// wipes the free space visible to `dir`, `opts.passes` times.
///
/// a pass writes random data into new blocks until the volume is full, then removes the file.
/// the removed data stays in the free blocks, so each pass replaces the previous one. nothing is
/// overwritten in place, so this also works on copy-on-write filesystems.
///
/// the blocks reserved for root are filled too: sudo is mandatory, so this runs as root.
pub fn wipe_selected(dir: &Directory, opts: &Options) -> io::Result<Outcome> {
    // without a readable size a pass has no bound and runs until the volume is full, as before.
    #[cfg(unix)]
    let bound = crate::storage::total_bytes_of_open(&dir.file);
    #[cfg(windows)]
    let bound = windows::volume_space(&dir.file).map(|(total, _)| total);
    wipe_passes(dir, opts, None, bound)
}

fn wipe_passes(
    dir: &Directory,
    opts: &Options,
    limit: Option<u64>,
    bound: Option<u64>,
) -> io::Result<Outcome> {
    // the size is only known when a limit is given (tests); a wipe runs until the volume is full.
    let total = limit.map(|max| max.saturating_mul(u64::from(opts.passes)));
    let mut progress = Progress::new(total, opts.quiet);
    let result = wipe_each_pass(dir, opts, limit, bound, &mut progress);
    progress.finish();
    result
}

/// random for every pass: a fixed pattern adds nothing to blocks that are allocated fresh, and
/// zeros may not allocate blocks at all on a compressing filesystem. `--zero` ends with zeros.
fn pattern_for_pass(pass: u32, passes: u32, zero: bool) -> Pattern {
    if zero && pass + 1 == passes {
        Pattern::Zeros
    } else {
        Pattern::Random
    }
}

fn wipe_each_pass(
    dir: &Directory,
    opts: &Options,
    limit: Option<u64>,
    bound: Option<u64>,
    progress: &mut Progress,
) -> io::Result<Outcome> {
    let mut total = 0u64;
    let before = dir.free_bytes();
    for pass in 0..opts.passes {
        let pattern = pattern_for_pass(pass, opts.passes, opts.zero);
        if opts.verbose {
            progress.finish();
            crate::ui::message!(
                info,
                "  pass {}/{}: {}",
                pass + 1,
                opts.passes,
                pattern.name()
            );
        }
        let done = fill::fill_pass(dir, pattern, limit, bound, opts.verbose, progress)?;
        if done.written == 0 {
            if pass == 0 {
                break;
            }
            return Err(io::ErrorKind::StorageFull.into());
        }
        total += done.written;
        if done.exceeded {
            progress.finish();
            crate::ui::message!(
                warning,
                "{}: warning: pass {}/{} stopped after writing more than the volume size: the filesystem probably compresses or deduplicates the data, free space may not be wiped",
                crate::ui::shown(&dir.path),
                pass + 1,
                opts.passes
            );
            return Ok(Outcome {
                written: total,
                exceeded_pass: Some(pass + 1),
            });
        }
        if opts.verbose {
            progress.finish();
            crate::ui::message!(
                info,
                "  pass {}/{} done: {} written",
                pass + 1,
                opts.passes,
                human_bytes(done.written)
            );
        }
        // also after the last pass, so the volume is not left full when the run ends.
        if let Some(before) = before {
            space_given_back(dir, before, pass + 1, opts, progress)?;
        }
    }
    Ok(Outcome {
        written: total,
        exceeded_pass: None,
    })
}

/// waits for the filesystem to free the blocks of a finished pass. without that, the next pass
/// finds no free space on zfs. a timeout only warns: the next pass then fills what is free, and
/// after the last pass the filesystem frees the space later by itself.
fn space_given_back(
    dir: &Directory,
    before: u64,
    pass: u32,
    opts: &Options,
    progress: &mut Progress,
) -> io::Result<()> {
    let waited = release::wait_for_space(
        before,
        || dir.free_bytes(),
        || {
            if opts.verbose {
                progress.finish();
                crate::ui::message!(
                    plain,
                    "  waiting for the filesystem to free the space of pass {pass}"
                );
            }
        },
        release::POLL,
        release::TIMEOUT,
    );
    let back = match waited {
        // every pass is done: ctrl+c only ends the wait, the wipe itself is complete.
        Err(err) if err.kind() == io::ErrorKind::Interrupted && pass == opts.passes => {
            return Ok(());
        }
        result => result?,
    };
    if !back {
        let effect = if pass < opts.passes {
            "the next pass may fill less"
        } else {
            "the volume may still look full for a while"
        };
        progress.finish();
        crate::ui::message!(
            warning,
            "{}: warning: the space of pass {pass} was not freed within {} seconds, {effect}",
            crate::ui::shown(&dir.path),
            release::TIMEOUT.as_secs()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    const MIB: u64 = 1024 * 1024;

    // the unix production path checks the opened directory, not `validate_wipe_dir`. opening only.
    // a root may still be refused for its filesystem, never as protected. linux only: macos `/home`
    // links into `/System/Volumes/Data`, which is protected as part of `/System`.
    #[cfg(target_os = "linux")]
    #[test]
    fn user_data_roots_are_not_protected_for_a_fill() {
        for root in ["/home", "/mnt", "/media", "/srv"] {
            if !Path::new(root).is_dir() {
                continue;
            }
            if let Err(err) = Directory::open(Path::new(root), false) {
                assert!(!err.to_string().contains("protected"), "{root}: {err}");
            }
        }
    }

    fn options(passes: u32, zero: bool) -> Options {
        Options {
            passes,
            zero,
            verbose: false,
            force: true,
            kill_holders: false,
            allow_protected: false,
            quiet: true,
            verify: false,
        }
    }

    #[test]
    fn every_ordinary_pass_is_random() {
        for passes in 1..=5 {
            for pass in 0..passes {
                assert_eq!(pattern_for_pass(pass, passes, false), Pattern::Random);
            }
        }
    }

    #[test]
    fn zero_is_only_the_final_pass() {
        // `--zero` adds one pass to the count, so 3 means two ordinary passes and the zero pass.
        assert_eq!(pattern_for_pass(0, 3, true), Pattern::Random);
        assert_eq!(pattern_for_pass(1, 3, true), Pattern::Random);
        assert_eq!(pattern_for_pass(2, 3, true), Pattern::Zeros);
    }

    #[test]
    fn passes_leave_no_fill_file_behind() {
        let dir = tempfile::tempdir().unwrap();

        let outcome = wipe_passes(
            &Directory::open(dir.path(), false).unwrap(),
            &options(3, false),
            Some(3 * MIB),
            None,
        )
        .unwrap();

        assert_eq!(outcome.written, 9 * MIB);
        assert_eq!(outcome.exceeded_pass, None);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn zero_progress_can_end_the_first_pass_but_fails_a_later_pass() {
        let dir = tempfile::tempdir().unwrap();
        let selected = Directory::open(dir.path(), false).unwrap();
        let opts = options(2, false);
        let attempt = |nth| {
            crate::fault::with_failure("write", nth, libc::ENOSPC, || {
                wipe_passes(&selected, &opts, Some(4096), None)
            })
        };

        assert_eq!(attempt(1).unwrap().written, 0);
        assert_eq!(attempt(2).err().unwrap().kind(), io::ErrorKind::StorageFull);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn protected_override_distinguishes_a_protected_directory_from_a_fixture() {
        let dir = tempfile::tempdir().unwrap();
        let fixture = Directory::open(dir.path(), true).unwrap();
        assert!(!fixture.is_protected());
        let system = Directory::open(Path::new("/usr"), true).unwrap();
        assert!(system.is_protected());
    }

    #[cfg(unix)]
    #[test]
    fn cancellation_of_final_release_does_not_mark_wipe_incomplete() {
        const CHILD: &str = "MUDO_TEST_WIPE_RELEASE_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "wipe::tests::cancellation_of_final_release_does_not_mark_wipe_incomplete",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{stdout}{stderr}");
            assert!(stdout.contains("1 passed; 0 failed"), "{stdout}{stderr}");
            assert!(!stderr.contains("the space of pass"), "{stderr}");
            return;
        }

        use nix::sys::signal::{Signal, raise};

        let dir = tempfile::tempdir().unwrap();
        let selected = Directory::open(dir.path(), false).unwrap();
        let opts = options(2, false);
        let mut progress = Progress::new(None, true);
        space_given_back(&selected, 0, 1, &opts, &mut progress).unwrap();

        let _guard = crate::erase::InterruptGuard::install().unwrap();
        raise(Signal::SIGTERM).unwrap();
        assert!(crate::erase::check_interrupted().is_err());
        let early = space_given_back(&selected, u64::MAX, 1, &opts, &mut progress);
        assert_eq!(early.unwrap_err().kind(), io::ErrorKind::Interrupted);
        space_given_back(&selected, u64::MAX, 2, &opts, &mut progress).unwrap();
    }

    #[test]
    #[cfg(target_os = "linux")]
    #[ignore = "requires a disposable ext4 filesystem of at most 4 gib"]
    fn last_wipe_pass_stays_complete_when_release_wait_is_interrupted() {
        use std::cell::RefCell;

        use nix::fcntl::{FallocateFlags, fallocate};
        use nix::sys::signal::{Signal, raise};

        const CHILD: &str = "MUDO_TEST_WIPE_LAST_PASS_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "wipe::tests::last_wipe_pass_stays_complete_when_release_wait_is_interrupted",
                    "--ignored",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{stdout}{stderr}");
            assert!(stdout.contains("1 passed; 0 failed"), "{stdout}{stderr}");
            return;
        }

        thread_local! {
            static HOLD: RefCell<Option<(File, i64)>> = const { RefCell::new(None) };
        }

        let dir = tempfile::tempdir().unwrap();
        let selected = Directory::open(dir.path(), false).unwrap();
        let initial = selected.free_bytes().unwrap();
        assert!((16 * MIB..=4 * 1024 * MIB).contains(&initial));
        assert_eq!(
            nix::sys::statfs::fstatfs(&selected.file)
                .unwrap()
                .filesystem_type(),
            nix::sys::statfs::EXT4_SUPER_MAGIC
        );
        let bytes = (initial / 100 + 2 * MIB).try_into().unwrap();
        HOLD.set(Some((tempfile::tempfile_in(dir.path()).unwrap(), bytes)));

        let _guard = crate::erase::InterruptGuard::install().unwrap();
        let outcome = crate::fault::with_hook(
            "fsync",
            1,
            || {
                HOLD.with_borrow(|held| {
                    let (file, bytes) = held.as_ref().unwrap();
                    fallocate(file, FallocateFlags::empty(), 0, *bytes).unwrap();
                });
                raise(Signal::SIGTERM).unwrap();
            },
            || wipe_passes(&selected, &options(1, false), Some(4096), None),
        );
        assert!(crate::erase::interrupted());
        assert!(selected.free_bytes().unwrap() < initial - initial / 100 - MIB);
        assert_eq!(outcome.unwrap().written, 4096);
        HOLD.set(None);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    #[ignore = "waits for the full filesystem release timeout"]
    fn release_timeout_reports_whether_another_pass_remains() {
        const CHILD: &str = "MUDO_TEST_WIPE_RELEASE_TIMEOUT_PASS";
        if let Ok(pass) = std::env::var(CHILD) {
            let dir = tempfile::tempdir().unwrap();
            let selected = Directory::open(dir.path(), false).unwrap();
            space_given_back(
                &selected,
                u64::MAX,
                pass.parse().unwrap(),
                &options(2, false),
                &mut Progress::new(None, true),
            )
            .unwrap();
            return;
        }

        let run = |pass: &str| {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--ignored",
                    "--exact",
                    "wipe::tests::release_timeout_reports_whether_another_pass_remains",
                    "--nocapture",
                ])
                .env(CHILD, pass)
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap()
        };
        let first = run("1");
        let last = run("2");
        for (child, pass, effect) in [
            (first, 1, "the next pass may fill less"),
            (last, 2, "the volume may still look full for a while"),
        ] {
            let output = child.wait_with_output().unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{stdout}{stderr}");
            assert!(stdout.contains("1 passed; 0 failed"), "{stdout}{stderr}");
            assert!(
                stderr.contains(&format!("the space of pass {pass}")),
                "{stderr}"
            );
            assert!(stderr.contains(effect), "{stderr}");
        }
    }

    #[test]
    fn a_pass_beyond_the_volume_size_ends_the_run() {
        let dir = tempfile::tempdir().unwrap();

        // no limit and a 2 mib "volume": only the bound can stop the pass, as on a compressing filesystem.
        let outcome = wipe_passes(
            &Directory::open(dir.path(), false).unwrap(),
            &options(3, false),
            Some(10 * MIB),
            Some(2 * MIB),
        )
        .unwrap();

        assert_eq!(outcome.exceeded_pass, Some(1));
        assert!(outcome.written > 2 * MIB);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_is_not_a_directory() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a");
        fs::write(&file, b"x").unwrap();

        let err = Directory::open(&file, false).err().unwrap();

        assert_eq!(err.to_string(), "not a directory");
        assert_eq!(fs::read(&file).unwrap(), b"x");
    }
}
