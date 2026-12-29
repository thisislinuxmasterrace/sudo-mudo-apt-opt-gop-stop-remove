//! the details of `-v` and `?`.

use super::*;
use crate::storage::{Protection, VolumeEncryption};

#[test]
fn efs_counts_are_per_target_and_only_in_the_details() {
    let plain = file_summary(10);
    let encrypted = Summary {
        efs: 1,
        ..file_summary(10)
    };
    let tree = Summary {
        files: 3,
        dirs: 1,
        efs: 2,
        ..Summary::default()
    };
    let volume = TargetVolume {
        filesystem: Some("ntfs".to_owned()),
        drive: Some('D'),
        protection: Some((VolumeEncryption::BitLocker, Protection::Disabled)),
        ..TargetVolume::unread(Os::Windows)
    };
    let file = |summary| {
        target(
            Path::new(r"D:\file"),
            summary,
            TargetKind::File,
            volume.clone(),
            KnownCopies::default(),
        )
    };
    let plain_card = card(vec![file(&plain)]);
    assert_eq!(plain_card.targets[0].report, file(&encrypted).report);
    assert!(!render(&plain_card.depth(), &output(None)).contains("with efs"));
    let both = card(vec![
        file(&encrypted),
        target(
            Path::new(r"D:\tree"),
            &tree,
            TargetKind::Dir,
            volume.clone(),
            KnownCopies::default(),
        ),
    ]);
    for mode in [Mode::Question, Mode::NoQuestion, Mode::Detailed] {
        assert!(!text(&both, mode, None).contains("efs"));
    }
    let depth = render(&both.depth(), &output(None));
    assert!(
        depth.contains("      · 1 file marked as encrypted with efs (windows file encryption)\n")
    );
    assert!(
        depth.contains("      · 2 files marked as encrypted with efs (windows file encryption)\n")
    );
    assert!(depth.contains("bitlocker off"));
}

#[test]
fn the_depth_view_gives_every_command_and_everything_not_checked() {
    let path = Path::new("/home/ann/proj/.env");
    let summary = file_summary(312);
    let card = card(vec![target(
        path,
        &summary,
        TargetKind::File,
        volume("btrfs", Medium::Flash, "/home"),
        proj_copies(),
    )]);
    let depth = render(&card.depth(), &output(None));
    for expected in [
        "  details\n",
        "    git: /home/ann/proj\n",
        "      tracked: yes · in history: yes · on a fetched remote branch: yes\n",
        "      → change exposed passwords or revoke tokens first. forks, clones, ci caches and the hosting service's cached views and pull request refs may keep them\n",
        "      → latest change on fetched branches: git -C /home/ann/proj --literal-pathspecs log --remotes --oneline -1 -- .env\n",
        "      → look for other leaks: gitleaks git /home/ann/proj\n",
        "        git filter-repo --path .env --invert-paths\n",
        "    snapshots: 3 direct snapshots of the btrfs subvolume at /home\n",
        "      → list them: sudo btrfs subvolume list -s /home\n",
        "    btrfs at /home · ssd (nvme0n1) · encryption: not checked\n",
        "    → snapshots and clones can keep old blocks. a fill can only write blocks the filesystem releases",
        "    not checked: other clones and forks; backup tools; swap; renames and unreachable objects in git;",
    ] {
        assert!(depth.contains(expected), "{expected:?} in\n{depth}");
    }
    assert!(
        !depth.contains("tmutil") && !depth.contains("zfs"),
        "{depth}"
    );
    for banned in ["unrecoverable", "guarantee", "securely", "hard disk"] {
        assert!(!depth.contains(banned), "{banned}: {depth}");
    }
}

#[test]
fn filevault_off_says_what_the_hardware_key_does_and_does_not_protect() {
    let path = Path::new("/Users/ann/taxes.pdf");
    let summary = file_summary(10);
    let with = |protection| {
        let volume = TargetVolume {
            os: Os::Macos,
            layers: None,
            protection: Some((VolumeEncryption::FileVault, protection)),
            ..volume("apfs", Medium::Flash, "/System/Volumes/Data")
        };
        let card = card(vec![target(
            path,
            &summary,
            TargetKind::File,
            volume,
            KnownCopies::default(),
        )]);
        render(&card.depth(), &output(None))
    };
    let off = with(Protection::Disabled);
    assert!(
        off.contains("      filevault off: a mac with apple silicon or a t2 chip still encrypts its internal disk in hardware"),
        "{off}"
    );
    assert!(!with(Protection::Enabled).contains("filevault off:"));
}

#[test]
fn a_rotational_disk_points_at_the_free_space_and_a_flash_disk_at_trim() {
    let path = Path::new("/home/ann/old/taxes-2019.pdf");
    let summary = file_summary(10);
    let rotational = card(vec![target(
        path,
        &summary,
        TargetKind::File,
        volume("ext4", Medium::Rotational, "/home"),
        KnownCopies::default(),
    )]);
    let depth = render(&rotational.depth(), &output(None));
    assert!(
        depth.contains(&format!(
            "    → earlier versions may remain. preview a free-space fill from a folder on this volume: {} free-space -n .\n",
            crate::cli::NAME
        )),
        "{depth}"
    );
    assert!(!depth.contains("what reaches old blocks"), "{depth}");
    assert!(
        depth.contains("    ext4 at /home · reported rotational · encryption: not checked\n"),
        "{depth}"
    );

    let unknown = card(vec![target(
        path,
        &summary,
        TargetKind::File,
        volume("ext4", Medium::Unknown, "/home"),
        KnownCopies::default(),
    )]);
    let depth = render(&unknown.depth(), &output(None));
    assert!(
        depth.contains("    → what the disk reports: lsblk -d -o NAME,ROTA,TRAN,MODEL\n"),
        "{depth}"
    );
    assert!(
        depth.contains("    → earlier versions may remain. "),
        "{depth}"
    );

    let flash = card(vec![target(
        path,
        &summary,
        TargetKind::File,
        volume("ext4", Medium::Flash, "/home"),
        KnownCopies::default(),
    )]);
    let depth = render(&flash.depth(), &output(None));
    assert!(
        depth.contains("    → what reaches old blocks: only the drive's own erase of the whole disk, or destroying the key of encryption that was on before the data was written\n"),
        "{depth}"
    );
    assert!(!depth.contains("earlier versions"), "{depth}");
}
