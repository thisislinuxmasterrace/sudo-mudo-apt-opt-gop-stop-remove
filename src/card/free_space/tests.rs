//! the free-space card from facts made up here: its lines, the verdict about the fill, the snapshots,
//! the depth view and the question.

use super::*;
use crate::assessment::known_copies::SnapshotScope;
use crate::assessment::target::{Os, TargetVolume};
use crate::storage::{Encryption, Layers, Medium};
use crate::ui::stream::{ColorChoice, Env, Output};

fn text(lines: &[Line]) -> String {
    let output = Output::decide(ColorChoice::Never, &Env::default(), false, None);
    super::super::render(lines, &output)
}

fn card(volume: TargetVolume) -> FreeSpace {
    let facts = TargetFacts {
        kind: TargetKind::Dir,
        link: None,
        volume,
    };
    FreeSpace {
        dir: PathBuf::from("/home"),
        free: Some(212 << 30),
        reserved: Some(9_800 << 20),
        source: Some("/dev/sda2".to_owned()),
        verdict: verdict::decide_fill(&facts),
        snapshots: KnownCopies::default(),
        trash: TrashUsage::default(),
        not_checked: not_checked::for_free_space(facts.volume.os),
        trim: None,
        facts,
        log_not_written: false,
    }
}

fn linux(medium: Medium) -> TargetVolume {
    TargetVolume {
        filesystem: Some("ext4".to_owned()),
        mount: Some(PathBuf::from("/home")),
        medium,
        encryption: Encryption::NoneDetected,
        layers: Some(Layers::default()),
        ..TargetVolume::unread(Os::Linux)
    }
}

#[test]
fn a_rotational_volume_gets_the_neutral_card_of_the_design() {
    assert_eq!(
        text(&card(linux(Medium::Rotational)).lines()),
        "  free space of /home  212.0 gib\n\
         \x20   - ext4 on /dev/sda2, including 9.6 gib reserved for root\n\
         \x20   - /home stays full while this runs: programs writing to it may fail\n\
         \n\
         \x20 - the fill writes free blocks in place: reported rotational, ext4\n\
         \x20 not checked: blocks held by open files, backup tools, swap\n"
    );
    assert_eq!(
        card(linux(Medium::Rotational)).question().text,
        "erase the free space of /home (212.0 gib)? [y/N/?]"
    );
}

#[test]
fn the_fill_cannot_promise_to_reach_blocks_after_snapshot_deletion() {
    for fs in ["apfs", "btrfs", "zfs"] {
        let volume = TargetVolume {
            filesystem: Some(fs.to_owned()),
            ..linux(Medium::Rotational)
        };
        let depth = text(&card(volume).depth());
        assert!(
            depth.contains("snapshots and clones can keep old blocks"),
            "{depth}"
        );
        assert!(!depth.contains("deleting the snapshots"), "{depth}");
    }
}

#[test]
fn the_fill_verdict_follows_the_levels_of_an_overwrite() {
    let verdict = |volume| {
        let card = card(volume);
        card.verdict.fill_line(&card.facts).text
    };
    assert_eq!(
        verdict(linux(Medium::Flash)),
        "the fill may miss old blocks: ssd keeps spare blocks it does not expose"
    );
    let apfs = TargetVolume {
        filesystem: Some("apfs".to_owned()),
        mount: Some(PathBuf::from("/System/Volumes/Data")),
        medium: Medium::Flash,
        ..TargetVolume::unread(Os::Macos)
    };
    assert_eq!(
        verdict(apfs),
        "the fill cannot reliably reach old blocks: apfs is copy-on-write"
    );
    let lvm = TargetVolume {
        layers: Some(Layers {
            lvm: true,
            ..Layers::default()
        }),
        ..linux(Medium::Rotational)
    };
    assert_eq!(
        verdict(lvm),
        "cannot tell if the fill reaches old blocks: lvm volume; its snapshots are not checked"
    );
    let ntfs = TargetVolume {
        filesystem: Some("ntfs".to_owned()),
        drive: Some('C'),
        ..TargetVolume::unread(Os::Windows)
    };
    assert_eq!(
        verdict(ntfs),
        "cannot tell if the fill reaches old blocks: drive C: does not report its disk type"
    );
}

#[test]
fn compression_is_no_reason_for_a_fill_of_random_data() {
    let compressed = TargetVolume {
        filesystem: Some("btrfs".to_owned()),
        compression: crate::storage::Compression::Enabled,
        ..linux(Medium::Rotational)
    };
    let card = card(compressed);
    assert_eq!(card.verdict.causes(), [Cause::CopyOnWrite]);
}

#[test]
fn snapshots_are_a_fact_and_an_unanswered_count_is_not_checked() {
    let mut card = card(TargetVolume {
        filesystem: Some("apfs".to_owned()),
        mount: Some(PathBuf::from("/System/Volumes/Data")),
        ..TargetVolume::unread(Os::Macos)
    });
    card.source = None;
    card.reserved = Some(0);
    card.snapshots.copies.push(KnownCopy::Snapshots {
        tool: "tmutil",
        scope: SnapshotScope::Volume,
        count: 6,
    });
    let lines = text(&card.lines());
    assert!(
        lines.contains("    - apfs at /System/Volumes/Data\n"),
        "{lines}"
    );
    assert!(
        lines.contains("    - 6 local snapshots hold blocks that are not free space\n"),
        "{lines}"
    );
    assert!(
        lines.contains("not checked: blocks held by open files, backup tools, the trash\n"),
        "{lines}"
    );
    let depth = text(&card.depth());
    assert!(
        depth.contains("-> list the snapshots: diskutil apfs listSnapshots /System/Volumes/Data"),
        "{depth}"
    );
    card.snapshots.copies.clear();
    card.snapshots
        .could_not_check
        .push(CouldNotCheck::LocalSnapshots);
    assert!(
        text(&card.lines())
            .contains("not checked: local snapshots (could not count), blocks held by open files"),
        "{}",
        text(&card.lines())
    );
    assert_eq!(
        held_by_snapshots("vss", 1),
        "1 shadow copy holds blocks that are not free space"
    );
}

#[test]
fn trash_reports_file_sizes_without_changing_free_space() {
    let mut card = card(linux(Medium::Rotational));
    let free = card.free();
    let question = card.question().text;
    card.trash = TrashUsage {
        files: 2,
        bytes: 3 << 20,
        incomplete: false,
    };
    assert_eq!(card.trash().unwrap().bytes, 3 << 20);
    assert!(card.gaps().is_empty());
    for view in [text(&card.lines()), text(&card.depth())] {
        let fact = "- trash on this volume: 2 top-level files, 3.0 mib in file sizes. the fill skips them\n";
        assert!(view.contains(fact), "{view}");
    }
    assert_eq!(card.free(), free);
    assert_eq!(card.question().text, question);
}

#[test]
fn no_trash_matches_make_no_claim_even_when_the_probe_fails() {
    let mut card = card(linux(Medium::Rotational));
    assert!(card.trash().is_none());
    for view in [text(&card.lines()), text(&card.depth())] {
        assert!(!view.contains("trash"), "{view}");
    }

    card.trash.incomplete = true;
    assert!(card.trash().unwrap().incomplete);
    let gap = format!("not checked: {}", CouldNotCheck::Trash.text());
    for view in [text(&card.lines()), text(&card.depth())] {
        assert!(!view.contains("trash on this volume"), "{view}");
        assert!(view.contains(&gap), "{view}");
    }
}

#[test]
fn an_incomplete_trash_count_keeps_zero_length_files_and_other_gaps() {
    let mut card = card(TargetVolume {
        filesystem: Some("btrfs".to_owned()),
        ..linux(Medium::Rotational)
    });
    card.snapshots
        .could_not_check
        .push(CouldNotCheck::BtrfsSnapshots);
    card.trash = TrashUsage {
        files: 1,
        bytes: 0,
        incomplete: true,
    };
    for view in [text(&card.lines()), text(&card.depth())] {
        let fact = "trash on this volume (incomplete count): 1 top-level file of 0 bytes. the fill skips it\n";
        assert!(view.contains(fact), "{view}");
        let (_, gaps) = view.split_once("not checked: ").unwrap();
        assert!(
            gaps.contains(CouldNotCheck::BtrfsSnapshots.text()),
            "{view}"
        );
        assert!(gaps.contains(CouldNotCheck::Trash.text()), "{view}");
    }
}

#[test]
fn the_depth_view_names_what_reaches_old_blocks_and_never_promises_more() {
    let mut flash = card(linux(Medium::Flash));
    flash.trim = Some(Trim::Plain);
    let depth = text(&flash.depth());
    assert!(
        depth.starts_with("  details\n    free space of /home  212.0 gib\n"),
        "{depth}"
    );
    assert!(
        depth.contains(
            "-> after the fill, asks the drive to discard freed blocks; not an erase: sudo fstrim -v /home"
        ),
        "{depth}"
    );
    assert!(
        depth.contains("names and metadata of deleted files; the filesystem journal"),
        "{depth}"
    );
    for text in [depth, text(&flash.lines())] {
        assert!(
            !text.contains("unrecoverable") && !text.contains("hard disk"),
            "{text}"
        );
    }
    let volume = |protection| TargetVolume {
        filesystem: Some("ntfs".to_owned()),
        drive: Some('D'),
        protection: Some((VolumeEncryption::BitLocker, protection)),
        ..TargetVolume::unread(Os::Windows)
    };
    let used_space = text(&card(volume(Protection::UsedSpaceOnly)).depth());
    assert!(used_space.contains("Get-PhysicalDisk"), "{used_space}");
    assert!(
        used_space.contains("bitlocker encrypted only the space in use"),
        "{used_space}"
    );
    assert!(
        used_space.contains("blocks the fill misses"),
        "{used_space}"
    );
    let filevault = text(
        &card(TargetVolume {
            filesystem: Some("apfs".to_owned()),
            protection: Some((VolumeEncryption::FileVault, Protection::Enabled)),
            ..TargetVolume::unread(Os::Macos)
        })
        .depth(),
    );
    assert!(filevault.contains("blocks the fill misses"), "{filevault}");
    // a whole-volume encryption left no plain free blocks, and the other states are the
    // verdict's to name.
    for protection in [
        Protection::Enabled,
        Protection::Suspended,
        Protection::Converting,
    ] {
        let depth = text(&card(volume(protection)).depth());
        assert!(!depth.contains("bitlocker encrypted only"), "{depth}");
    }
}

#[test]
fn unknown_free_space_says_so_and_a_dry_run_with_a_log_notes_it() {
    let mut card = card(linux(Medium::Rotational));
    card.free = None;
    card.log_not_written = true;
    let lines = text(&card.lines());
    assert!(
        lines.starts_with("  free space of /home  size unknown\n"),
        "{lines}"
    );
    assert!(
        lines.ends_with("  --log is not written in a dry run\n"),
        "{lines}"
    );
    assert_eq!(
        card.question().text,
        "erase the free space of /home? [y/N/?]"
    );
}
