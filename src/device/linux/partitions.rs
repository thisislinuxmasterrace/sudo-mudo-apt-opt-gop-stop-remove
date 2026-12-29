//! partition ranges in the disk's address space. the kernel reports both start and size in
//! 512-byte sectors, including on disks with larger logical blocks.

use std::fs;
use std::ops::Range;
use std::path::Path;

use super::SECTOR;
use super::sysfs::{read_sectors, read_u64};
use crate::ui::shown;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Partition {
    pub(super) name: String,
    pub(super) bytes: Range<u64>,
}

impl Partition {
    pub(super) fn size(&self) -> u64 {
        self.bytes.end - self.bytes.start
    }
}

fn range(sys: &Path, disk_size: u64) -> Result<Range<u64>, String> {
    let start = read_u64(&sys.join("start"))?;
    let size = read_sectors(sys)?;
    checked_range(start, size, disk_size).map_err(|why| format!("{}: {why}", shown(sys)))
}

fn checked_range(start: u64, size: u64, disk_size: u64) -> Result<Range<u64>, &'static str> {
    if size == 0 {
        return Err("partition size is zero");
    }
    let start = start
        .checked_mul(SECTOR)
        .ok_or("partition start is too large")?;
    let end = start
        .checked_add(size)
        .ok_or("partition end is too large")?;
    if end > disk_size {
        return Err("partition extends past the end of the disk");
    }
    Ok(start..end)
}

fn intersects(left: &Range<u64>, right: &Range<u64>) -> bool {
    left.start < right.end && right.start < left.end
}

/// a log member or another target can name a different partition of the same disk.
pub(super) fn overlap(disk: &Path, left: &Path, right: &Path) -> Result<bool, String> {
    let size = read_sectors(disk)?;
    Ok(intersects(&range(left, size)?, &range(right, size)?))
}

/// keep all the ranges even for a single partition so a changed sibling is visible on recheck.
pub(super) fn layout(disk: &Path, disk_size: u64) -> Result<Vec<Partition>, String> {
    let unreadable = |err| format!("could not read {}: {err}", shown(disk));
    let mut partitions = Vec::new();
    for entry in fs::read_dir(disk).map_err(unreadable)? {
        let entry = entry.map_err(unreadable)?;
        if !entry.file_type().map_err(unreadable)?.is_dir() {
            continue;
        }
        let sys = entry.path();
        if !sys.join("partition").try_exists().map_err(unreadable)? {
            continue;
        }
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| format!("invalid partition name at {}", shown(&sys)))?;
        partitions.push(Partition {
            name,
            bytes: range(&sys, disk_size)?,
        });
    }
    validate(&mut partitions)?;
    partitions.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(partitions)
}

fn validate(partitions: &mut [Partition]) -> Result<(), String> {
    partitions.sort_by_key(|part| part.bytes.start);
    // a containing range could be an extended partition. the range alone cannot establish
    // that it is only a container, so it gets the same refusal as any other overlap.
    for pair in partitions.windows(2) {
        if intersects(&pair[0].bytes, &pair[1].bytes) {
            return Err(format!(
                "partition /dev/{} overlaps /dev/{}",
                crate::ui::shown_str(&pair[0].name),
                crate::ui::shown_str(&pair[1].name)
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn partition(name: &str, bytes: Range<u64>) -> Partition {
        Partition {
            name: name.to_owned(),
            bytes,
        }
    }

    #[test]
    fn touching_boundaries_and_gaps_are_safe_in_any_order() {
        let mut layout = [
            partition("sdb3", 4096..8192),
            partition("sdb1", 512..1024),
            partition("sdb2", 1024..2048),
        ];
        assert!(validate(&mut layout).is_ok());
        assert_eq!(checked_range(2, 1024, 2048), Ok(1024..2048));
    }

    #[test]
    fn overlap_including_a_possible_extended_container_is_unsafe() {
        for bytes in [512..1536, 1024..2048, 1536..2560, 512..4096, 1024..1536] {
            let mut layout = [partition("sdb1", 1024..2048), partition("sdb2", bytes)];
            let error = validate(&mut layout).unwrap_err();
            assert!(error.contains("sdb1") && error.contains("sdb2"));
        }
    }

    #[test]
    fn zero_size_overflow_and_out_of_bounds_ranges_are_unsafe() {
        assert!(checked_range(0, 0, 4096).is_err());
        assert!(checked_range(u64::MAX, SECTOR, u64::MAX).is_err());
        assert!(checked_range(u64::MAX / SECTOR, SECTOR, u64::MAX).is_err());
        assert!(checked_range(8, SECTOR, 4096).is_err());
    }

    #[test]
    fn missing_start_or_size_does_not_hide_a_sibling() {
        for missing in ["start", "size"] {
            let disk = tempfile::tempdir().unwrap();
            let part = disk.path().join("sdb2");
            fs::create_dir(&part).unwrap();
            for name in ["partition", "start", "size"] {
                if name != missing {
                    fs::write(part.join(name), "1\n").unwrap();
                }
            }
            let error = layout(disk.path(), 4096).unwrap_err();
            assert!(error.contains(&format!("sdb2/{missing}")), "{error}");
        }
    }
}
