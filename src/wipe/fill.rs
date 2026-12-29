//! one fill pass: temporary files written until the volume is full, a size bound is crossed or a limit is reached.

use std::fs::File;
use std::io::{self, Write};

use super::{Directory, temp, volume::is_out_of_space};
use crate::erase;
use crate::preview::human_bytes;

const CHUNK: usize = 1024 * 1024;
const GIB: u64 = 1024 * 1024 * 1024;
#[cfg(any(windows, test))]
const FAT32_LIMIT: u64 = 4 * GIB - CHUNK as u64;

/// how a pass ended.
pub(super) struct Done {
    /// bytes written in the pass.
    pub written: u64,
    /// the pass wrote more than `bound`: the data did not land in free blocks.
    pub exceeded: bool,
}

/// fills the free space with random data, using more files when a file reaches its size limit.
/// `bound` is the volume size: writing past it proves the filesystem does not store the data as written.
pub(super) fn fill_pass(
    dir: &Directory,
    limit: Option<u64>,
    bound: Option<u64>,
    verbose: bool,
) -> io::Result<Done> {
    #[cfg(windows)]
    // fat32 reports disk full when a write crosses its per-file limit, even with free space left.
    let file_limit = match crate::storage::opened_filesystem_name(&dir.file).as_deref() {
        Some("fat32") | None => Some(FAT32_LIMIT),
        _ => None,
    };
    #[cfg(not(windows))]
    let file_limit = None;
    fill_pass_with(limit, bound, |remaining, offset| {
        fill_file(dir, remaining, file_limit, offset, verbose)
    })
}

fn fill_pass_with<F>(
    limit: Option<u64>,
    bound: Option<u64>,
    mut fill_file: impl FnMut(Option<u64>, u64) -> io::Result<Option<Fill<F>>>,
) -> io::Result<Done> {
    // one byte past the bound is enough to prove the pass went beyond the volume.
    let past_bound = bound.map(|size| size.saturating_add(1));
    let cap = match (limit, past_bound) {
        (Some(limit), Some(past)) => Some(limit.min(past)),
        (limit, past) => limit.or(past),
    };
    let mut total = 0u64;
    // closing an earlier file here would let the allocator reuse its blocks instead of filling new ones.
    let mut files = Vec::new();
    loop {
        let remaining = cap.map(|max| max - total);
        if remaining == Some(0) {
            break;
        }
        let Some(fill) = fill_file(remaining, total)? else {
            break;
        };
        total += fill.written;
        files.push(fill.file);
        if !fill.file_too_large || fill.written == 0 {
            break;
        }
    }
    Ok(Done {
        written: total,
        exceeded: bound.is_some_and(|size| total > size),
    })
}

struct Fill<F = File> {
    file: F,
    written: u64,
    file_too_large: bool,
}

/// writes random data into a new temporary file until the volume is full, the file reaches the
/// filesystem's size limit, or `limit` bytes are written. the caller keeps the file until the pass ends.
fn fill_file(
    dir: &Directory,
    limit: Option<u64>,
    file_limit: Option<u64>,
    offset: u64,
    verbose: bool,
) -> io::Result<Option<Fill>> {
    dir.check()?;
    let Some(file) = temp::create(dir)? else {
        #[cfg(windows)]
        super::windows::check_quota(&dir.file)?;
        return Ok(None);
    };
    #[cfg(windows)]
    // the handle fixes the directory identity, but its ancestry can change during creation.
    dir.check()?;
    let fill = write_file(
        file,
        limit,
        file_limit,
        offset,
        |total| {
            if verbose {
                crate::ui::message!(info, "    {} written", human_bytes(total));
            }
        },
        |file| fault_io!("fsync", file.sync_all()),
    )?;
    #[cfg(windows)]
    if !fill.file_too_large && limit != Some(fill.written) {
        super::windows::check_quota(&dir.file)?;
    }
    Ok(Some(fill))
}

fn write_file<F: Write>(
    mut file: F,
    limit: Option<u64>,
    file_limit: Option<u64>,
    offset: u64,
    mut report_gib: impl FnMut(u64),
    sync: impl FnOnce(&F) -> io::Result<()>,
) -> io::Result<Fill<F>> {
    let mut buf = vec![0u8; CHUNK];
    let mut written = 0u64;
    let mut file_too_large = false;

    loop {
        erase::check_interrupted()?;
        let remaining = limit
            .unwrap_or(u64::MAX)
            .min(file_limit.unwrap_or(u64::MAX))
            - written;
        let want = remaining.min(CHUNK as u64) as usize;
        if want == 0 {
            file_too_large = file_limit == Some(written) && limit != Some(written);
            break;
        }
        erase::fill(&mut buf[..want]);
        match write_chunk(&mut file, &buf[..want], file_limit.is_some()) {
            Ok(n) => {
                let previous = offset + written;
                written += n as u64;
                crate::progress::add(n as u64);
                let total = offset + written;
                if total / GIB > previous / GIB {
                    report_gib(total);
                }
            }
            Err(err) if is_out_of_space(&err) => break,
            Err(err) if written > 0 && is_file_too_large(&err) => {
                file_too_large = true;
                break;
            }
            Err(err) => return Err(err),
        }
    }

    // writes may be buffered, so only a successful flush establishes that the blocks were written.
    sync(&file)?;
    Ok(Fill {
        file,
        written,
        file_too_large,
    })
}

fn write_chunk(file: &mut impl Write, mut buf: &[u8], fat32: bool) -> io::Result<usize> {
    loop {
        match fault_io!("write", file.write(buf)) {
            // fat32 can reject a whole write when only part of it fits.
            Err(err) if fat32 && buf.len() > 1 && is_out_of_space(&err) => {
                erase::check_interrupted()?;
                buf = &buf[..buf.len() / 2];
            }
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            result => return result,
        }
    }
}

#[cfg(unix)]
fn is_file_too_large(err: &io::Error) -> bool {
    err.raw_os_error() == Some(libc::EFBIG)
}

#[cfg(windows)]
fn is_file_too_large(_err: &io::Error) -> bool {
    false
}

#[cfg(test)]
mod model;

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    const MIB: u64 = 1024 * 1024;

    #[cfg(target_os = "linux")]
    #[test]
    fn bounded_fill_stays_on_selected_directory_after_symlink_change() {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("original");
        let replacement = dir.path().join("replacement");
        fs::create_dir(&original).unwrap();
        fs::create_dir(&replacement).unwrap();
        let link = dir.path().join("link");
        symlink(&original, &link).unwrap();
        let selected = Directory::open(&link, false).unwrap();
        fs::remove_file(&link).unwrap();
        symlink(&replacement, &link).unwrap();
        let fill = fill_file(&selected, Some(21), None, 0, false)
            .unwrap()
            .unwrap();
        assert_eq!(fill.written, 21);
        let location = fs::read_link(format!("/proc/self/fd/{}", fill.file.as_raw_fd())).unwrap();
        assert_eq!(location.parent(), Some(original.as_path()));
        assert_eq!(fs::read_dir(&replacement).unwrap().count(), 0);
        assert_eq!(fs::read_dir(&original).unwrap().count(), 0);
    }

    #[test]
    fn zero_write_is_an_error() {
        struct ZeroWriter;
        impl Write for ZeroWriter {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Ok(0)
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        assert_eq!(
            write_chunk(&mut ZeroWriter, b"x", false)
                .unwrap_err()
                .kind(),
            io::ErrorKind::WriteZero
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn files_remain_open_until_pass_ends_or_fails() {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::MetadataExt;

        let dir = tempfile::tempdir().unwrap();
        for (failure, creating) in [
            (libc::ENOSPC, true),
            (libc::ENOSPC, false),
            (libc::EDQUOT, true),
            (libc::EIO, false),
            (libc::EINTR, false),
            (libc::EMFILE, true),
        ] {
            let mut originals = Vec::new();
            let mut clones = Vec::new();
            let mut calls = 0;
            let result = fill_pass_with(None, None, |_, _| {
                for (fd, dev, ino) in &originals {
                    let meta = fs::metadata(format!("/proc/self/fd/{fd}")).unwrap();
                    assert_eq!((meta.dev(), meta.ino()), (*dev, *ino));
                }
                calls += 1;
                if calls == 3 {
                    let error = io::Error::from_raw_os_error(failure);
                    return if creating {
                        temp::full_or_error(error)
                    } else {
                        Err(error)
                    };
                }
                let mut file = tempfile::tempfile_in(dir.path()).unwrap();
                file.write_all(b"x").unwrap();
                let meta = file.metadata().unwrap();
                originals.push((file.as_raw_fd(), meta.dev(), meta.ino()));
                clones.push(file.try_clone().unwrap());
                Ok(Some(Fill {
                    file,
                    written: 1,
                    file_too_large: true,
                }))
            });
            if failure == libc::ENOSPC && creating {
                assert_eq!(result.unwrap().written, 2);
            } else {
                assert_eq!(result.err().unwrap().raw_os_error(), Some(failure));
            }
            assert_eq!(calls, 3);
            for (fd, dev, ino) in originals {
                let same = fs::metadata(format!("/proc/self/fd/{fd}"))
                    .is_ok_and(|meta| (meta.dev(), meta.ino()) == (dev, ino));
                assert!(!same);
            }
            drop(clones);
        }
    }

    #[test]
    fn zero_progress_stops_pass() {
        let dir = tempfile::tempdir().unwrap();
        let mut calls = 0;
        let done = fill_pass_with(None, None, |_, _| {
            calls += 1;
            Ok(Some(Fill {
                file: tempfile::tempfile_in(dir.path()).unwrap(),
                written: 0,
                file_too_large: true,
            }))
        })
        .unwrap();
        assert_eq!((done.written, calls), (0, 1));
    }

    #[test]
    fn first_allocation_storage_full_means_nothing_written() {
        let done = fill_pass_with::<()>(None, None, |_, _| {
            temp::full_or_error(io::ErrorKind::StorageFull.into())
        })
        .unwrap();
        assert_eq!(done.written, 0);
        assert!(!done.exceeded);
    }

    #[test]
    fn fill_stops_at_limit() {
        let dir = tempfile::tempdir().unwrap();
        let limit = 2 * CHUNK as u64 + 5;

        let fill = fill_file(
            &Directory::open(dir.path(), false).unwrap(),
            Some(limit),
            None,
            0,
            false,
        )
        .unwrap()
        .unwrap();

        assert_eq!(fill.written, limit);
        assert!(!fill.file_too_large);
    }

    #[cfg(unix)]
    #[test]
    fn failed_fill_write_or_sync_leaves_no_named_file() {
        for call in ["write", "fsync"] {
            let dir = tempfile::tempdir().unwrap();
            let sentinel = dir.path().join("keep");
            std::fs::write(&sentinel, b"sentinel").unwrap();
            let selected = Directory::open(dir.path(), false).unwrap();
            let result = crate::fault::with_failure(call, 1, libc::EIO, || {
                fill_file(&selected, Some(4096), None, 0, false)
            });
            assert!(matches!(result, Err(error) if error.raw_os_error() == Some(libc::EIO)));
            assert_eq!(std::fs::read(&sentinel).unwrap(), b"sentinel");
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        }
    }

    #[test]
    fn fill_distinguishes_pass_and_file_limits() {
        let dir = tempfile::tempdir().unwrap();
        let selected = Directory::open(dir.path(), false).unwrap();
        let pass_limit = 32;

        for (file_limit, file_too_large) in [(pass_limit, false), (16, true), (64, false)] {
            let fill = fill_file(&selected, Some(pass_limit), Some(file_limit), 0, false)
                .unwrap()
                .unwrap();

            let expected = pass_limit.min(file_limit);
            assert_eq!(fill.written, expected);
            #[cfg(unix)]
            assert_eq!(fill.file.metadata().unwrap().len(), expected);
            assert_eq!(fill.file_too_large, file_too_large);
            drop(fill);
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        }
    }

    #[test]
    fn bounded_files_roll_over_until_pass_limit() {
        let dir = tempfile::tempdir().unwrap();
        let mut calls = 0;
        let done = fill_pass_with(Some(3 * MIB), None, |remaining, offset| {
            calls += 1;
            fill_file(
                &Directory::open(dir.path(), false).unwrap(),
                remaining,
                Some(2 * MIB),
                offset,
                false,
            )
        })
        .unwrap();
        assert_eq!((done.written, calls), (3 * MIB, 2));
        assert!(!done.exceeded);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn writing_past_the_volume_size_stops_the_pass() {
        let dir = tempfile::tempdir().unwrap();
        let done = fill_pass_with(None, Some(2 * MIB), |remaining, offset| {
            fill_file(
                &Directory::open(dir.path(), false).unwrap(),
                remaining,
                None,
                offset,
                false,
            )
        })
        .unwrap();
        assert!(done.exceeded);
        assert_eq!(done.written, 2 * MIB + 1);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn zero_pass_limit_skips_file_creation() {
        let done = fill_pass_with::<()>(Some(0), Some(MIB), |_, _| {
            panic!("a fill file must not be created for a zero limit");
        })
        .unwrap();

        assert_eq!(done.written, 0);
        assert!(!done.exceeded);
    }

    #[test]
    fn a_pass_that_fits_the_volume_is_not_exceeded() {
        let done = fill_pass_with(Some(MIB), Some(2 * MIB), |remaining, _| {
            Ok(Some(Fill {
                file: tempfile::tempfile().unwrap(),
                written: remaining.unwrap(),
                file_too_large: false,
            }))
        })
        .unwrap();
        assert_eq!(done.written, MIB);
        assert!(!done.exceeded);
    }
}
