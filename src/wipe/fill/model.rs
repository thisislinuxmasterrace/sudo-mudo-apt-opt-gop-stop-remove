//! synthetic allocation and write failures. the writer accepts a whole buffer or none of it.

use super::*;

struct Writer {
    left: usize,
    error: io::ErrorKind,
}

impl Write for Writer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.len() > self.left {
            return Err(self.error.into());
        }
        self.left -= data.len();
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn volume(left: usize) -> Writer {
    Writer {
        left,
        error: io::ErrorKind::StorageFull,
    }
}

#[test]
fn a_full_volume_on_the_next_allocation_keeps_the_first_files_count() {
    let done = fill_pass_with(None, None, |_, offset| {
        if offset == 0 {
            return Ok(Some(Fill {
                file: (),
                written: 7,
                file_too_large: true,
            }));
        }
        assert_eq!(offset, 7);
        temp::full_or_error(io::ErrorKind::StorageFull.into())
    })
    .unwrap();
    assert_eq!(done.written, 7);
    assert!(!done.exceeded);
}

#[test]
fn a_full_volume_on_the_first_write_still_needs_a_successful_sync() {
    for (space, sync_fails) in [(0, false), (0, true), (32, true)] {
        let mut synced = false;
        let result = fill_pass_with(Some(32), None, |remaining, offset| {
            write_file(
                volume(space),
                remaining,
                None,
                offset,
                |_| unreachable!(),
                |_| {
                    synced = true;
                    if sync_fails {
                        Err(io::ErrorKind::StorageFull.into())
                    } else {
                        Ok(())
                    }
                },
            )
            .map(Some)
        });
        assert!(synced);
        if sync_fails {
            assert_eq!(result.err().unwrap().kind(), io::ErrorKind::StorageFull);
        } else {
            assert_eq!(result.unwrap().written, 0);
        }
    }
}

#[test]
fn quota_and_permission_errors_do_not_end_a_fill_as_full() {
    for kind in [
        io::ErrorKind::PermissionDenied,
        io::ErrorKind::QuotaExceeded,
    ] {
        let error = temp::full_or_error::<()>(kind.into()).unwrap_err();
        assert_eq!(error.kind(), kind);
        let mut writer = Writer {
            left: 1,
            error: kind,
        };
        let error = write_chunk(&mut writer, b"ab", true).unwrap_err();
        assert_eq!(error.kind(), kind);
        assert_eq!(writer.left, 1);
    }
}

#[cfg(unix)]
#[test]
fn a_file_size_limit_on_the_first_byte_is_not_a_full_volume() {
    let result = crate::fault::with_failure("write", 1, libc::EFBIG, || {
        write_file(volume(1), Some(1), None, 0, |_| unreachable!(), |_| Ok(()))
    });
    assert_eq!(result.err().unwrap().raw_os_error(), Some(libc::EFBIG));
}

#[test]
fn fat32_uses_a_short_tail_before_and_after_rollover_and_reports_the_pass_total() {
    for (start, space) in [(0, 4096), (FAT32_LIMIT, 4096), (FAT32_LIMIT, CHUNK + 4096)] {
        let mut reports = Vec::new();
        let done = fill_pass_with(None, None, |remaining, offset| {
            // skip generating the first four gib of data.
            if offset < start {
                return Ok(Some(Fill {
                    file: volume(0),
                    written: start,
                    file_too_large: true,
                }));
            }
            assert_eq!(offset, start);
            write_file(
                volume(space),
                remaining,
                Some(FAT32_LIMIT),
                offset,
                |bytes| reports.push(bytes),
                |writer| {
                    assert_eq!(writer.left, 0);
                    Ok(())
                },
            )
            .map(Some)
        })
        .unwrap();
        assert_eq!(done.written, start + space as u64);
        assert!(!done.exceeded);
        if space > CHUNK {
            assert_eq!(reports, [4 * GIB]);
        } else {
            assert!(reports.is_empty());
        }
    }
}

#[test]
fn fat32_tail_never_crosses_the_pass_bound_by_more_than_one_byte() {
    let done = fill_pass_with(None, Some(99), |remaining, offset| {
        write_file(
            volume(200),
            remaining,
            Some(FAT32_LIMIT),
            offset,
            |_| unreachable!(),
            |_| Ok(()),
        )
        .map(Some)
    })
    .unwrap();
    assert_eq!(done.written, 100);
    assert!(done.exceeded);
}
