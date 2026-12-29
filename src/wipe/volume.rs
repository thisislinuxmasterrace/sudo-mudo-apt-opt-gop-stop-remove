//! checks on the opened volume, also used before the question and on a dry run.

use std::io;

pub(super) fn is_out_of_space(err: &io::Error) -> bool {
    let Some(code) = err.raw_os_error() else {
        return err.kind() == io::ErrorKind::StorageFull;
    };
    #[cfg(unix)]
    {
        code == libc::ENOSPC
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{ERROR_DISK_FULL, ERROR_HANDLE_DISK_FULL};

        matches!(code as u32, ERROR_DISK_FULL | ERROR_HANDLE_DISK_FULL)
    }
}

pub(super) fn check_writable(dir: &std::fs::File) -> io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        use nix::sys::statvfs::{FsFlags, fstatvfs};

        writable(fstatvfs(dir)?.flags().contains(FsFlags::ST_RDONLY))
    }
    #[cfg(windows)]
    {
        writable(super::windows::read_only(dir)?)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = dir;
        Err(io::Error::other(
            "cannot check whether the volume is read-only",
        ))
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", windows, test))]
fn writable(read_only: bool) -> io::Result<()> {
    if read_only {
        Err(io::Error::other("the filesystem is read-only"))
    } else {
        Ok(())
    }
}

// windows reports a total and free count for the caller, plus a separate volume-wide free count.
// the preview and the bound use the same caller's view, including any quota.
#[cfg(any(windows, test))]
pub(super) struct Space {
    pub total: u64,
    pub free: Option<u64>,
    limited: bool,
}

#[cfg(any(windows, test))]
impl Space {
    pub(super) fn from_units(total: i64, caller: i64, actual: i64, unit: u64) -> Option<Self> {
        if unit == 0 {
            return None;
        }
        // inconsistent free counts cannot invalidate an otherwise usable size bound.
        let free = u64::try_from(caller)
            .ok()
            .filter(|_| caller <= total && caller <= actual)
            .and_then(|units| units.checked_mul(unit));
        Some(Self {
            total: u64::try_from(total).ok()?.checked_mul(unit)?,
            free,
            limited: caller < actual,
        })
    }

    // a disk-full error can mean only this account ran out of space.
    pub(super) fn check_quota(&self) -> io::Result<()> {
        if self.free.is_none() {
            Err(io::Error::other(
                "the volume reported inconsistent free space",
            ))
        } else if self.limited {
            Err(io::Error::other(
                "this account cannot use all free space. check the disk quota",
            ))
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_only_volume_cannot_be_filled() {
        assert!(writable(false).is_ok());
        assert!(
            writable(true)
                .unwrap_err()
                .to_string()
                .contains("read-only")
        );
    }

    #[test]
    fn windows_space_compares_the_callers_quota_with_the_whole_volume() {
        let full = Space::from_units(100, 60, 60, 512).unwrap();
        assert_eq!((full.total, full.free), (51200, Some(30720)));
        assert!(full.check_quota().is_ok());
        let limited = Space::from_units(20, 7, 60, 512).unwrap();
        assert_eq!((limited.total, limited.free), (10240, Some(3584)));
        assert!(limited.check_quota().is_err());
        let empty = |actual| Space::from_units(20, 0, actual, 512).unwrap();
        assert!(empty(0).check_quota().is_ok());
        assert!(empty(53).check_quota().is_err());
    }

    #[test]
    fn windows_space_keeps_the_bound_when_only_the_free_count_is_bad() {
        for (caller, actual) in [(-1, 5), (11, 12), (7, 6)] {
            let space = Space::from_units(10, caller, actual, 512).unwrap();
            assert_eq!(space.total, 5120);
            assert_eq!(space.free, None);
            assert!(space.check_quota().is_err());
        }
        assert!(Space::from_units(10, 4, 5, 0).is_none());
        assert!(Space::from_units(i64::MAX, 1, 1, 512).is_none());
    }

    #[test]
    fn a_quota_failure_is_distinct_from_a_full_volume() {
        #[cfg(unix)]
        let (full, quota) = (libc::ENOSPC, libc::EDQUOT);
        #[cfg(windows)]
        let (full, quota) = {
            use windows_sys::Win32::Foundation::{ERROR_DISK_FULL, ERROR_DISK_QUOTA_EXCEEDED};

            (ERROR_DISK_FULL as i32, ERROR_DISK_QUOTA_EXCEEDED as i32)
        };
        assert!(is_out_of_space(&io::Error::from_raw_os_error(full)));
        assert!(!is_out_of_space(&io::Error::from_raw_os_error(quota)));
    }
}
