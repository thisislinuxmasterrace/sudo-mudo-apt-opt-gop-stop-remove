//! snapshot counts come from the filesystem holding the data.
use super::{CouldNotCheck, KnownCopies, KnownCopy, Path, SnapshotScope, TargetFacts};

/// the snapshots of the volume, subvolume or dataset that holds `dir`, for the free-space card:
/// the blocks they hold are not free space. the volume probes must have been joined.
pub(crate) fn volume_snapshots(dir: &Path, facts: &TargetFacts) -> KnownCopies {
    let mut known = KnownCopies::default();
    add(dir, facts, &mut known);
    known
}

pub(super) fn add(path: &Path, facts: &TargetFacts, known: &mut KnownCopies) {
    let volume = &facts.volume;
    // a file below the ecryptfs root can belong to a nested btrfs subvolume. encrypted names
    // rule out reconstructing its lower path. the parent's snapshots would be the wrong answer.
    #[cfg(target_os = "linux")]
    if volume.lower.is_some()
        && volume.filesystem.as_deref() == Some("btrfs")
        && !volume.mount.as_ref().is_some_and(|point| {
            facts.kind == super::TargetKind::Dir
                && std::fs::canonicalize(path).is_ok_and(|dir| dir == *point)
        })
    {
        known.could_not(CouldNotCheck::BtrfsSnapshots);
        return;
    }
    let path = volume.snapshot_path(path);
    #[cfg(target_os = "linux")]
    if crate::storage::facts::volume_details() {
        add_linux_snapshots(path, facts, known);
    }
    #[cfg(target_os = "macos")]
    if crate::storage::facts::volume_details() {
        add_local_snapshots(
            volume.filesystem.as_deref(),
            || {
                let observed = crate::storage::facts::volume_at(path);
                if observed.mount()? != volume.mount.as_deref()? {
                    return None;
                }
                observed.snapshot_count()
            },
            known,
        );
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    add_volume_snapshots(path, known);
}

#[cfg(windows)]
fn add_volume_snapshots(path: &Path, known: &mut KnownCopies) {
    if !crate::storage::facts::volume_details() {
        return;
    }
    let (tool, unanswered) = ("vss", CouldNotCheck::ShadowCopies);
    let count = crate::storage::facts::volume_at(path).snapshot_count();
    add_volume_count(tool, unanswered, count, known);
}

/// a known non-apfs filesystem has no applicable local snapshot probe. an unreadable
/// filesystem cannot establish that exemption.
#[cfg(any(target_os = "macos", test))]
fn add_local_snapshots(
    filesystem: Option<&str>,
    probe: impl FnOnce() -> Option<usize>,
    known: &mut KnownCopies,
) {
    let count = match filesystem {
        Some("apfs") => probe(),
        Some("") | None => None,
        Some(_) => return,
    };
    add_volume_count("tmutil", CouldNotCheck::LocalSnapshots, count, known);
}

#[cfg(any(target_os = "macos", windows, test))]
fn add_volume_count(
    tool: &'static str,
    unanswered: CouldNotCheck,
    count: Option<usize>,
    known: &mut KnownCopies,
) {
    match count {
        Some(0) => {}
        Some(count) => known.copies.push(KnownCopy::Snapshots {
            tool,
            scope: SnapshotScope::Volume,
            count,
        }),
        None => known.could_not(unanswered),
    }
}

/// the btrfs or zfs snapshot count of the target's subvolume or dataset, from the run's probe.
#[cfg(target_os = "linux")]
fn add_linux_snapshots(path: &Path, facts: &TargetFacts, known: &mut KnownCopies) {
    use crate::advisory::Failure;
    use crate::snapshots::target;
    use crate::snapshots::tools::Tool;

    let observed = facts.volume.filesystem.as_deref().and_then(Tool::of);
    let selected = target::selected(path);
    let Some(tool) = selected.map(|(_, tool)| tool).or(observed) else {
        return;
    };
    // an ecryptfs target keeps its upper mount id even when the probe uses the lower path.
    let changed_mount = facts.volume.lower.is_none()
        && selected.is_some_and(|(id, _)| Some(id.mount) != facts.volume.mount_id);
    let probe = if observed != Some(tool) || changed_mount {
        Err(Failure::Unavailable)
    } else {
        crate::storage::facts::tool_snapshots(path, tool)
    };
    add_tool_snapshots(tool, &probe, known);
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn add_volume_snapshots(_path: &Path, _known: &mut KnownCopies) {}

/// a count of none adds nothing. a probe without a count, because the tool is missing, failed,
/// timed out or printed more than its cap, is a check that could not run.
#[cfg(target_os = "linux")]
pub(super) fn add_tool_snapshots(
    tool: crate::snapshots::tools::Tool,
    probe: &crate::snapshots::tools::Probe,
    known: &mut KnownCopies,
) {
    use crate::snapshots::tools::{Count, Tool};

    match probe {
        Ok(count) if count.count() == 0 => {}
        Ok(count) => known.copies.push(KnownCopy::Snapshots {
            tool: count.tool(),
            scope: match count {
                Count::Btrfs(_) => SnapshotScope::Subvolume,
                Count::Zfs { .. } => SnapshotScope::Dataset,
            },
            count: count.count(),
        }),
        Err(_) => known.could_not(match tool {
            Tool::Btrfs => CouldNotCheck::BtrfsSnapshots,
            Tool::Zfs => CouldNotCheck::ZfsSnapshots,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_non_apfs_volume_skips_the_probe_but_a_failed_apfs_count_is_a_gap() {
        let mut known = KnownCopies::default();
        add_local_snapshots(Some("exfat"), || panic!("not applicable"), &mut known);
        assert_eq!(known, KnownCopies::default());
        add_local_snapshots(Some("apfs"), || Some(0), &mut known);
        assert_eq!(known, KnownCopies::default());
        for fs in [Some("apfs"), None, Some("")] {
            let mut failed = KnownCopies::default();
            add_local_snapshots(fs, || None, &mut failed);
            assert_eq!(failed.could_not_check, [CouldNotCheck::LocalSnapshots]);
            assert!(failed.copies.is_empty());
        }
        add_local_snapshots(Some("apfs"), || Some(2), &mut known);
        assert_eq!(
            known.copies,
            [KnownCopy::Snapshots {
                tool: "tmutil",
                scope: SnapshotScope::Volume,
                count: 2,
            }]
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn losing_the_original_filesystem_cannot_hide_a_snapshot_gap() {
        use crate::assessment::target;
        use crate::snapshots::target::Target;
        use crate::snapshots::tools::Tool;

        let dir = tempfile::tempdir().unwrap();
        for (fs, tool, gap) in [
            ("btrfs", Tool::Btrfs, CouldNotCheck::BtrfsSnapshots),
            ("zfs", Tool::Zfs, CouldNotCheck::ZfsSnapshots),
        ] {
            let path = dir.path().join(fs);
            std::fs::write(&path, "original").unwrap();
            let mut facts = target::observe(&path);
            facts.volume.filesystem = Some(fs.to_owned());
            let selected = Target::open(&path).unwrap();
            std::fs::rename(&path, path.with_extension("old")).unwrap();
            let mut missing = KnownCopies::default();
            add_linux_snapshots(&path, &facts, &mut missing);
            assert_eq!(missing.could_not_check, [gap]);
            selected.remember(&path, tool);
            for name in [None, Some("ext4")] {
                facts.volume.filesystem = name.map(str::to_owned);
                let mut changed = KnownCopies::default();
                add_linux_snapshots(&path, &facts, &mut changed);
                assert_eq!(changed.could_not_check, [gap]);
                assert!(changed.copies.is_empty());
            }
        }
    }
}
