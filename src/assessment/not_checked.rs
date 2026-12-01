//! what a run did not check for a target, as json codes and as the items of the `not checked:` line.
//! the line is printed in every mode; it holds two to four items, in priority order, and ends with
//! `and N more` when there are others. the full list of what is never checked lives in the docs
//! and in the depth view.

use super::target::Os;
use super::verdict::TargetVerdict;
use crate::ui::count;

/// a check that ran and gave no answer. these come first in the line: the run meant to look there.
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
    /// git did not answer in time, or its answer was over the limits.
    Git,
    /// a work tree is there, but git is missing, failed or may not read its repository as the
    /// invoking user (one owned by someone else, such as root's `/etc/.git`).
    GitUnavailable,
    /// a shallow clone has no full history to look in.
    GitHistoryShallow,
}

impl CouldNotCheck {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::LocalSnapshots => "local_snapshots",
            Self::ShadowCopies => "shadow_copies",
            Self::BtrfsSnapshots => "btrfs_snapshots",
            Self::ZfsSnapshots => "zfs_snapshots",
            Self::Git => "git",
            Self::GitUnavailable => "git_unavailable",
            Self::GitHistoryShallow => "git_history_shallow",
        }
    }

    pub(crate) fn text(self) -> &'static str {
        match self {
            Self::LocalSnapshots => "local snapshots (could not count)",
            Self::ShadowCopies => "shadow copies (could not count)",
            Self::BtrfsSnapshots => "btrfs snapshots (could not count)",
            Self::ZfsSnapshots => "zfs snapshots (could not count)",
            Self::Git => "git (timed out)",
            Self::GitUnavailable => "git (no answer)",
            Self::GitHistoryShallow => "git history (shallow clone)",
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
    /// a sync folder was found: the account's other devices keep their own copies.
    SyncOtherDevices,
    /// the overwrite may reach the current blocks, so the older versions in free space are what
    /// is left.
    EarlierVersionsInFreeSpace,
    /// free-space erase: blocks that open files still hold are not free.
    // `allow`, not `expect`: rust 1.88 does not count a variant that a match names as dead.
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "for the free-space card, not there yet")
    )]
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
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "for the free-space card, not there yet")
)]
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
mod tests {
    use super::*;
    use crate::assessment::target::{TargetFacts, TargetKind, TargetVolume};
    use crate::assessment::verdict::{FileFacts, decide};
    use crate::storage::{Layers, Medium};

    fn verdict(medium: Medium, filesystem: &str) -> TargetVerdict {
        let target = TargetFacts {
            kind: TargetKind::File,
            link: None,
            volume: TargetVolume {
                filesystem: Some(filesystem.to_owned()),
                medium,
                layers: Some(Layers::default()),
                ..TargetVolume::unread(Os::Linux)
            },
        };
        decide(&target, &FileFacts::default())
    }

    fn texts(items: &[NotChecked]) -> Vec<String> {
        items.iter().map(|item| item.text()).collect()
    }

    #[test]
    fn a_rotational_file_names_earlier_versions_first() {
        let items = for_erase(
            &verdict(Medium::Rotational, "ext4"),
            Coverage::default(),
            Found::default(),
            Os::Linux,
        );
        assert_eq!(
            line(&[], &items),
            "not checked: earlier versions in free space, backup tools, swap"
        );
    }

    #[test]
    fn levels_six_and_seven_list_earlier_versions_and_the_others_do_not() {
        for (medium, filesystem, listed) in [
            (Medium::Rotational, "ext4", true),
            (Medium::Unknown, "ext4", true),
            (Medium::Flash, "ext4", false),
            (Medium::Rotational, "btrfs", false),
            (Medium::Unknown, "nfs", false),
            (Medium::Unknown, "tmpfs", false),
        ] {
            let items = for_erase(
                &verdict(medium, filesystem),
                Coverage::default(),
                Found::default(),
                Os::Linux,
            );
            assert_eq!(
                items.contains(&NotChecked::EarlierVersionsInFreeSpace),
                listed,
                "{medium:?} {filesystem}"
            );
        }
    }

    #[test]
    fn the_platform_names_its_own_place() {
        let flash = verdict(Medium::Flash, "apfs");
        for (os, last) in [
            (Os::Linux, "swap"),
            (Os::Macos, "the trash"),
            (Os::Windows, "the recycle bin"),
        ] {
            let items = for_erase(&flash, Coverage::default(), Found::default(), os);
            assert_eq!(texts(&items), ["backup tools", last]);
        }
        assert_eq!(
            line(&[], &for_free_space(Os::Linux)),
            "not checked: blocks held by open files, backup tools, swap"
        );
    }

    #[test]
    fn items_keep_the_priority_order_and_the_line_cuts_after_four() {
        let items = for_erase(
            &verdict(Medium::Unknown, "ntfs"),
            Coverage {
                excluded: 1,
                unreadable: 2,
                other_filesystems: 3,
            },
            Found {
                git: true,
                sync: true,
            },
            Os::Windows,
        );
        assert_eq!(
            texts(&items),
            [
                "what --exclude keeps (1 entry)",
                "2 unreadable entries",
                "3 entries on other filesystems",
                "other clones and forks",
                "other devices on this account",
                "earlier versions in free space",
                "backup tools",
                "the recycle bin",
            ]
        );
        assert!(
            items
                .windows(2)
                .all(|pair| pair[0].priority() <= pair[1].priority())
        );
        let could = [CouldNotCheck::Git, CouldNotCheck::ShadowCopies];
        assert_eq!(
            line(&could, &items),
            "not checked: git (timed out), shadow copies (could not count), what --exclude keeps (1 entry), 2 unreadable entries, and 6 more"
        );
        assert_eq!(
            line(&[], &items[..4]),
            "not checked: what --exclude keeps (1 entry), 2 unreadable entries, 3 entries on other filesystems, other clones and forks"
        );
    }

    #[test]
    fn the_items_of_several_targets_merge_into_one_list() {
        let first = [
            NotChecked::ExcludedEntries(2),
            NotChecked::EarlierVersionsInFreeSpace,
            NotChecked::BackupTools,
            NotChecked::Swap,
        ];
        let second = [
            NotChecked::ExcludedEntries(1),
            NotChecked::UnreadableEntries(4),
            NotChecked::GitClonesAndForks,
            NotChecked::BackupTools,
            NotChecked::Swap,
        ];
        assert_eq!(
            texts(&merged([&first[..], &second[..]])),
            [
                "what --exclude keeps (3 entries)",
                "4 unreadable entries",
                "earlier versions in free space",
                "other clones and forks",
                "backup tools",
                "swap",
            ]
        );
        assert_eq!(
            merged_could_not([
                &[CouldNotCheck::Git][..],
                &[CouldNotCheck::LocalSnapshots, CouldNotCheck::Git][..],
            ]),
            [CouldNotCheck::Git, CouldNotCheck::LocalSnapshots]
        );
    }

    #[test]
    fn counts_take_the_right_number() {
        assert_eq!(
            texts(&[
                NotChecked::ExcludedEntries(3),
                NotChecked::UnreadableEntries(1),
                NotChecked::OtherFilesystems(1),
            ]),
            [
                "what --exclude keeps (3 entries)",
                "1 unreadable entry",
                "1 entry on another filesystem",
            ]
        );
    }

    #[test]
    fn every_code_is_lowercase_snake_case_and_unique() {
        let not_checked = [
            NotChecked::ExcludedEntries(1),
            NotChecked::UnreadableEntries(1),
            NotChecked::OtherFilesystems(1),
            NotChecked::GitClonesAndForks,
            NotChecked::SyncOtherDevices,
            NotChecked::EarlierVersionsInFreeSpace,
            NotChecked::BlocksHeldByOpenFiles,
            NotChecked::BackupTools,
            NotChecked::Swap,
            NotChecked::Trash,
            NotChecked::RecycleBin,
        ];
        let could_not_check = [
            CouldNotCheck::LocalSnapshots,
            CouldNotCheck::ShadowCopies,
            CouldNotCheck::BtrfsSnapshots,
            CouldNotCheck::ZfsSnapshots,
            CouldNotCheck::Git,
            CouldNotCheck::GitUnavailable,
            CouldNotCheck::GitHistoryShallow,
        ];
        for codes in [
            not_checked.map(NotChecked::code).to_vec(),
            could_not_check.map(CouldNotCheck::code).to_vec(),
        ] {
            let mut unique = codes.clone();
            unique.sort_unstable();
            unique.dedup();
            assert_eq!(unique.len(), codes.len());
            for code in codes {
                assert!(code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'));
            }
        }
        for item in could_not_check {
            assert!(item.text().contains('('), "{}", item.text());
        }
    }
}
