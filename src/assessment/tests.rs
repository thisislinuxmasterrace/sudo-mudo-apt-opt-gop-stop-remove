use super::*;

#[test]
fn file_and_directory_are_weak_and_report_unknowns() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    std::fs::write(&file, b"data").unwrap();
    let file_assessment = Assessment::for_path(&file, &std::fs::symlink_metadata(&file).unwrap());
    assert!(file_assessment.line().starts_with("weak:"));
    assert_eq!(file_assessment.copies, Some(Vec::new()));
    assert!(file_assessment.line().contains("others may exist"));
    let directory =
        Assessment::for_path(dir.path(), &std::fs::symlink_metadata(dir.path()).unwrap());
    assert!(directory.line().contains("metadata only"));
    assert!(directory.line().contains("coverage may be incomplete"));
}

#[cfg(unix)]
#[test]
fn dangling_link_does_not_inspect_target() {
    let dir = tempfile::tempdir().unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink("missing", &link).unwrap();
    let assessment = Assessment::for_path(&link, &std::fs::symlink_metadata(&link).unwrap());
    assert!(assessment.line().starts_with("cosmetic:"));
    assert_eq!(assessment.filesystem, None);
    assert_eq!(assessment.medium, Medium::Unknown);
}

#[cfg(target_os = "linux")]
#[test]
fn replaced_path_does_not_supply_facts_for_selected_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    std::fs::write(&file, b"data").unwrap();
    let meta = std::fs::symlink_metadata(&file).unwrap();
    std::fs::rename(&file, dir.path().join("old")).unwrap();
    std::os::unix::fs::symlink("/", &file).unwrap();
    let assessment = Assessment::for_path(&file, &meta);
    assert_eq!(assessment.filesystem, None);
    assert_eq!(assessment.medium, Medium::Unknown);
    assert_eq!(assessment.verdict, Verdict::Weak);
}

#[test]
fn unreadable_object_is_unknown() {
    let assessment = Assessment::unknown();
    assert!(assessment.line().contains("coverage is incomplete"));
    assert_eq!(assessment.medium, Medium::Unknown);
}

const PLACEHOLDER_REASON: &str = "placeholder flag reported";

fn local_file() -> Assessment {
    Assessment::from_facts(
        Some("apfs".to_owned()),
        Medium::Unknown,
        Compression::Unknown,
        Encryption::NotChecked,
        false,
        true,
        Some(Vec::new()),
    )
}

#[test]
fn no_placeholder_flag_adds_no_reason() {
    let assessment = local_file().with_placeholder(storage::PlaceholderFlags::default());
    assert!(!assessment.line().contains(PLACEHOLDER_REASON));
    assert_eq!(assessment, local_file());
}

#[test]
fn placeholder_flags_are_kept_with_one_reason() {
    let flags = storage::PlaceholderFlags {
        offline: true,
        recall_on_data_access: true,
        ..storage::PlaceholderFlags::default()
    };
    let assessment = local_file().with_placeholder(flags);
    assert_eq!(assessment.line().matches(PLACEHOLDER_REASON).count(), 1);
    assert_eq!(assessment.placeholder(), flags);
    // an entry that is not scheduled for overwrite keeps its flags.
    assert_eq!(assessment.unattempted().placeholder(), flags);
}

/// only a flagged regular file counts for the warning and the explain line; the flags are the same.
#[test]
fn only_flagged_regular_files_count_as_placeholder_files() {
    let flags = storage::PlaceholderFlags {
        offline: true,
        ..storage::PlaceholderFlags::default()
    };
    let file = local_file().with_placeholder_file(flags);
    let other = local_file().with_placeholder(flags);
    assert!(file.placeholder_file());
    assert!(file.unattempted().placeholder_file());
    assert!(!other.placeholder_file());
    assert_eq!(file.placeholder(), other.placeholder());
    assert!(
        !local_file()
            .with_placeholder_file(storage::PlaceholderFlags::default())
            .placeholder_file()
    );
}

#[cfg(unix)]
#[test]
fn links_never_report_placeholder_flags() {
    let dir = tempfile::tempdir().unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink("missing", &link).unwrap();
    let assessment = Assessment::for_path(&link, &std::fs::symlink_metadata(&link).unwrap());
    assert!(assessment.placeholder().is_empty());
    assert!(!assessment.line().contains(PLACEHOLDER_REASON));
}

/// the guard leaves an ordinary file's facts as they were, and restores the thread's policy.
#[cfg(target_os = "macos")]
#[test]
fn storage_facts_under_the_materialization_guard_still_report_the_filesystem() {
    unsafe extern "C" {
        fn getiopolicy_np(kind: std::ffi::c_int, scope: std::ffi::c_int) -> std::ffi::c_int;
    }
    // darwin sys/resource.h: IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES, IOPOL_SCOPE_THREAD.
    // safety: the type and scope select the current thread's dataless-file policy.
    let policy = || unsafe { getiopolicy_np(3, 1) };
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    std::fs::write(&file, b"data").unwrap();
    let meta = std::fs::symlink_metadata(&file).unwrap();
    let before = policy();
    let facts = storage_facts(&file, &meta);
    assert_eq!(policy(), before);
    assert!(facts.0.is_some(), "the filesystem is reported");
    let assessment = Assessment::for_path(&file, &meta);
    assert_eq!(assessment.filesystem(), facts.0.as_deref());
    assert!(assessment.placeholder().is_empty());
}

/// a macos without the policy has no dataless files, so the facts come from a plain open.
#[cfg(target_os = "macos")]
#[test]
fn storage_facts_without_the_materialization_policy_still_report_the_filesystem() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    std::fs::write(&file, b"data").unwrap();
    let meta = std::fs::symlink_metadata(&file).unwrap();
    let facts = crate::fault::with_failure("getiopolicy_np", 1, 0, || storage_facts(&file, &meta));
    assert!(facts.0.is_some(), "the filesystem is reported");
}

#[cfg(unix)]
#[test]
fn special_objects_do_not_supply_storage_facts() {
    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join("fifo");
    nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRUSR).unwrap();
    let assessment = Assessment::for_path(&fifo, &std::fs::symlink_metadata(&fifo).unwrap());
    assert_eq!(assessment.filesystem, None);
    assert_eq!(assessment.medium, Medium::Unknown);
    assert!(
        assessment
            .line()
            .contains("object contents are not assessed")
    );
}

#[test]
fn found_copies_are_listed_and_never_raise_the_verdict() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("notes.txt");
    std::fs::write(&file, b"data").unwrap();
    std::fs::write(dir.path().join("notes.txt~"), b"old").unwrap();
    let assessment = Assessment::for_path(&file, &std::fs::symlink_metadata(&file).unwrap());
    assert_eq!(assessment.verdict, Verdict::Weak);
    assert!(assessment.line().contains("editor backup"));
    let found: Vec<_> = assessment.copies.iter().flatten().collect();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].kind, copies::Kind::EditorBackup);
    assert!(found[0].path.ends_with("notes.txt~"), "{found:?}");
}

#[test]
fn uncertain_facts_never_produce_effective() {
    for filesystem in [
        None,
        Some("ext4"),
        Some("btrfs"),
        Some("nfs"),
        Some("other"),
    ] {
        for medium in [Medium::Unknown, Medium::Flash, Medium::Rotational] {
            for encryption in [
                Encryption::NotChecked,
                Encryption::NoneDetected,
                Encryption::DmCrypt,
                Encryption::Ecryptfs,
            ] {
                let assessment = Assessment::from_facts(
                    filesystem.map(str::to_owned),
                    medium,
                    Compression::Unknown,
                    encryption,
                    false,
                    true,
                    None,
                );
                assert_eq!(assessment.verdict, Verdict::Weak);
                assert!(
                    assessment
                        .line()
                        .contains("compression and snapshots are unknown")
                );
            }
        }
    }
}

#[test]
fn encryption_is_a_fact_and_a_reason_and_never_a_verdict() {
    let assessment = Assessment::from_facts(
        Some("ext4".to_owned()),
        Medium::Flash,
        Compression::Unknown,
        Encryption::DmCrypt,
        false,
        true,
        None,
    );
    assert_eq!(assessment.encryption, Encryption::DmCrypt);
    assert!(
        assessment
            .line()
            .contains("destroying every copy of the key")
    );
    assert_eq!(assessment.verdict, Verdict::Weak);
    let plain = Assessment::from_facts(
        None,
        Medium::Unknown,
        Compression::Unknown,
        Encryption::NotChecked,
        false,
        true,
        None,
    );
    assert_eq!(plain.encryption, Encryption::NotChecked);
    assert!(plain.line().contains("encryption is not checked"));
}

#[test]
fn compression_is_a_fact_and_a_reason_and_never_a_verdict() {
    for (compression, reason) in [
        (Compression::Enabled, "smaller extents"),
        (Compression::NotSupported, "no transparent compression"),
        (
            Compression::Unknown,
            "compression and snapshots are unknown",
        ),
    ] {
        let assessment = Assessment::from_facts(
            Some("btrfs".to_owned()),
            Medium::Flash,
            compression,
            Encryption::NotChecked,
            false,
            true,
            None,
        );
        assert_eq!(assessment.compression, compression);
        assert!(assessment.line().contains(reason), "{}", assessment.line());
        assert_eq!(assessment.verdict, Verdict::Weak);
        assert!(assessment.line().contains("snapshots are unknown"));
    }
}

fn with_volume(encryption: Encryption, volume: VolumeView) -> Assessment {
    Assessment::from_parts(
        (
            Some("apfs".to_owned()),
            Medium::Flash,
            Compression::Unknown,
            encryption,
            volume,
        ),
        false,
        true,
        Some(Vec::new()),
    )
}

fn protected(encryption: VolumeEncryption, state: Protection) -> VolumeView {
    VolumeView {
        protection: Some((encryption, state)),
        ..VolumeView::UNKNOWN
    }
}

#[test]
fn reported_volume_protection_replaces_only_the_unchecked_encryption_reason() {
    use Protection::{Disabled, Enabled};
    use VolumeEncryption::{BitLocker, FileVault};
    for (volume, reason) in [
        (
            protected(FileVault, Enabled),
            "the volume is encrypted with filevault: what makes it unreadable is destroying every copy of the key, and an overwrite only reaches the encrypted blocks",
        ),
        (
            protected(BitLocker, Enabled),
            "the volume is encrypted with bitlocker: what makes it unreadable is destroying every copy of the key, and an overwrite only reaches the encrypted blocks",
        ),
        (
            protected(FileVault, Disabled),
            "filevault is reported off for the volume; other encryption is not checked",
        ),
        (
            protected(BitLocker, Disabled),
            "bitlocker protection is reported off for the volume; other encryption is not checked",
        ),
        (VolumeView::UNKNOWN, "encryption is not checked"),
    ] {
        let assessment = with_volume(Encryption::NotChecked, volume);
        assert!(
            assessment.reasons.contains(&reason),
            "{:?}",
            assessment.reasons
        );
        if volume.protection.is_some() {
            assert!(!assessment.reasons.contains(&"encryption is not checked"));
        }
        let line = assessment.line().to_lowercase();
        for banned in ["not encrypted", "plaintext", "unrecoverable", "guarantee"] {
            assert!(!line.contains(banned), "{banned}: {line}");
        }
    }
    // a linux fact about the object stays; the volume report does not replace it.
    let dm_crypt = with_volume(Encryption::DmCrypt, protected(FileVault, Disabled));
    assert!(dm_crypt.reasons.contains(&Encryption::DmCrypt.reason()));
    assert!(!dm_crypt.line().contains("filevault"));
}

#[test]
fn a_positive_volume_snapshot_count_adds_one_reason() {
    let reason = |kind, snapshots| {
        let volume = VolumeView {
            snapshots,
            snapshot_kind: kind,
            protection: None,
        };
        with_volume(Encryption::NotChecked, volume).line()
    };
    assert!(reason(SnapshotKind::Local, Some(3)).contains(
        "the volume has local snapshots; whether they keep old versions of this object is unknown"
    ));
    assert!(reason(SnapshotKind::Shadow, Some(1)).contains(
        "the volume has shadow copies; whether they keep old versions of this object is unknown"
    ));
    for kind in [SnapshotKind::Local, SnapshotKind::Shadow] {
        for snapshots in [Some(0), None] {
            assert!(!reason(kind, snapshots).contains("the volume has"));
        }
    }
}
