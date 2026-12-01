use super::*;

#[test]
fn file_and_directory_are_weak_and_report_unknowns() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    std::fs::write(&file, b"data").unwrap();
    let file_assessment = Assessment::for_path(&file, &std::fs::symlink_metadata(&file).unwrap());
    assert!(file_assessment.line().starts_with("weak:"));
    let mut fields = String::new();
    file_assessment.write_fields(&mut fields);
    // the value depends on the filesystem under the temporary directory.
    assert!(fields.contains("\"compression\":\""));
    assert!(fields.contains("\"snapshots\":\"unknown\""));
    assert!(fields.contains("\"other_copies\":\"none_found\",\"copies\":[]"));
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

/// the end of `facts`: macos and windows add the volume facts as the last key.
#[cfg(any(target_os = "macos", windows))]
const FACTS_END: &str = ",\"volume\":{\"snapshots\":null,\"protection\":\"unknown\"}}";
#[cfg(not(any(target_os = "macos", windows)))]
const FACTS_END: &str = "}";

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
fn no_placeholder_flag_adds_no_field_and_no_reason() {
    let assessment = local_file().with_placeholder(storage::PlaceholderFlags::default());
    let mut fields = String::new();
    assessment.write_fields(&mut fields);
    assert!(!fields.contains("placeholder"), "{fields}");
    assert!(
        fields.ends_with(&format!("\"copies\":[]{FACTS_END}")),
        "{fields}"
    );
    assert_eq!(assessment, local_file());
}

#[test]
fn placeholder_flags_are_listed_in_fixed_order_with_one_reason() {
    let flags = storage::PlaceholderFlags {
        offline: true,
        recall_on_data_access: true,
        ..storage::PlaceholderFlags::default()
    };
    let assessment = local_file().with_placeholder(flags);
    let mut fields = String::new();
    assessment.write_fields(&mut fields);
    assert!(
        fields.ends_with(&format!(
            "\"copies\":[],\"placeholder\":[\"recall_on_data_access\",\"offline\"]{FACTS_END}"
        )),
        "{fields}"
    );
    assert_eq!(assessment.line().matches(PLACEHOLDER_REASON).count(), 1);
    assert_eq!(assessment.placeholder(), flags);
    // an entry that is not scheduled for overwrite keeps its flags.
    let mut unattempted = String::new();
    assessment.unattempted().write_fields(&mut unattempted);
    assert!(unattempted.contains("\"placeholder\":[\"recall_on_data_access\",\"offline\"]"));
    let dataless = local_file().with_placeholder(storage::PlaceholderFlags {
        dataless: true,
        ..storage::PlaceholderFlags::default()
    });
    let mut fields = String::new();
    dataless.write_fields(&mut fields);
    assert!(
        fields.ends_with(&format!(",\"placeholder\":[\"dataless\"]{FACTS_END}")),
        "{fields}"
    );
}

/// only a flagged regular file counts for the warning and the explain line; the json is the same.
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
    let (mut file_fields, mut other_fields) = (String::new(), String::new());
    file.write_fields(&mut file_fields);
    other.write_fields(&mut other_fields);
    assert_eq!(file_fields, other_fields);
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
    let mut fields = String::new();
    assessment.write_fields(&mut fields);
    assert!(fields.contains("\"other_copies\":\"found\""), "{fields}");
    assert!(
        fields.contains("{\"kind\":\"editor_backup\",\"path\":"),
        "{fields}"
    );
    assert!(fields.contains("notes.txt~"), "{fields}");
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
    let mut fields = String::new();
    assessment.write_fields(&mut fields);
    assert!(fields.contains("\"encryption\":\"dm_crypt\""), "{fields}");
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
    let mut fields = String::new();
    plain.write_fields(&mut fields);
    assert!(
        fields.contains("\"encryption\":\"not_checked\""),
        "{fields}"
    );
}

#[test]
fn compression_is_a_fact_and_a_reason_and_never_a_verdict() {
    for (compression, text, reason) in [
        (Compression::Enabled, "enabled", "smaller extents"),
        (
            Compression::NotSupported,
            "not_supported",
            "no transparent compression",
        ),
        (
            Compression::Unknown,
            "unknown",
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
        let mut fields = String::new();
        assessment.write_fields(&mut fields);
        assert!(
            fields.contains(&format!("\"compression\":\"{text}\"")),
            "{fields}"
        );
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
    // the per-object fact stays unknown: the count is not linked to the object.
    let mut fields = String::new();
    with_volume(
        Encryption::NotChecked,
        VolumeView {
            snapshots: Some(3),
            ..VolumeView::UNKNOWN
        },
    )
    .write_fields(&mut fields);
    assert!(fields.contains("\"snapshots\":\"unknown\""), "{fields}");
}

#[test]
fn volume_json_has_a_count_or_null_and_a_protection_word() {
    let rendered = |volume: VolumeView| {
        let mut out = String::new();
        push_volume(&mut out, &volume);
        out
    };
    assert_eq!(
        rendered(VolumeView {
            snapshots: Some(3),
            ..protected(VolumeEncryption::FileVault, Protection::Enabled)
        }),
        ",\"volume\":{\"snapshots\":3,\"protection\":\"filevault_on\"}"
    );
    assert_eq!(
        rendered(VolumeView::UNKNOWN),
        ",\"volume\":{\"snapshots\":null,\"protection\":\"unknown\"}"
    );
    assert_eq!(
        rendered(VolumeView {
            snapshots: Some(0),
            ..protected(VolumeEncryption::BitLocker, Protection::Disabled)
        }),
        ",\"volume\":{\"snapshots\":0,\"protection\":\"bitlocker_off\"}"
    );
    assert!(
        rendered(protected(VolumeEncryption::FileVault, Protection::Disabled))
            .contains("\"filevault_off\"")
    );
    assert!(
        rendered(protected(VolumeEncryption::BitLocker, Protection::Enabled))
            .contains("\"bitlocker_on\"")
    );
    // facts.volume is the last key of facts, on macos and windows only.
    let mut fields = String::new();
    with_volume(Encryption::NotChecked, VolumeView::UNKNOWN).write_fields(&mut fields);
    if cfg!(any(target_os = "macos", windows)) {
        assert!(
            fields.ends_with(",\"volume\":{\"snapshots\":null,\"protection\":\"unknown\"}}"),
            "{fields}"
        );
    } else {
        assert!(!fields.contains("\"volume\""), "{fields}");
        assert!(fields.ends_with("\"copies\":[]}"), "{fields}");
    }
}
