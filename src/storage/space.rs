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
}
