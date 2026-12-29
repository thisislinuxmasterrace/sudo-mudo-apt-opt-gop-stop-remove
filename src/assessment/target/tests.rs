use super::*;

#[test]
fn a_file_and_its_directory_share_the_volume_facts() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    std::fs::write(&file, b"data").unwrap();
    let (of_file, of_dir) = (observe(&file), observe(dir.path()));
    assert_eq!(of_file.kind, TargetKind::File);
    assert_eq!(of_dir.kind, TargetKind::Dir);
    assert_eq!(of_file.volume, of_dir.volume);
    assert_eq!(of_file.volume.os, Os::CURRENT);
    assert!(of_file.volume.filesystem.is_some(), "{of_file:?}");
    #[cfg(target_os = "linux")]
    {
        assert!(of_file.volume.mount.is_some());
        if matches!(of_file.volume.filesystem.as_deref(), Some("ext3" | "ext4")) {
            assert!(matches!(of_file.volume.journal, Journal::Mode(_)));
        }
    }
}

#[test]
fn a_missing_target_is_unread_and_a_link_is_not_followed() {
    let dir = tempfile::tempdir().unwrap();
    let missing = observe(&dir.path().join("missing"));
    assert_eq!(missing.kind, TargetKind::Other);
    assert_eq!(missing.volume, TargetVolume::unread(Os::CURRENT));
    #[cfg(unix)]
    {
        let link = dir.path().join("link");
        std::os::unix::fs::symlink("/nonexistent/target", &link).unwrap();
        let facts = observe(&link);
        assert_eq!(facts.kind, TargetKind::Link);
        assert_eq!(facts.link, Some(PathBuf::from("/nonexistent/target")));
        assert_eq!(facts.volume, TargetVolume::unread(Os::CURRENT));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn replaced_path_does_not_supply_facts_for_selected_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("selected");
    std::fs::write(&path, b"data").unwrap();
    let meta = std::fs::symlink_metadata(&path).unwrap();
    std::fs::rename(&path, dir.path().join("old")).unwrap();
    std::fs::write(&path, b"replacement").unwrap();
    assert_eq!(volume_of(&path, &meta), TargetVolume::unread(Os::Linux));
    std::fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink("/", &path).unwrap();
    assert_eq!(volume_of(&path, &meta), TargetVolume::unread(Os::Linux));
}

#[cfg(unix)]
#[test]
fn special_objects_do_not_supply_storage_facts() {
    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join("fifo");
    nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRUSR).unwrap();
    let facts = observe(&fifo);
    assert_eq!(facts.kind, TargetKind::Other);
    assert_eq!(facts.volume, TargetVolume::unread(Os::CURRENT));
}

#[cfg(target_os = "macos")]
#[test]
fn observing_a_file_preserves_the_materialization_policy() {
    unsafe extern "C" {
        fn getiopolicy_np(kind: std::ffi::c_int, scope: std::ffi::c_int) -> std::ffi::c_int;
    }
    // darwin sys/resource.h: IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES, IOPOL_SCOPE_THREAD.
    // safety: the type and scope select the current thread's dataless-file policy.
    let policy = || unsafe { getiopolicy_np(3, 1) };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("file");
    std::fs::write(&path, b"data").unwrap();
    let before = policy();
    assert!(observe(&path).volume.filesystem.is_some());
    assert_eq!(policy(), before);
    let facts = crate::fault::with_failure("getiopolicy_np", 1, 0, || observe(&path));
    assert!(facts.volume.filesystem.is_some());
    assert_eq!(policy(), before);
}

#[cfg(target_os = "linux")]
#[test]
fn ext4_options_files_name_the_data_mode_and_other_filesystems_use_the_mount_line() {
    let entry = |fs_type: &str, options: &str| storage::mountinfo::Entry {
        dev: "8:2".to_owned(),
        point: PathBuf::from("/m"),
        fs_type: fs_type.to_owned(),
        source: PathBuf::from("/dev/sda2"),
        options: options.to_owned(),
    };
    let missing = Path::new("/nonexistent/block");
    assert_eq!(
        journal_of(
            Some("ext4"),
            Some(&entry("ext4", "rw,data=journal")),
            Some(missing)
        ),
        Journal::Mode(JournalMode::FullData)
    );
    assert_eq!(
        journal_of(Some("ext4"), Some(&entry("ext4", "rw")), Some(missing)),
        Journal::Unknown
    );
    assert_eq!(journal_of(Some("ext3"), None, None), Journal::Unknown);
    assert_eq!(
        journal_of(
            Some("reiserfs"),
            Some(&entry("reiserfs", "rw,data=journal")),
            None
        ),
        Journal::Mode(JournalMode::FullData)
    );
    assert_eq!(
        journal_of(Some("xfs"), Some(&entry("xfs", "rw")), None),
        Journal::None
    );
    assert_eq!(journal_of(Some("ext2"), None, None), Journal::None);
}

#[cfg(windows)]
#[test]
fn the_drive_letter_comes_from_the_absolute_path() {
    assert_eq!(drive_of(Path::new(r"c:\x")), Some('C'));
    assert_eq!(drive_of(Path::new(r"\\?\D:\x")), Some('D'));
    assert_eq!(drive_of(Path::new(r"\\server\share\x")), None);
}

#[test]
fn encryption_names_only_what_is_on() {
    let with = |encryption, luks, protection| TargetVolume {
        encryption,
        protection,
        layers: Some(Layers {
            luks,
            crypt: matches!(encryption, Encryption::DmCrypt | Encryption::FscryptDmCrypt),
            ..Layers::default()
        }),
        ..TargetVolume::unread(Os::Linux)
    };
    assert_eq!(
        with(Encryption::DmCrypt, true, None).encrypts(),
        Some("luks")
    );
    assert_eq!(
        with(Encryption::DmCrypt, false, None).encrypts(),
        Some("dm-crypt")
    );
    assert_eq!(
        with(Encryption::FscryptDmCrypt, true, None).encrypts(),
        Some("luks")
    );
    assert_eq!(
        with(Encryption::Ecryptfs, false, None).encrypts(),
        Some("ecryptfs")
    );
    for encryption in [
        Encryption::NotChecked,
        Encryption::NoneDetected,
        Encryption::Fscrypt,
    ] {
        assert_eq!(with(encryption, false, None).encrypts(), None);
    }
    for (protection, name) in [
        (VolumeEncryption::FileVault, Some("filevault")),
        (VolumeEncryption::BitLocker, Some("bitlocker")),
    ] {
        let on = Some((protection, Protection::Enabled));
        let off = Some((protection, Protection::Disabled));
        assert_eq!(with(Encryption::NotChecked, false, on).encrypts(), name);
        assert_eq!(with(Encryption::NotChecked, false, off).encrypts(), None);
    }
    assert!(with(Encryption::Fscrypt, false, None).fscrypt());
    assert!(with(Encryption::FscryptDmCrypt, false, None).fscrypt());
    assert!(!with(Encryption::DmCrypt, false, None).fscrypt());
}

#[test]
fn fact_codes_add_the_luks_container_and_the_journal_mode() {
    let mut volume = TargetVolume {
        encryption: Encryption::DmCrypt,
        layers: Some(Layers {
            crypt: true,
            luks: true,
            luks_container: true,
            ..Layers::default()
        }),
        ..TargetVolume::unread(Os::Linux)
    };
    assert_eq!(volume.encryption_code(), "luks_container");
    volume.encryption = Encryption::FscryptDmCrypt;
    assert_eq!(volume.encryption_code(), "fscrypt_dm_crypt");
    volume.layers = None;
    volume.encryption = Encryption::DmCrypt;
    assert_eq!(volume.encryption_code(), "dm_crypt");
    for (journal, code) in [
        (Journal::None, None),
        (Journal::Mode(JournalMode::FullData), Some("journal")),
        (Journal::Mode(JournalMode::Ordered), Some("ordered")),
        (Journal::Mode(JournalMode::Writeback), Some("writeback")),
        (Journal::Unknown, Some("unknown")),
    ] {
        volume.journal = journal;
        assert_eq!(volume.journal_code(), code);
    }
    assert!(!volume.lvm());
    volume.layers = Some(Layers {
        lvm: true,
        ..Layers::default()
    });
    assert!(volume.lvm());
}

#[test]
fn protection_is_null_on_linux_and_unknown_when_not_read_elsewhere() {
    assert_eq!(TargetVolume::unread(Os::Linux).protection_code(), None);
    for os in [Os::Macos, Os::Windows] {
        assert_eq!(TargetVolume::unread(os).protection_code(), Some("unknown"));
    }
    for (encryption, state, code) in [
        (
            VolumeEncryption::FileVault,
            Protection::Enabled,
            "filevault_on",
        ),
        (
            VolumeEncryption::FileVault,
            Protection::Disabled,
            "filevault_off",
        ),
        (
            VolumeEncryption::BitLocker,
            Protection::Enabled,
            "bitlocker_on",
        ),
        (
            VolumeEncryption::BitLocker,
            Protection::Disabled,
            "bitlocker_off",
        ),
    ] {
        let volume = TargetVolume {
            protection: Some((encryption, state)),
            ..TargetVolume::unread(Os::Windows)
        };
        assert_eq!(volume.protection_code(), Some(code));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn ecryptfs_takes_the_facts_of_the_filesystem_below_it() {
    let lower = tempfile::tempdir().unwrap();
    let upper = TargetVolume {
        filesystem: Some("ecryptfs".to_owned()),
        mount: Some(PathBuf::from("/home/user")),
        mount_id: Some(999),
        encryption: Encryption::Ecryptfs,
        ..TargetVolume::unread(Os::Linux)
    };
    let below = observe(lower.path()).volume;
    let observed = below_ecryptfs(upper.clone(), lower.path());
    assert_eq!(
        observed.snapshot_path(Path::new("/home/user")),
        lower.path()
    );
    assert_eq!(
        observed,
        TargetVolume {
            encryption: Encryption::Ecryptfs,
            mount: Some(PathBuf::from("/home/user")),
            mount_id: Some(999),
            lower: Some(lower.path().to_path_buf()),
            ..below
        }
    );
    // a source hidden by its own mount does not identify a lower filesystem.
    let same = TargetVolume {
        mount: Some(lower.path().to_path_buf()),
        ..upper.clone()
    };
    assert_eq!(below_ecryptfs(same.clone(), lower.path()), same);
    // a lower directory that cannot be read leaves the ecryptfs facts.
    let missing = lower.path().join("missing");
    assert_eq!(below_ecryptfs(upper.clone(), &missing), upper);
    let file = lower.path().join("file");
    std::fs::write(&file, b"x").unwrap();
    assert_eq!(below_ecryptfs(upper.clone(), &file), upper);
}

#[test]
fn the_volume_label_prefers_the_drive_then_the_mount() {
    let mut volume = TargetVolume::unread(Os::Windows);
    assert_eq!(volume.label(), "the volume");
    volume.mount = Some(PathBuf::from("/home"));
    assert_eq!(volume.label(), "/home");
    volume.drive = Some('C');
    assert_eq!(volume.label(), "drive C:");
}
