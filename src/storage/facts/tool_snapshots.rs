//! the btrfs and zfs snapshot counts of a run, one probe per filesystem device: each btrfs
//! subvolume and each zfs dataset has a device number of its own, so targets that share one share
//! its count.

use std::path::{Path, PathBuf};

use super::cache::Cache;
use crate::advisory::Failure;
use crate::snapshots::target::{self, Identity, Target};
use crate::snapshots::tools::{self, Probe, Tool};

static CACHE: Cache<(Tool, u64), (), Probe> = Cache::new();

/// the count for `path`, from the run's probe of its device or a new one.
pub(super) fn at(path: &Path, tool: Tool) -> Probe {
    let target = Target::open(path).ok_or(Failure::Unavailable)?;
    if target.tool() != Some(tool)
        || target::selected(path).is_some_and(|original| original != (target.id, tool))
    {
        return Err(Failure::Unavailable);
    }
    let result = CACHE
        .get_or_probe(
            (tool, target.id.dev),
            true,
            || (),
            || checked(path, &target, |target| tools::probe(tool, path, target)),
        )
        .1
        .unwrap_or(Err(Failure::Unavailable));
    // a cache hit can involve a wait for another target's job.
    if target.still_at(path) {
        result
    } else {
        Err(Failure::Unavailable)
    }
}

fn checked(path: &Path, target: &Target, probe: impl FnOnce(&Target) -> Probe) -> Probe {
    let count = probe(target)?;
    if target.still_at(path) {
        Ok(count)
    } else {
        Err(Failure::Unavailable)
    }
}

/// keep only the identity in the queue, not one open descriptor per pending job.
fn queued(path: &Path, selected: Identity, tool: Tool) -> Probe {
    let target = Target::open(path).ok_or(Failure::Unavailable)?;
    if target.id != selected || target.tool() != Some(tool) {
        return Err(Failure::Unavailable);
    }
    checked(path, &target, |target| tools::probe(tool, path, target))
}

/// one job per btrfs subvolume or zfs dataset under `paths`. a link is erased as a link and a
/// special file is refused, so neither is probed.
pub(super) fn jobs(paths: &[PathBuf]) -> Vec<super::Job> {
    let mut jobs: Vec<super::Job> = Vec::new();
    for path in paths {
        let Some(target) = Target::open(path) else {
            continue;
        };
        let Some(tool) = target.tool() else {
            continue;
        };
        target.remember(path, tool);
        let selected = target.id;
        if let Some(claim) = CACHE.claim_details((tool, selected.dev)) {
            let path = path.clone();
            jobs.push(Box::new(move || claim.fill(queued(&path, selected, tool))));
        }
    }
    jobs
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::snapshots::tools::Count;

    #[test]
    fn a_replacement_during_a_probe_cannot_supply_a_cached_count() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("live");
        std::fs::write(&path, "original").unwrap();
        let target = Target::open(&path).unwrap();
        assert_eq!(
            checked(&path, &target, |_| Ok(Count::Btrfs(0))),
            Ok(Count::Btrfs(0))
        );
        let moved = dir.path().join("old");
        let answer = checked(&path, &target, |_| {
            std::fs::rename(&path, &moved).unwrap();
            std::fs::write(&path, "replacement").unwrap();
            Ok(Count::Btrfs(4))
        });
        assert_eq!(answer, Err(Failure::Unavailable));
        assert_eq!(
            queued(&path, target.id, Tool::Btrfs),
            Err(Failure::Unavailable)
        );
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&moved, &link).unwrap();
        assert!(!target.still_at(&link));
        assert!(target.still_at(&moved));
    }

    #[test]
    fn filesystems_without_a_snapshot_tool_start_no_job() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        std::fs::write(&file, b"x").unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        let name = crate::storage::filesystem_name(dir.path());
        if name.as_deref().and_then(Tool::of).is_some() {
            // the test directory is on btrfs or zfs: the two targets share one subvolume or dataset,
            // which another test of this process may have probed already.
            assert!(jobs(&[file, dir.path().to_path_buf(), link]).len() <= 1);
            return;
        }
        assert!(jobs(&[file, dir.path().to_path_buf(), link]).is_empty());
    }
}
