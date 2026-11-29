//! the size and the free space of the volume that holds a path.

/// size of the filesystem behind an open directory. the descriptor cannot be redirected by a
/// swapped path.
#[cfg(unix)]
pub fn total_bytes_of_open(dir: &std::fs::File) -> Option<u64> {
    sizes(&nix::sys::statvfs::fstatvfs(dir).ok()?).map(|(total, _)| total)
}

/// free bytes of the filesystem behind an open directory, including the blocks reserved for root.
#[cfg(unix)]
pub fn free_bytes_of_open(dir: &std::fs::File) -> Option<u64> {
    sizes(&nix::sys::statvfs::fstatvfs(dir).ok()?).map(|(_, free)| free)
}

/// free space and the part unavailable to unprivileged callers, from the same stat.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) fn free_and_reserved_bytes_of_open(dir: &std::fs::File) -> (Option<u64>, Option<u64>) {
    let Ok(stat) = nix::sys::statvfs::fstatvfs(dir) else {
        return (None, None);
    };
    #[allow(clippy::useless_conversion)]
    space_from_blocks(
        u64::from(stat.blocks_free()),
        u64::from(stat.blocks_available()),
        u64::from(stat.fragment_size()),
    )
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn space_from_blocks(free: u64, available: u64, fragment: u64) -> (Option<u64>, Option<u64>) {
    (
        free.checked_mul(fragment),
        free.checked_sub(available)
            .and_then(|reserved| reserved.checked_mul(fragment)),
    )
}

#[cfg(unix)]
fn sizes(stat: &nix::sys::statvfs::Statvfs) -> Option<(u64, u64)> {
    // block counts are u32 on some unixes and u64 on others, so one of these is a no-op.
    #[allow(clippy::useless_conversion)]
    let (blocks, free, fragment) = (
        u64::from(stat.blocks()),
        u64::from(stat.blocks_free()),
        u64::from(stat.fragment_size()),
    );
    Some((blocks.checked_mul(fragment)?, free.checked_mul(fragment)?))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn reports_size_and_space_for_a_temp_directory() {
        let dir = tempfile::tempdir().unwrap();
        let file = std::fs::File::open(dir.path()).unwrap();

        let total = total_bytes_of_open(&file).unwrap();
        assert!(total > 0);
        assert!(free_bytes_of_open(&file).is_some_and(|free| free <= total));
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn reserved_space_uses_reported_counts_and_checks_arithmetic() {
        assert_eq!(space_from_blocks(8, 5, 512), (Some(4096), Some(1536)));
        assert_eq!(space_from_blocks(8, 8, 512), (Some(4096), Some(0)));
        assert_eq!(space_from_blocks(5, 8, 512), (Some(2560), None));
        assert_eq!(space_from_blocks(u64::MAX, 0, 2), (None, None));
    }
}
