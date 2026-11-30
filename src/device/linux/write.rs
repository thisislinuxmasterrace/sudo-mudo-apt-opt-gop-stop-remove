//! the writes to a device: opened with `O_DIRECT`, checked against the reading made before the confirmation,
//! written from an aligned buffer, with `fdatasync` after each pass.

use std::alloc::{self, Layout};
use std::fs::{File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::ptr::NonNull;

use crate::erase::{self, Options};
use crate::progress::Progress;

use super::facts::{Facts, inspect};
use super::target::Target;
use super::{ALIGN, CHUNK};

// blkgetdiskseq reads an unsigned 64-bit generation from linux's block device interface.
nix::ioctl_read!(read_disk_sequence, 0x12, 128, u64);

/// opens the device for writing with `O_DIRECT`, so the writes bypass the page cache. unless
/// `allow_busy`, it is opened with `O_EXCL` too: the kernel then refuses a device that is mounted or
/// claimed by another exclusive user, and keeps others from claiming it while it is open.
pub(super) fn open_for_write(target: &Target, allow_busy: bool) -> Result<File, String> {
    // verify the node without opening the device driver, then reopen that inode through procfs.
    let node = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
        .open(&target.path)
        .map_err(|err| open_error(&target.shown, &err))?;
    check_node(&node, target)?;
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
    check_node(&file, target)?;
    Ok(file)
}

fn check_node(file: &File, target: &Target) -> Result<(), String> {
    let shown = crate::ui::shown(&target.shown);
    let meta = file.metadata().map_err(|err| format!("{shown}: {err}"))?;
    if !meta.file_type().is_block_device() || meta.rdev() != target.rdev {
        return Err(format!("{shown}: the device changed while it was opened"));
    }
    Ok(())
}

/// the message for a device that could not be opened. EBUSY is the kernel's refusal of an exclusive
/// open, so it reads like the other refusals.
fn open_error(shown: &Path, err: &io::Error) -> String {
    let shown = crate::ui::shown(shown);
    if err.raw_os_error() == Some(libc::EBUSY) {
        return format!(
            "{shown}: the device is busy (mounted or claimed by the kernel or another program), refusing to erase it (--i-know-what-i-am-doing allows it)"
        );
    }
    let hint = if err.kind() == io::ErrorKind::PermissionDenied {
        " (erasing a device needs root)"
    } else {
        ""
    };
    format!("{shown}: could not open for writing: {err}{hint}")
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
    let opened = file
        .metadata()
        .map_err(|err| format!("{shown}: {err}"))?
        .rdev();
    let size =
        device_size(file).map_err(|err| format!("{shown}: could not read the size: {err}"))?;
    if now != *expected || opened != target.rdev || size != expected.size {
        return Ok(false);
    }
    if let Some(expected) = expected.disk_sequence {
        let mut sequence = 0u64;
        // safety: file owns the block device descriptor and sequence is writable for the call.
        unsafe { read_disk_sequence(file.as_raw_fd(), &mut sequence) }
            .map_err(|err| format!("{shown}: could not read the disk sequence: {err}"))?;
        return Ok(sequence == expected);
    }
    Ok(true)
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

/// writes every pass over the whole device, with `fdatasync` after each one. the buffer is allocated by the
/// caller, so a failed allocation is known before the first write.
/// the caller checks the initial state; `check` rechecks it before each subsequent pass.
pub(super) fn overwrite(
    file: &mut File,
    size: u64,
    buf: &mut [u8],
    opts: &Options,
    mut check: impl FnMut(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    let total = size.saturating_mul(u64::from(opts.passes));
    let mut progress = Progress::new(Some(total), opts.quiet);
    let result = overwrite_passes(file, size, buf, opts, &mut progress, &mut check);
    progress.finish();
    result
}

fn overwrite_passes(
    file: &mut File,
    size: u64,
    buf: &mut [u8],
    opts: &Options,
    progress: &mut Progress,
    check: &mut impl FnMut(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    for pass in 0..opts.passes {
        if pass > 0 {
            check(file)?;
        }
        let pattern = opts.pattern(pass);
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
        file.seek(SeekFrom::Start(0))?;
        let mut offset = 0u64;
        while offset < size {
            erase::check_interrupted()?;
            let len = (size - offset).min(buf.len() as u64) as usize;
            erase::fill(&mut buf[..len], pattern);
            file.write_all(&buf[..len]).map_err(|err| {
                io::Error::new(
                    err.kind(),
                    format!("write failed at offset {offset}: {err}"),
                )
            })?;
            progress.add(len as u64);
            offset += len as u64;
        }
        sync_pass(file).map_err(|err| {
            io::Error::new(err.kind(), format!("could not flush the pass: {err}"))
        })?;
    }
    Ok(())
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
mod tests {
    use super::*;

    #[test]
    fn data_sync_retries_eintr_and_propagates_io_errors() {
        let file = tempfile::tempfile().unwrap();
        crate::fault::with_failure("fdatasync", 1, libc::EINTR, || sync_pass(&file)).unwrap();
        let err =
            crate::fault::with_failure("fdatasync", 1, libc::EIO, || sync_pass(&file)).unwrap_err();
        assert_eq!(err.raw_os_error(), Some(libc::EIO));
    }

    fn options(passes: u32) -> Options {
        Options {
            passes,
            zero: false,
            verbose: false,
            force: true,
            kill_holders: false,
            allow_protected: false,
            quiet: true,
            verify: false,
        }
    }

    #[test]
    fn failed_check_stops_before_second_pass() {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(&[42; 16]).unwrap();
        let mut calls = 0;
        let err = overwrite(&mut file, 16, &mut [0; 16], &options(3), |file| {
            calls += 1;
            assert_eq!(file.metadata().unwrap().len(), 16);
            Err(io::Error::other("state check failed"))
        })
        .unwrap_err();

        assert_eq!(calls, 1);
        assert_eq!(err.to_string(), "state check failed");
        file.seek(SeekFrom::Start(0)).unwrap();
        let mut contents = [1; 16];
        std::io::Read::read_exact(&mut file, &mut contents).unwrap();
        assert_eq!(contents, [0; 16]);
    }

    #[test]
    fn checks_run_between_passes_after_previous_write() {
        let mut file = tempfile::tempfile().unwrap();
        let mut calls = 0;
        overwrite(&mut file, 16, &mut [0; 16], &options(3), |file| {
            file.seek(SeekFrom::Start(0))?;
            let mut contents = [0; 16];
            std::io::Read::read_exact(file, &mut contents)?;
            assert_eq!(contents, [if calls == 0 { 0 } else { 255 }; 16]);
            calls += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(calls, 2);
    }

    #[test]
    fn busy_is_a_refusal_that_names_the_flag() {
        let busy = io::Error::from_raw_os_error(libc::EBUSY);
        let err = open_error(Path::new("/dev/sdb"), &busy);

        assert!(err.starts_with("/dev/sdb: the device is busy"), "{err}");
        assert!(err.ends_with("(--i-know-what-i-am-doing allows it)"));
    }

    #[test]
    fn permission_denied_hints_at_root() {
        let denied = io::Error::from_raw_os_error(libc::EACCES);
        let err = open_error(Path::new("/dev/sdb"), &denied);

        assert!(err.starts_with("/dev/sdb: could not open for writing: "));
        assert!(err.ends_with("(erasing a device needs root)"), "{err}");
    }
}
