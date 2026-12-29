//! one test per row of the levels table, with the line each row prints.

use super::*;

#[test]
fn row_1_a_link_is_removed_by_itself_whatever_its_storage() {
    let link = TargetFacts {
        kind: TargetKind::Link,
        link: Some(PathBuf::from("/etc/passwd")),
        volume: linux("btrfs", Medium::Flash),
    };
    assert_judged(
        &link,
        &FileFacts::default(),
        Level::LinkOnly,
        &[Cause::Link],
        "removes the link only; /etc/passwd is not touched",
    );
    let unreadable = TargetFacts { link: None, ..link };
    assert_eq!(
        judged(&unreadable, &FileFacts::default()).2,
        "removes the link only; its target is not touched"
    );
}

#[test]
fn row_2_only_when_every_file_is_dataless() {
    let volume = TargetVolume {
        filesystem: Some("apfs".to_owned()),
        ..TargetVolume::unread(Os::Macos)
    };
    assert_judged(
        &tree(volume.clone()),
        &files(9, 9, 0),
        Level::NameOnly,
        &[Cause::Placeholder],
        "the selected files have no local data. removing their names may delete them online",
    );
    assert_judged(
        &file(volume.clone()),
        &files(1, 1, 0),
        Level::NameOnly,
        &[Cause::Placeholder],
        "no local data. removing the name may delete the file online",
    );
    assert_eq!(
        decide(&tree(volume.clone()), &files(14, 9, 0)).level(),
        Level::WillNotReach
    );
    // an empty tree has no file that could be a placeholder.
    assert_eq!(
        decide(&tree(volume), &files(0, 0, 0)).level(),
        Level::WillNotReach
    );
}

#[test]
fn read_only_filesystems_are_local_but_cannot_overwrite_blocks() {
    for fs in ["squashfs", "iso9660", "cd9660", "cdfs", "erofs", "cramfs"] {
        let target = file(linux(fs, Medium::Rotational));
        assert_eq!(target.volume.kind(), Some(Kind::Local));
        let verdict = decide(&target, &ONE_FILE);
        assert_eq!(verdict.level(), Level::WillNotReach, "{fs}");
        assert_eq!(verdict.causes()[0].code(), "read_only");
        assert!(verdict.line(&target, &ONE_FILE).text.contains("read-only"));
        assert_eq!(decide_fill(&target).level(), Level::WillNotReach);
    }
}

#[test]
fn row_3_copy_on_write_overlay_and_compression_will_not_reach() {
    for (filesystem, text) in [
        (
            "btrfs",
            "overwrite will not reach old blocks: btrfs is copy-on-write",
        ),
        (
            "zfs",
            "overwrite will not reach old blocks: zfs is copy-on-write",
        ),
        (
            "apfs",
            "overwrite will not reach old blocks: apfs is copy-on-write",
        ),
        (
            "f2fs",
            "overwrite will not reach old blocks: f2fs is log-structured",
        ),
        (
            "nilfs2",
            "overwrite will not reach old blocks: nilfs2 is log-structured",
        ),
    ] {
        assert_judged(
            &file(linux(filesystem, Medium::Flash)),
            &ONE_FILE,
            Level::WillNotReach,
            &[Cause::CopyOnWrite],
            text,
        );
    }
    assert_judged(
        &file(linux("overlay", Medium::Unknown)),
        &ONE_FILE,
        Level::WillNotReach,
        &[Cause::Overlay],
        "overwrite will not reach old blocks: overlay copies the file up; the lower layer is never written",
    );
    let compressing = TargetVolume {
        compression: Compression::Enabled,
        ..linux("btrfs", Medium::Rotational)
    };
    assert_judged(
        &tree(compressing),
        &files(3, 0, 0),
        Level::WillNotReach,
        &[Cause::CopyOnWrite, Cause::Compression],
        "overwrite will not reach old blocks: btrfs is copy-on-write",
    );
}

#[test]
fn row_3_compressed_files_counted_by_the_walk_will_not_reach() {
    let ntfs = TargetVolume {
        filesystem: Some("ntfs".to_owned()),
        drive: Some('C'),
        medium: Medium::Flash,
        ..TargetVolume::unread(Os::Windows)
    };
    assert_judged(
        &tree(ntfs.clone()),
        &files(10, 0, 3),
        Level::WillNotReach,
        &[Cause::Compression],
        "overwrite will not reach old blocks: ntfs compresses 3 of these files",
    );
    assert_eq!(
        judged(&tree(ntfs.clone()), &files(2, 0, 2)).2,
        "overwrite will not reach old blocks: ntfs compresses these files"
    );
    assert_eq!(
        judged(&file(ntfs.clone()), &files(1, 0, 1)).2,
        "overwrite will not reach old blocks: ntfs compresses this file"
    );
    // a compressed file beats even a rotational linux disk.
    assert_eq!(
        decide(&tree(linux("ntfs3", Medium::Rotational)), &files(4, 0, 1)).causes(),
        [Cause::Compression]
    );
    assert_eq!(
        decide(&tree(ntfs), &files(10, 0, 0)).causes(),
        [Cause::Flash]
    );
}

#[test]
fn row_4_network_fuse_remote_and_unreadable_cannot_tell() {
    for (filesystem, cause, text) in [
        (
            Some("nfs"),
            Cause::Network,
            "cannot tell if overwrite reaches old blocks: nfs is a network filesystem; the server writes",
        ),
        (
            Some("drvfs"),
            Cause::Network,
            "cannot tell if overwrite reaches old blocks: a windows drive seen through wsl; run mudo on windows for its facts",
        ),
        (
            Some("fuse.sshfs"),
            Cause::FuseOrUnknown,
            "cannot tell if overwrite reaches old blocks: fuse.sshfs is fuse or unrecognized",
        ),
        (
            None,
            Cause::FsUnreadable,
            "cannot tell if overwrite reaches old blocks: the filesystem type could not be read",
        ),
    ] {
        let volume = TargetVolume {
            filesystem: filesystem.map(str::to_owned),
            ..linux("x", Medium::Rotational)
        };
        let verdict = decide(&file(volume.clone()), &ONE_FILE);
        assert_eq!(verdict.row(), 4);
        assert_judged(&file(volume), &ONE_FILE, Level::Unknown, &[cause], text);
    }
    let remote = TargetVolume {
        filesystem: Some("ntfs".to_owned()),
        drive: Some('Z'),
        remote: true,
        ..TargetVolume::unread(Os::Windows)
    };
    assert_judged(
        &file(remote),
        &ONE_FILE,
        Level::Unknown,
        &[Cause::RemoteDrive],
        "cannot tell if overwrite reaches old blocks: drive Z: is a remote drive; the server writes",
    );
}

#[test]
fn row_5_flash_memory_and_data_journal_may_miss() {
    let mut flash = linux("ext4", Medium::Flash);
    flash.layers = Some(Layers {
        crypt: true,
        luks: true,
        disk: Some("nvme0n1".to_owned()),
        ..Layers::default()
    });
    flash.encryption = Encryption::DmCrypt;
    assert_judged(
        &tree(flash.clone()),
        &files(1204, 0, 0),
        Level::MayMiss,
        &[Cause::Flash],
        "overwrite may miss old blocks: ssd (nvme0n1), ext4 (luks encrypts them)",
    );
    flash.layers = Some(Layers::default());
    flash.encryption = Encryption::NoneDetected;
    assert_eq!(
        judged(&file(flash), &ONE_FILE).2,
        "overwrite may miss old blocks: ssd, ext4"
    );
    assert_judged(
        &file(linux("tmpfs", Medium::Unknown)),
        &ONE_FILE,
        Level::MayMiss,
        &[Cause::Memory],
        "overwrite may miss old copies: tmpfs lives in ram; old pages may be in swap",
    );
    let journaled = TargetVolume {
        journal: Journal::Mode(JournalMode::FullData),
        ..linux("ext4", Medium::Rotational)
    };
    assert_judged(
        &file(journaled),
        &ONE_FILE,
        Level::MayMiss,
        &[Cause::DataJournal],
        "overwrite may miss old blocks: ext4 journals file data (data=journal)",
    );
}

#[test]
fn row_6_unknown_medium_lvm_and_other_layers_cannot_tell() {
    assert_judged(
        &file(linux("ext4", Medium::Unknown)),
        &ONE_FILE,
        Level::Unknown,
        &[Cause::MediumUnknown],
        "cannot tell if overwrite reaches old blocks: /home does not report its disk type",
    );
    let lvm = TargetVolume {
        layers: Some(Layers {
            lvm: true,
            ..Layers::default()
        }),
        ..linux("ext4", Medium::Rotational)
    };
    assert_judged(
        &file(lvm.clone()),
        &ONE_FILE,
        Level::Unknown,
        &[Cause::Lvm],
        "cannot tell if overwrite reaches old blocks: lvm volume; its snapshots are not checked",
    );
    let other = TargetVolume {
        layers: Some(Layers {
            other: true,
            ..Layers::default()
        }),
        ..linux("xfs", Medium::Rotational)
    };
    assert_judged(
        &file(other),
        &ONE_FILE,
        Level::Unknown,
        &[Cause::DeviceLayer],
        "cannot tell if overwrite reaches old blocks: a device-mapper or loop layer sits under xfs",
    );
    let unread = TargetVolume {
        layers: None,
        ..linux("ext4", Medium::Rotational)
    };
    assert_judged(
        &file(unread),
        &ONE_FILE,
        Level::Unknown,
        &[Cause::DeviceLayer],
        "cannot tell if overwrite reaches old blocks: the device layers under ext4 could not be read",
    );
    let journal = TargetVolume {
        journal: Journal::Unknown,
        ..linux("ext3", Medium::Rotational)
    };
    assert_judged(
        &file(journal),
        &ONE_FILE,
        Level::Unknown,
        &[Cause::JournalUnknown],
        "cannot tell if overwrite reaches old blocks: the journal mode of ext3 could not be read",
    );
    // the medium and the lvm layer are both in row 6, and the line names the medium first.
    let both = TargetVolume {
        medium: Medium::Unknown,
        ..lvm
    };
    assert_eq!(
        decide(&file(both), &ONE_FILE).causes(),
        [Cause::MediumUnknown, Cause::Lvm]
    );
    let windows = TargetVolume {
        filesystem: Some("ntfs".to_owned()),
        drive: Some('C'),
        protection: Some((VolumeEncryption::BitLocker, Protection::Enabled)),
        ..TargetVolume::unread(Os::Windows)
    };
    assert_judged(
        &file(windows),
        &ONE_FILE,
        Level::Unknown,
        &[Cause::MediumUnknown],
        "cannot tell if overwrite reaches old blocks: drive C: does not report its disk type (bitlocker encrypts them)",
    );
}

#[test]
fn row_7_in_place_needs_every_linux_condition() {
    for filesystem in ["ext4", "xfs", "ext2"] {
        let volume = TargetVolume {
            journal: if filesystem == "ext4" {
                Journal::Mode(JournalMode::Ordered)
            } else {
                Journal::None
            },
            ..linux(filesystem, Medium::Rotational)
        };
        assert_judged(
            &file(volume),
            &ONE_FILE,
            Level::InPlace,
            &[Cause::Rotational],
            &format!("overwrite writes in place: reported rotational, {filesystem}"),
        );
    }
    let writeback = TargetVolume {
        journal: Journal::Mode(JournalMode::Writeback),
        ..linux("ext4", Medium::Rotational)
    };
    assert_eq!(decide(&file(writeback), &ONE_FILE).level(), Level::InPlace);
    // each condition alone takes it away.
    let base = linux("ext4", Medium::Rotational);
    let without: [(TargetVolume, Cause); 6] = [
        (
            TargetVolume {
                medium: Medium::Unknown,
                ..base.clone()
            },
            Cause::MediumUnknown,
        ),
        (
            TargetVolume {
                compression: Compression::Enabled,
                ..base.clone()
            },
            Cause::Compression,
        ),
        (
            TargetVolume {
                journal: Journal::Mode(JournalMode::FullData),
                ..base.clone()
            },
            Cause::DataJournal,
        ),
        (
            TargetVolume {
                layers: Some(Layers {
                    lvm: true,
                    ..Layers::default()
                }),
                ..base.clone()
            },
            Cause::Lvm,
        ),
        (
            TargetVolume {
                layers: Some(Layers {
                    other: true,
                    ..Layers::default()
                }),
                ..base.clone()
            },
            Cause::DeviceLayer,
        ),
        (
            TargetVolume {
                journal: Journal::Unknown,
                ..base.clone()
            },
            Cause::JournalUnknown,
        ),
    ];
    for (volume, cause) in without {
        assert_eq!(decide(&file(volume), &ONE_FILE).causes(), [cause]);
    }
    // an encrypting layer below is no reason against it; it only adds the refinement.
    let encrypted = TargetVolume {
        encryption: Encryption::DmCrypt,
        layers: Some(Layers {
            crypt: true,
            ..Layers::default()
        }),
        ..base
    };
    assert_eq!(
        judged(&file(encrypted), &ONE_FILE).2,
        "overwrite writes in place: reported rotational, ext4 (dm-crypt encrypts them)"
    );
}

#[test]
fn in_place_is_linux_only() {
    for os in [Os::Macos, Os::Windows] {
        let volume = TargetVolume {
            os,
            ..linux("hfsplus", Medium::Rotational)
        };
        assert_eq!(
            decide(&file(volume), &ONE_FILE).causes(),
            [Cause::MediumUnknown],
            "{os:?}"
        );
    }
}
