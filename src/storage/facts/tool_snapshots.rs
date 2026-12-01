//! the btrfs and zfs snapshot counts of a run, one probe per filesystem device: each btrfs
//! subvolume and each zfs dataset has a device number of its own, so targets that share one share
//! its count.

use std::os::unix::fs::MetadataExt;
use std::path::Path;
#[cfg(target_os = "linux")]
use std::path::PathBuf;

use super::cache::Cache;
use crate::advisory::Failure;
use crate::snapshots::tools::{self, Probe, Tool};

static CACHE: Cache<u64, (), Probe> = Cache::new();

/// the count for `path`, from the run's probe of its device or a new one.
pub(super) fn at(path: &Path, tool: Tool) -> Probe {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return Err(Failure::Unavailable);
    };
    CACHE
        .get_or_probe(meta.dev(), true, || (), || tools::probe(tool, path))
        .1
        .unwrap_or(Err(Failure::Unavailable))
}

/// one job per btrfs subvolume or zfs dataset under `paths`. a link is erased as a link and a
/// special file is refused, so neither is probed.
#[cfg(target_os = "linux")]
pub(super) fn jobs(paths: &[PathBuf]) -> Vec<super::Job> {
    let mut jobs: Vec<super::Job> = Vec::new();
    for path in paths {
        let Ok(meta) = std::fs::symlink_metadata(path) else {
            continue;
        };
        if !meta.is_file() && !meta.is_dir() {
            continue;
        }
        let Some(tool) = crate::storage::filesystem_name(path)
            .as_deref()
            .and_then(Tool::of)
        else {
            continue;
        };
        if let Some(claim) = CACHE.claim_details(meta.dev()) {
            let path = path.clone();
            jobs.push(Box::new(move || claim.fill(tools::probe(tool, &path))));
        }
    }
    jobs
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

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
