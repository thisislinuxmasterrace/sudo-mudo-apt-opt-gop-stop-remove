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
        CouldNotCheck::SharedBlocks,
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
