//! the writes to a device: opened with `O_DIRECT`, checked against the reading made before the confirmation,
//! written from an aligned buffer, with `fdatasync` after each pass.

use std::alloc::{self, Layout};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::ptr::NonNull;

use crate::erase::{self, Options};
use crate::run::refusal::{BYPASS, plain};
use crate::ui::error::{Error, Help, Message};

use super::facts::{Facts, inspect};
use super::target::Target;
use super::{ALIGN, CHUNK};

// blkgetdiskseq reads an unsigned 64-bit generation from linux's block device interface.
nix::ioctl_read!(read_disk_sequence, 0x12, 128, u64);

/// opens the device for writing with `O_DIRECT`, so the writes bypass the page cache. unless
/// `allow_busy`, it is opened with `O_EXCL` too: the kernel then refuses a device that is mounted or
/// claimed by another exclusive user, and keeps others from claiming it while it is open.
pub(super) fn open_for_write(target: &Target, allow_busy: bool) -> Result<File, Error> {
    // verify the node without opening the device driver, then reopen that inode through procfs.
    let node = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
        .open(&target.path)
        .map_err(|err| open_error(&target.shown, &err))?;
    check_node(&node, target).map_err(plain)?;
    let access = if allow_busy {
        libc::O_DIRECT
    } else {
        libc::O_DIRECT | libc::O_EXCL
    };
    let file = OpenOptions::new()
        .write(true)
        .custom_flags(access | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(format!("/proc/self/fd/{}", node.as_raw_fd()))
        .map_err(|err| open_error(&target.shown, &err))?;
    check_node(&file, target).map_err(plain)?;
    Ok(file)
}

fn check_node(file: &File, target: &Target) -> Result<(), String> {
    let shown = crate::ui::shown(&target.shown);
    let meta = file.metadata().map_err(|err| format!("{shown}: {err}"))?;
    if !meta.file_type().is_block_device()
        || meta.rdev() != target.rdev
        || !matches!(crate::storage::names_device(&target.shown), Ok(true))
        || !still_named(target, &meta)?
    {
        return Err(format!("{shown}: the device changed while it was opened"));
    }
    Ok(())
}

/// a retained descriptor keeps writes on the selected node, but the path used for confirmation
/// and logging must still lead to it. checking both catches a replaced node at the same path.
fn still_named(target: &Target, opened: &fs::Metadata) -> Result<bool, String> {
    let unreadable = |err| {
        format!(
            "{}: could not recheck the device path: {err}",
            crate::ui::shown(&target.shown)
        )
    };
    let resolved = fs::canonicalize(&target.shown).map_err(unreadable)?;
    if resolved != target.path {
        return Ok(false);
    }
    let named = fs::metadata(&target.shown).map_err(unreadable)?;
    Ok(named.dev() == opened.dev() && named.ino() == opened.ino() && named.rdev() == target.rdev)
}

/// the error for a device that could not be opened. EBUSY is the kernel's refusal of an exclusive
/// open, so it reads like the other refusals that `--i-know-what-i-am-doing` lifts.
fn open_error(path: &Path, err: &io::Error) -> Error {
    if err.raw_os_error() == Some(libc::EBUSY) {
        return Error::new(
            crate::EXIT_STOPPED,
            Message::path(path)
                .and_text(" is busy (mounted or claimed by the kernel or another program)"),
        )
        .with_help(Help::fix(Message::text(BYPASS)));
    }
    let hint = if err.kind() == io::ErrorKind::PermissionDenied {
        " (erasing a device needs root)"
    } else {
        ""
    };
    plain(format!(
        "{}: could not open for writing: {err}{hint}",
        crate::ui::shown(path)
    ))
}

/// reads the device again and compares it with what was read before the confirmation. `Ok(false)`
/// means it changed. the open descriptor must still be the device it was opened as (fstat), and the size
/// is taken from it, which is what the writes use.
pub(super) fn unchanged(
    target: &Target,
    expected: &Facts,
    file: &mut File,
) -> Result<bool, String> {
    let shown = crate::ui::shown(&target.shown);
    let now = inspect(target).map_err(|err| format!("{shown}: {err}"))?;
    let opened = file.metadata().map_err(|err| format!("{shown}: {err}"))?;
    let size =
        device_size(file).map_err(|err| format!("{shown}: could not read the size: {err}"))?;
    if now != *expected || opened.rdev() != target.rdev || size != expected.size {
        return Ok(false);
    }
    if let Some(expected) = expected.disk_sequence {
        let mut sequence = 0u64;
        // safety: file owns the block device descriptor and sequence is writable for the call.
        unsafe { read_disk_sequence(file.as_raw_fd(), &mut sequence) }
            .map_err(|err| format!("{shown}: could not read the disk sequence: {err}"))?;
        if sequence != expected {
            return Ok(false);
        }
    }
    still_named(target, &opened)
}

/// the size of a block device, from the open file: seeking from the end gives the device size.
fn device_size(file: &mut File) -> io::Result<u64> {
    let size = file.seek(SeekFrom::End(0))?;
    file.seek(SeekFrom::Start(0))?;
    Ok(size)
}

/// `fdatasync`, called again when a signal interrupts it: the kernel does not restart it, and that is not an
/// erase interrupted by the user, so it is not reported as one.
fn sync_pass(file: &File) -> io::Result<()> {
    loop {
        match fault_io!("fdatasync", file.sync_data()) {
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            result => return result,
        }
    }
}

/// the write buffer of a device with this logical block size: one chunk, aligned to the larger of a page
/// and the block size.
pub(super) fn buffer_for(logical: u64) -> io::Result<AlignedBuf> {
    let logical = usize::try_from(logical).map_err(io::Error::other)?;
    AlignedBuf::new(CHUNK, ALIGN.max(logical))
}

/// even a failure of the first write can leave some bytes changed. only preparation and
/// checks before that call can establish that the device is untouched.
#[derive(Debug)]
pub(super) enum WriteError {
    Before(io::Error),
    Attempted(io::Error),
}

impl WriteError {
    fn between_writes(offset: u64, err: io::Error) -> Self {
        if offset == 0 {
            Self::Before(err)
        } else {
            Self::Attempted(err)
        }
    }
}

/// writes one pass of random data over the whole device, then `fdatasync`. the buffer is allocated by
/// the caller, so a failed allocation is known before the first write. the caller checks the state
/// right before; the written bytes go to the run's progress bar.
pub(super) fn overwrite(
    file: &mut File,
    size: u64,
    buf: &mut [u8],
    opts: &Options,
) -> Result<(), WriteError> {
    if opts.verbose {
        crate::ui::message!(info, "{}", erase::PASS_LINE);
    }
    file.seek(SeekFrom::Start(0)).map_err(WriteError::Before)?;
    let mut offset = 0u64;
    while offset < size {
        let check =
            || erase::check_interrupted().map_err(|err| WriteError::between_writes(offset, err));
        check()?;
        let len = (size - offset).min(buf.len() as u64) as usize;
        erase::fill(&mut buf[..len]);
        check()?;
        fault_io!("write", file.write_all(&buf[..len])).map_err(|err| {
            WriteError::Attempted(io::Error::new(
                err.kind(),
                format!("write failed at offset {offset}: {err}"),
            ))
        })?;
        crate::progress::add(len as u64);
        offset += len as u64;
    }
    sync_pass(file).map_err(|err| {
        WriteError::Attempted(io::Error::new(
            err.kind(),
            format!("could not flush the pass: {err}"),
        ))
    })
}

/// a write buffer whose address is a multiple of `align`, which `O_DIRECT` requires.
pub(super) struct AlignedBuf {
    ptr: NonNull<u8>,
    layout: Layout,
}

impl AlignedBuf {
    fn new(len: usize, align: usize) -> io::Result<Self> {
        if len == 0 {
            return Err(io::Error::other("the write buffer is empty"));
        }
        let layout = Layout::from_size_align(len, align).map_err(io::Error::other)?;
        // safety: alloc_zeroed needs a nonzero size: it is CHUNK, a constant of 1 mib, and the check above
        // rejects zero in any case. the alignment is a power of two, which from_size_align has checked.
        let ptr = unsafe { alloc::alloc_zeroed(layout) };
        let ptr = NonNull::new(ptr)
            .ok_or_else(|| io::Error::other("could not allocate the write buffer"))?;
        Ok(Self { ptr, layout })
    }

    pub(super) fn as_mut_slice(&mut self) -> &mut [u8] {
        // safety: ptr points to layout.size() bytes from alloc_zeroed, so they are initialized, and they are
        // freed only in drop. the &mut borrow of self makes this slice the only way to reach them.
        unsafe { std::slice::from_raw_parts_mut(self.ptr.as_ptr(), self.layout.size()) }
    }
}

impl Drop for AlignedBuf {
    fn drop(&mut self) {
        // safety: ptr was returned by alloc::alloc_zeroed with this layout, and is freed exactly once, here.
        unsafe { alloc::dealloc(self.ptr.as_ptr(), self.layout) }
    }
}

#[cfg(test)]
#[path = "write/confirmation_tests.rs"]
mod confirmation_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_check_before_the_first_write_can_prove_nothing_changed() {
        let signal = || io::Error::from(io::ErrorKind::Interrupted);
        assert!(matches!(
            WriteError::between_writes(0, signal()),
            WriteError::Before(_)
        ));
        assert!(matches!(
            WriteError::between_writes(512, signal()),
            WriteError::Attempted(_)
        ));
    }

    #[test]
    fn data_sync_retries_eintr_and_propagates_io_errors() {
        let file = tempfile::tempfile().unwrap();
        crate::fault::with_failure("fdatasync", 1, libc::EINTR, || sync_pass(&file)).unwrap();
        let err =
            crate::fault::with_failure("fdatasync", 1, libc::EIO, || sync_pass(&file)).unwrap_err();
        assert_eq!(err.raw_os_error(), Some(libc::EIO));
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
    fn buffered_writes_fit_full_logical_blocks() {
        for logical in [512, 4096, 8192] {
            let mut buffer = buffer_for(logical as u64).unwrap();
            let bytes = buffer.as_mut_slice();

            assert!(bytes.len() >= logical);
            assert!(bytes.len().is_multiple_of(logical));
            assert!(bytes.as_ptr().addr().is_multiple_of(ALIGN.max(logical)));
        }
    }

    #[test]
    fn block_dispatch_refuses_a_regular_file_before_writing() {
        use std::ffi::OsStr;
        use std::fs;
        use std::process::ExitCode;

        use clap::Parser;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data");
        fs::write(&path, b"original").unwrap();
        let cli = crate::cli::Cli::try_parse_from([OsStr::new("mudo"), path.as_os_str()]).unwrap();

        let exit = super::super::erase(&cli.paths, &cli, &options());
        assert_eq!(exit, ExitCode::from(crate::EXIT_STOPPED));
        assert_eq!(fs::read(&path).unwrap(), b"original");
    }

    #[test]
    fn the_confirmed_alias_must_still_name_the_opened_node() {
        let dir = tempfile::tempdir().unwrap();
        let node = dir.path().join("node");
        let alias = dir.path().join("alias");
        let replacement = dir.path().join("other");
        let file = File::create(&node).unwrap();
        let opened = file.metadata().unwrap();
        File::create(&replacement).unwrap();
        std::os::unix::fs::symlink(&node, &alias).unwrap();
        let target = Target {
            shown: alias.clone(),
            path: fs::canonicalize(&node).unwrap(),
            typed: alias.to_str().unwrap().to_owned(),
            name: "node".to_owned(),
            sys: dir.path().join("sys"),
            partition: false,
            rdev: opened.rdev(),
        };
        assert!(still_named(&target, &opened).unwrap());
        fs::rename(&alias, dir.path().join("original")).unwrap();
        assert!(still_named(&target, &opened).is_err());
        std::os::unix::fs::symlink(&replacement, &alias).unwrap();
        assert!(!still_named(&target, &opened).unwrap());
        fs::rename(dir.path().join("original"), &alias).unwrap();
        fs::rename(&replacement, &node).unwrap();
        assert!(!still_named(&target, &opened).unwrap());
    }

    #[test]
    fn checked_open_rejects_non_block_descriptors_even_with_the_same_number() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("replaced");
        std::fs::write(&path, b"original").unwrap();
        let target = Target {
            shown: path.clone(),
            path: path.clone(),
            typed: path.to_str().unwrap().to_owned(),
            name: "disk".to_owned(),
            sys: dir.path().join("disk"),
            partition: false,
            rdev: 0,
        };

        let error = open_for_write(&target, false).unwrap_err().what.to_string();
        assert!(error.ends_with("the device changed while it was opened"));
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
    }

    #[test]
    #[ignore = "requires the disposable virtio mutation probe disk"]
    fn block_check_compares_device_numbers_and_preserves_direct_access() {
        use nix::fcntl::{FcntlArg, fcntl};

        let path = Path::new("/dev/disk/by-id/virtio-mutation-probe");
        let mut target = Target::resolve(path).unwrap();
        let mut file = open_for_write(&target, false).unwrap();

        assert!(check_node(&file, &target).is_ok());
        let observed = inspect(&target).unwrap();
        assert!(observed.disk_sequence.is_some());
        assert!(unchanged(&target, &observed, &mut file).unwrap());
        target.rdev ^= 1;
        assert!(check_node(&file, &target).is_err());

        let flags = fcntl(&file, FcntlArg::F_GETFL).unwrap();
        assert_ne!(flags & libc::O_DIRECT, 0);
        assert_ne!(flags & libc::O_NONBLOCK, 0);
        assert_eq!(flags & libc::O_ACCMODE, libc::O_WRONLY);
        drop(file);

        let dir = tempfile::tempdir().unwrap();
        let alias = dir.path().join("alias");
        std::os::unix::fs::symlink(&target.path, &alias).unwrap();
        target.path = alias;
        target.rdev ^= 1;
        let error = open_for_write(&target, false).unwrap_err().what.to_string();
        assert!(error.ends_with("the device changed while it was opened"));
    }

    #[test]
    #[ignore = "requires the disposable virtio mutation probe disk"]
    fn device_log_location_is_validated_only_outside_dry_run() {
        use std::process::ExitCode;

        use clap::Parser;

        let args = [
            "mudo",
            "--i-know-what-i-am-doing",
            "--log",
            "/proc/mudo-mutation-probe.log",
            "/dev/disk/by-id/virtio-mutation-probe",
        ];
        let opts = Options {
            allow_protected: true,
            ..options()
        };
        let cli = crate::cli::Cli::try_parse_from(args.into_iter().chain(["--dry-run"])).unwrap();
        assert_eq!(
            super::super::erase(&cli.paths, &cli, &opts),
            ExitCode::from(crate::EXIT_DONE)
        );

        let cli = crate::cli::Cli::try_parse_from(args).unwrap();
        assert_eq!(
            super::super::erase(&cli.paths, &cli, &opts),
            ExitCode::from(crate::EXIT_STOPPED)
        );
    }

    #[test]
    fn final_partial_chunk_stops_at_the_selected_length() {
        use std::io::Read;

        // 1000 bytes in chunks of 384: two full chunks and a partial one, then the untouched tail.
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(&[42; 1024]).unwrap();
        overwrite(&mut file, 1000, &mut [0; 384], &options()).unwrap();

        let mut contents = Vec::new();
        file.seek(SeekFrom::Start(0)).unwrap();
        file.read_to_end(&mut contents).unwrap();
        assert_eq!(contents.len(), 1024);
        assert_ne!(contents[..1000], [42; 1000]);
        assert_eq!(contents[1000..], [42; 24]);
    }

    #[test]
    fn size_query_returns_the_end_and_restores_the_start() {
        let mut file = tempfile::tempfile().unwrap();
        file.set_len(19).unwrap();
        file.seek(SeekFrom::Start(8)).unwrap();

        assert_eq!(device_size(&mut file).unwrap(), 19);
        assert_eq!(file.stream_position().unwrap(), 0);
    }

    #[test]
    fn busy_is_a_refusal_that_names_the_flag() {
        let busy = io::Error::from_raw_os_error(libc::EBUSY);
        let err = open_error(Path::new("/dev/sdb"), &busy);

        assert_eq!(
            err.what.to_string(),
            "/dev/sdb is busy (mounted or claimed by the kernel or another program)"
        );
        assert_eq!(err.help.map(|help| help.plain()).as_deref(), Some(BYPASS));
        assert_eq!(err.code, crate::EXIT_STOPPED);
    }

    #[test]
    fn permission_denied_hints_at_root() {
        let denied = io::Error::from_raw_os_error(libc::EACCES);
        let err = open_error(Path::new("/dev/sdb"), &denied).what.to_string();

        assert!(err.starts_with("/dev/sdb: could not open for writing: "));
        assert!(err.ends_with("(erasing a device needs root)"), "{err}");
    }
}
