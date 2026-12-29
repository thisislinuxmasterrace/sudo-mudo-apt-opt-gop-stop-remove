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
    add_volume_snapshots(volume.snapshot_path(path), known);
}

/// the volume's snapshot count, read with the volume details that every erase run turns on. an
/// answer of none adds nothing; no answer, whether the probe failed, timed out or printed too much,
/// is a check that could not run.
#[cfg(any(target_os = "macos", windows))]
fn add_volume_snapshots(path: &Path, known: &mut KnownCopies) {
    if !crate::storage::facts::volume_details() {
        return;
    }
    #[cfg(target_os = "macos")]
    let (tool, unanswered) = ("tmutil", CouldNotCheck::LocalSnapshots);
    #[cfg(windows)]
    let (tool, unanswered) = ("vss", CouldNotCheck::ShadowCopies);
    match crate::storage::facts::volume_at(path).snapshot_count() {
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
fn add_volume_snapshots(path: &Path, known: &mut KnownCopies) {
    use crate::snapshots::tools::Tool;

    if !crate::storage::facts::volume_details() {
        return;
    }
    let Some(tool) = crate::storage::filesystem_name(path)
        .as_deref()
        .and_then(Tool::of)
    else {
        return;
    };
    add_tool_snapshots(
        tool,
        &crate::storage::facts::tool_snapshots(path, tool),
        known,
    );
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
