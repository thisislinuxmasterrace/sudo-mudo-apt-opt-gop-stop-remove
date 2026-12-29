//! erases the free space of a filesystem: one pass fills the free blocks with temporary files that
//! disappear by themselves.

pub(crate) mod facts;
mod fill;
mod release;
mod temp;
mod volume;
#[cfg(windows)]
mod windows;

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

#[cfg(unix)]
use crate::document::Code;
use crate::document::Refusal;
use crate::erase::Options;
use crate::preview::human_bytes;

/// keeps every fill file on the directory selected before confirmation.
pub struct Directory {
    path: PathBuf,
    file: File,
    /// lets a protected system path through; `free-space` never sets it, the tests of the fill do.
    allow_protected: bool,
}

impl Directory {
    pub fn open(path: &Path, allow_protected: bool) -> io::Result<Self> {
        #[cfg(unix)]
        let file = fault_io!("open", open_directory(path))?;
        #[cfg(windows)]
        let file = windows::open_directory(path)?;
        let selected = Self {
            path: path.to_path_buf(),
            file,
            allow_protected,
        };
        selected.check()?;
        Ok(selected)
    }

    /// free bytes of the opened volume, including the blocks reserved for root.
    pub fn free_bytes(&self) -> Option<u64> {
        #[cfg(unix)]
        {
            crate::storage::free_bytes_of_open(&self.file)
        }
        #[cfg(windows)]
        {
            windows::volume_space(&self.file)
                .ok()
                .and_then(|space| space.free)
        }
    }

    /// free bytes of the opened volume, as `free_bytes`, and how many of them are reserved for root,
    /// from one observation. windows reserves none.
    pub fn space(&self) -> (Option<u64>, Option<u64>) {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            crate::storage::free_and_reserved_bytes_of_open(&self.file)
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            (self.free_bytes(), None)
        }
    }

    /// match the trash to the opened filesystem even if the directory path changes.
    #[cfg(target_os = "linux")]
    pub(crate) fn dev(&self) -> Option<u64> {
        use std::os::unix::fs::MetadataExt;

        Some(self.file.metadata().ok()?.dev())
    }

    /// the device or dataset the opened directory's filesystem is mounted from, as linux names it:
    /// `/dev/sda2`, `/dev/mapper/vg-home` or `tank/home`. other sources, such as `overlay` or
    /// `none`, name nothing a reader could find.
    #[cfg(target_os = "linux")]
    pub fn source(&self) -> Option<String> {
        let table = crate::storage::mountinfo::read_table().ok()?;
        let entry = crate::storage::mountinfo::entry_for_file(&table, &self.file)?;
        let source = entry.source.to_str()?;
        (source.starts_with("/dev/") || entry.fs_type == "zfs").then(|| source.to_owned())
    }

    #[cfg(not(target_os = "linux"))]
    pub fn source(&self) -> Option<String> {
        None
    }

    /// refuses a directory that must not be filled. runs again before every fill file: the check is
    /// on the opened directory, not on the path.
    fn check(&self) -> io::Result<()> {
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
            if let Some((code, on)) = crate::storage::opened_wipe_refusal(&self.file, false) {
                return Err(Refusal::new(code, format!("is on {on}")).into_io());
            }
        }
        #[cfg(windows)]
        {
            let remote = windows::is_remote(&self.file)?;
            if let Some((code, on)) = crate::storage::opened_wipe_refusal(&self.file, remote) {
                return Err(Refusal::new(code, format!("is on {on}")).into_io());
            }
            let location = windows::checked_location(&self.file)?;
            crate::safety::validate_wipe_location(&self.path, &location, self.allow_protected)
                .map_err(Refusal::into_io)?;
        }
        volume::check_writable(&self.file)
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
    /// bytes written by the fill.
    pub written: u64,
    /// the fill wrote more than the volume holds, which ends the run: the data never reached free blocks.
    pub exceeded: bool,
}

/// wipes the free space visible to `dir` with one pass.
///
/// the pass writes random data into new blocks until the volume is full, then removes the file.
/// the removed data stays in the free blocks. nothing is overwritten in place, so this also works
/// on copy-on-write filesystems. random data, because zeros may not allocate blocks at all on a
/// compressing filesystem.
///
/// the blocks reserved for root are filled too: sudo is mandatory, so this runs as root.
pub fn wipe_selected(dir: &Directory, opts: &Options) -> io::Result<Outcome> {
    // without a readable size the pass has no bound and runs until the volume is full, as before.
    #[cfg(unix)]
    let bound = crate::storage::total_bytes_of_open(&dir.file);
    #[cfg(windows)]
    let bound = windows::volume_space(&dir.file)
        .ok()
        .map(|space| space.total);
    wipe_pass(dir, opts, None, bound)
}

fn wipe_pass(
    dir: &Directory,
    opts: &Options,
    limit: Option<u64>,
    bound: Option<u64>,
) -> io::Result<Outcome> {
    let before = dir.free_bytes();
    if opts.verbose {
        crate::ui::message!(info, "{}", crate::erase::PASS_LINE);
    }
    let done = fill::fill_pass(dir, limit, bound, opts.verbose)?;
    if done.written == 0 {
        return Ok(Outcome {
            written: 0,
            exceeded: false,
        });
    }
    if done.exceeded {
        crate::ui::message!(
            warning,
            "{}: warning: the fill stopped after writing more than the volume size: the filesystem probably compresses or deduplicates the data, free space may not be wiped",
            crate::ui::shown(&dir.path)
        );
        return Ok(Outcome {
            written: done.written,
            exceeded: true,
        });
    }
    if opts.verbose {
        crate::ui::message!(
            info,
            "  pass 1/1 done: {} written",
            human_bytes(done.written)
        );
    }
    // so the volume is not left full when the run ends.
    if let Some(before) = before {
        space_given_back(dir, before, opts)?;
    }
    Ok(Outcome {
        written: done.written,
        exceeded: false,
    })
}

/// waits for the filesystem to free the blocks of the finished fill, so the volume does not look
/// full when the run ends. a timeout only warns: the filesystem frees the space later by itself.
fn space_given_back(dir: &Directory, before: u64, opts: &Options) -> io::Result<()> {
    let waited = release::wait_for_space(
        before,
        || dir.free_bytes(),
        || {
            if opts.verbose {
                crate::ui::message!(
                    plain,
                    "  waiting for the filesystem to free the space of the fill"
                );
            }
        },
        release::POLL,
        release::TIMEOUT,
    );
    let back = match waited {
        // the fill is done: ctrl+c only ends the wait, the wipe itself is complete.
        Err(err) if err.kind() == io::ErrorKind::Interrupted => return Ok(()),
        result => result?,
    };
    if !back {
        crate::ui::message!(
            warning,
            "{}: warning: the space of the fill was not freed within {} seconds, the volume may still look full for a while",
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

    fn options() -> Options {
        Options {
            verbose: false,
            force: true,
            kill_holders: false,
            allow_protected: false,
            quiet: true,
            read_back: false,
        }
    }

    #[test]
    fn the_pass_leaves_no_fill_file_behind() {
        let dir = tempfile::tempdir().unwrap();

        let outcome = wipe_pass(
            &Directory::open(dir.path(), false).unwrap(),
            &options(),
            Some(3 * MIB),
            None,
        )
        .unwrap();

        assert_eq!(outcome.written, 3 * MIB);
        assert!(!outcome.exceeded);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn a_full_volume_ends_the_pass_with_nothing_written() {
        let dir = tempfile::tempdir().unwrap();
        let selected = Directory::open(dir.path(), false).unwrap();
        let outcome = crate::fault::with_failure("write", 1, libc::ENOSPC, || {
            wipe_pass(&selected, &options(), Some(4096), None)
        })
        .unwrap();

        assert_eq!(outcome.written, 0);
        assert!(!outcome.exceeded);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_protected_directory_is_filled_only_with_the_override() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Directory::open(dir.path(), false).is_ok());
        let refused = Directory::open(Path::new("/usr"), false).err().unwrap();
        assert_eq!(Code::of_io(&refused, Code::Io), Code::ProtectedPath);
        assert!(Directory::open(Path::new("/usr"), true).is_ok());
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
            assert!(!stderr.contains("the space of the fill"), "{stderr}");
            return;
        }

        use nix::sys::signal::{Signal, raise};

        let dir = tempfile::tempdir().unwrap();
        let selected = Directory::open(dir.path(), false).unwrap();
        let opts = options();
        space_given_back(&selected, 0, &opts).unwrap();

        // the fill is done when the wait starts, so a signal there only ends the wait.
        let _guard = crate::erase::InterruptGuard::install().unwrap();
        raise(Signal::SIGTERM).unwrap();
        assert!(crate::erase::check_interrupted().is_err());
        space_given_back(&selected, u64::MAX, &opts).unwrap();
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
            || wipe_pass(&selected, &options(), Some(4096), None),
        );
        assert!(crate::erase::interrupted());
        assert!(selected.free_bytes().unwrap() < initial - initial / 100 - MIB);
        assert_eq!(outcome.unwrap().written, 4096);
        HOLD.set(None);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    #[ignore = "waits for the full filesystem release timeout"]
    fn release_timeout_warns_that_the_volume_may_look_full() {
        const CHILD: &str = "MUDO_TEST_WIPE_RELEASE_TIMEOUT";
        if std::env::var_os(CHILD).is_some() {
            let dir = tempfile::tempdir().unwrap();
            let selected = Directory::open(dir.path(), false).unwrap();
            space_given_back(&selected, u64::MAX, &options()).unwrap();
            return;
        }

        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "wipe::tests::release_timeout_warns_that_the_volume_may_look_full",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stdout}{stderr}");
        assert!(stdout.contains("1 passed; 0 failed"), "{stdout}{stderr}");
        assert!(stderr.contains("the space of the fill"), "{stderr}");
        assert!(
            stderr.contains("the volume may still look full for a while"),
            "{stderr}"
        );
    }

    #[test]
    fn a_pass_beyond_the_volume_size_ends_the_run() {
        let dir = tempfile::tempdir().unwrap();

        // no limit and a 2 mib "volume": only the bound can stop the pass, as on a compressing filesystem.
        let outcome = wipe_pass(
            &Directory::open(dir.path(), false).unwrap(),
            &options(),
            Some(10 * MIB),
            Some(2 * MIB),
        )
        .unwrap();

        assert!(outcome.exceeded);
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
