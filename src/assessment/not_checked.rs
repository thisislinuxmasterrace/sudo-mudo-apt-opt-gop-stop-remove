//! what a run did not check for a target, as json codes and as the items of the `not checked:` line.
//! the line is printed in every mode; it holds two to four items, in priority order, and ends with
//! `and N more` when there are others. the full list of what is never checked lives in the docs
//! and in the depth view.

use super::target::Os;
use super::verdict::TargetVerdict;
use crate::ui::count;

/// a check that could not run or gave no answer. these come first in the line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CouldNotCheck {
    #[cfg_attr(
        not(any(target_os = "macos", test)),
        allow(dead_code, reason = "counted on macos only")
    )]
    LocalSnapshots,
    #[cfg_attr(
        not(any(windows, test)),
        allow(dead_code, reason = "counted on windows only")
    )]
    ShadowCopies,
    #[cfg_attr(
        not(any(target_os = "linux", test)),
        allow(dead_code, reason = "counted on linux only")
    )]
    BtrfsSnapshots,
    #[cfg_attr(
        not(any(target_os = "linux", test)),
        allow(dead_code, reason = "counted on linux only")
    )]
    ZfsSnapshots,
    /// the walk counted a target whose metadata the copies pass could no longer read.
    TargetMetadata,
    /// windows could not establish that the target was safe to probe by path.
    PathCopies,
    /// git did not answer in time, or its answer was over the limits.
    Git,
    /// more nested work trees kept their history than the pass can query.
    GitRepositoryLimit,
    /// a work tree is there, but git is missing, failed or may not read its repository as the
    /// invoking user (one owned by someone else, such as root's `/etc/.git`).
    GitUnavailable,
    /// a shallow clone has no full history to look in.
    GitHistoryShallow,
    /// windows could not guarantee that cloud placeholder attributes are visible.
    #[cfg_attr(not(any(windows, test)), allow(dead_code, reason = "windows only"))]
    Cloud,
    /// the blocks of some files could not be read for sharing (linux, xfs and ocfs2).
    #[cfg_attr(
        not(any(target_os = "linux", test)),
        allow(dead_code, reason = "read on linux only")
    )]
    SharedBlocks,
    /// the desktop check could not read or confirm all the relevant metadata.
    Trash,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code, reason = "linux only"))]
    Thumbnail,
}

impl CouldNotCheck {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::LocalSnapshots => "local_snapshots",
            Self::ShadowCopies => "shadow_copies",
            Self::BtrfsSnapshots => "btrfs_snapshots",
            Self::ZfsSnapshots => "zfs_snapshots",
            Self::TargetMetadata => "target_metadata",
            Self::PathCopies => "path_copies",
            Self::Git => "git",
            Self::GitRepositoryLimit => "git_repository_limit",
            Self::GitUnavailable => "git_unavailable",
            Self::GitHistoryShallow => "git_history_shallow",
            Self::Cloud => "cloud",
            Self::SharedBlocks => "shared_blocks",
            Self::Trash => "trash",
            Self::Thumbnail => "thumbnail",
        }
    }

    pub(crate) fn text(self) -> &'static str {
        match self {
            Self::LocalSnapshots => "local snapshots (could not count)",
            Self::ShadowCopies => "shadow copies (could not count)",
            Self::BtrfsSnapshots => "btrfs snapshots (could not count)",
            Self::ZfsSnapshots => "zfs snapshots (could not count)",
            Self::TargetMetadata => "target metadata (could not read)",
            Self::PathCopies => "git, editor backups and sync folders (path could not be checked)",
            Self::Git => "git (timed out)",
            Self::GitRepositoryLimit => "git (nested repository limit reached)",
            Self::GitUnavailable => "git (no answer)",
            Self::GitHistoryShallow => "git history (shallow clone)",
            Self::Cloud => "cloud placeholders (windows may hide their attributes)",
            Self::SharedBlocks => "shared blocks (could not read)",
            Self::Trash => "trash (incomplete search)",
            Self::Thumbnail => "thumbnails (incomplete search)",
        }
    }
}

/// a place the run never looks at for this target. variants are declared in priority order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NotChecked {
    /// entries matched by `--exclude`; their contents are not walked.
    ExcludedEntries(u64),
    UnreadableEntries(u64),
    /// mount points and other filesystems inside a tree, which the erase skips.
    OtherFilesystems(u64),
    /// a git repository was found: clones and forks elsewhere keep their own history.
    GitClonesAndForks,
    /// a sync folder was found. other devices may keep copies or receive the deletion.
    SyncOtherDevices,
    /// the overwrite may reach the current blocks, so the older versions in free space are what
    /// is left.
    EarlierVersionsInFreeSpace,
    /// free-space erase: blocks that open files still hold are not free.
    BlocksHeldByOpenFiles,
    BackupTools,
    Swap,
    Trash,
    RecycleBin,
}

impl NotChecked {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::ExcludedEntries(_) => "excluded_entries",
            Self::UnreadableEntries(_) => "unreadable_entries",
            Self::OtherFilesystems(_) => "other_filesystems",
            Self::GitClonesAndForks => "git_clones_and_forks",
            Self::SyncOtherDevices => "sync_other_devices",
            Self::EarlierVersionsInFreeSpace => "earlier_versions_in_free_space",
            Self::BlocksHeldByOpenFiles => "blocks_held_by_open_files",
            Self::BackupTools => "backup_tools",
            Self::Swap => "swap",
            Self::Trash => "trash",
            Self::RecycleBin => "recycle_bin",
        }
    }

    pub(crate) fn text(self) -> String {
        match self {
            Self::ExcludedEntries(n) => {
                format!("what --exclude keeps ({})", count(n, "entry", "entries"))
            }
            Self::UnreadableEntries(n) => count(n, "unreadable entry", "unreadable entries"),
            Self::OtherFilesystems(1) => "1 entry on another filesystem".to_owned(),
            Self::OtherFilesystems(n) => format!("{n} entries on other filesystems"),
            Self::GitClonesAndForks => "other clones and forks".to_owned(),
            Self::SyncOtherDevices => "other devices on this account".to_owned(),
            Self::EarlierVersionsInFreeSpace => "earlier versions in free space".to_owned(),
            Self::BlocksHeldByOpenFiles => "blocks held by open files".to_owned(),
            Self::BackupTools => "backup tools".to_owned(),
            Self::Swap => "swap".to_owned(),
            Self::Trash => "the trash".to_owned(),
            Self::RecycleBin => "the recycle bin".to_owned(),
        }
    }

    /// 2: entries the walk left out; 3: what a finding or the verdict implies; 4: always.
    /// could-not-check items have priority 1.
    pub(crate) fn priority(self) -> u8 {
        match self {
            Self::ExcludedEntries(_) | Self::UnreadableEntries(_) | Self::OtherFilesystems(_) => 2,
            Self::GitClonesAndForks
            | Self::SyncOtherDevices
            | Self::EarlierVersionsInFreeSpace
            | Self::BlocksHeldByOpenFiles => 3,
            Self::BackupTools | Self::Swap | Self::Trash | Self::RecycleBin => 4,
        }
    }
}

/// the entries a walk left out of one target.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Coverage {
    pub(crate) excluded: u64,
    pub(crate) unreadable: u64,
    pub(crate) other_filesystems: u64,
}

impl Coverage {
    pub(crate) fn of(summary: &crate::preview::Summary) -> Self {
        Self {
            excluded: summary.excluded,
            unreadable: summary.unreadable,
            other_filesystems: summary.skipped,
        }
    }
}

/// the copies of known kinds that were found for a target, as far as the list depends on them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Found {
    pub(crate) git: bool,
    pub(crate) sync: bool,
}

/// the not-checked items of a file or tree erase, in priority order.
pub(crate) fn for_erase(
    verdict: &TargetVerdict,
    coverage: Coverage,
    found: Found,
    os: Os,
) -> Vec<NotChecked> {
    let mut items = left_out(coverage);
    if found.git {
        items.push(NotChecked::GitClonesAndForks);
    }
    if found.sync {
        items.push(NotChecked::SyncOtherDevices);
    }
    if verdict.leaves_earlier_versions() {
        items.push(NotChecked::EarlierVersionsInFreeSpace);
    }
    items.extend(always(os));
    items
}

/// the not-checked items of a free-space erase.
pub(crate) fn for_free_space(os: Os) -> Vec<NotChecked> {
    let mut items = vec![NotChecked::BlocksHeldByOpenFiles];
    items.extend(always(os));
    items
}

fn left_out(coverage: Coverage) -> Vec<NotChecked> {
    [
        (
            coverage.excluded,
            NotChecked::ExcludedEntries as fn(u64) -> NotChecked,
        ),
        (coverage.unreadable, NotChecked::UnreadableEntries),
        (coverage.other_filesystems, NotChecked::OtherFilesystems),
    ]
    .into_iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, item)| item(n))
    .collect()
}

fn always(os: Os) -> [NotChecked; 2] {
    [
        NotChecked::BackupTools,
        match os {
            Os::Linux => NotChecked::Swap,
            Os::Macos => NotChecked::Trash,
            Os::Windows => NotChecked::RecycleBin,
        },
    ]
}

/// the items of several targets as one list for the whole run, in priority order: each place once,
/// with the counts of left-out entries added up.
pub(crate) fn merged<'a>(lists: impl IntoIterator<Item = &'a [NotChecked]>) -> Vec<NotChecked> {
    let mut all: Vec<NotChecked> = Vec::new();
    for item in lists.into_iter().flatten() {
        match all.iter_mut().find(|seen| seen.code() == item.code()) {
            Some(seen) => *seen = seen.plus(*item),
            None => all.push(*item),
        }
    }
    // stable: places of one priority keep the order they were first met in.
    all.sort_by_key(|item| item.priority());
    all
}

/// the could-not-check items of several targets, each once, in the order they were first met.
pub(crate) fn merged_could_not<'a>(
    lists: impl IntoIterator<Item = &'a [CouldNotCheck]>,
) -> Vec<CouldNotCheck> {
    let mut all = Vec::new();
    for item in lists.into_iter().flatten() {
        if !all.contains(item) {
            all.push(*item);
        }
    }
    all
}

impl NotChecked {
    /// the same place counted for two targets.
    fn plus(self, other: Self) -> Self {
        match (self, other) {
            (Self::ExcludedEntries(a), Self::ExcludedEntries(b)) => {
                Self::ExcludedEntries(a.saturating_add(b))
            }
            (Self::UnreadableEntries(a), Self::UnreadableEntries(b)) => {
                Self::UnreadableEntries(a.saturating_add(b))
            }
            (Self::OtherFilesystems(a), Self::OtherFilesystems(b)) => {
                Self::OtherFilesystems(a.saturating_add(b))
            }
            (same, _) => same,
        }
    }
}

/// how many items the line shows before `and N more`.
const SHOWN: usize = 4;

/// `not checked: <items>[, and N more]`: the could-not-check items first, then the others.
pub(crate) fn line(could_not_check: &[CouldNotCheck], items: &[NotChecked]) -> String {
    let all: Vec<String> = could_not_check
        .iter()
        .map(|item| item.text().to_owned())
        .chain(items.iter().map(|item| item.text()))
        .collect();
    let mut text = format!("not checked: {}", all[..all.len().min(SHOWN)].join(", "));
    if all.len() > SHOWN {
        text.push_str(&format!(", and {} more", all.len() - SHOWN));
    }
    text
}

#[cfg(test)]
mod tests;
