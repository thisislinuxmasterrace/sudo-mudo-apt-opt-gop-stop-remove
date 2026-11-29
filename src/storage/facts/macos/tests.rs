use super::*;

fn xml(body: &str) -> Vec<u8> {
    format!(r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0">{body}</plist>"#)
        .into_bytes()
}

#[test]
fn diskutil_reads_boolean_facts_only_for_the_requested_device() {
    let info = xml("<dict><key>DeviceIdentifier</key><string>disk3s5</string>\
         <key>SolidState</key><true/><key>FileVault</key><false/></dict>");
    assert_eq!(
        disk_facts(&info, "disk3s5", true),
        Some((
            Evidence::reported((), Source::DiskutilSolidState),
            Evidence::reported(Protection::Disabled, Source::DiskutilFileVault),
        ))
    );
    assert_eq!(
        disk_facts(&info, "disk3s5", false),
        Some((
            Evidence::reported((), Source::DiskutilSolidState),
            Evidence::Unknown
        ))
    );
    assert_eq!(disk_facts(&info, "disk3s1", true), None);
    let unknown = xml("<dict><key>DeviceIdentifier</key><string>disk3s5</string>\
         <key>SolidState</key><false/><key>FileVault</key><string>yes</string></dict>");
    assert_eq!(
        disk_facts(&unknown, "disk3s5", true),
        Some((Evidence::Unknown, Evidence::Unknown))
    );
    let protected = xml("<dict><key>DeviceIdentifier</key><string>disk3s5</string>\
         <key>FileVault</key><true/></dict>");
    assert_eq!(
        disk_facts(&protected, "disk3s5", true),
        Some((
            Evidence::Unknown,
            Evidence::reported(Protection::Enabled, Source::DiskutilFileVault)
        ))
    );
    assert!(disk_facts(b"not a plist", "disk3s5", true).is_none());
}

#[test]
fn snapshots_distinguish_the_mount_and_its_group() {
    let mount = Path::new("/Volumes/test volume");
    let grouped = b"Snapshots for volume group containing disk /Volumes/test volume:\n\
        com.apple.TimeMachine.2026-11-29-191430.local\n\
        com.apple.TimeMachine.2026-11-28-191430.local\n";
    let (group, names) = tmutil_names(grouped, mount).unwrap();
    assert!(group);
    assert_eq!(names.len(), 2);
    assert!(tmutil_names(grouped, Path::new("/")).is_none());
    let per_volume = xml("<dict><key>Snapshots</key><array>\
         <dict><key>Name</key><string>com.apple.TimeMachine.2026-11-29-191430.local</string></dict>\
         <dict><key>SnapshotName</key><string>com.apple.os.update-image</string></dict>\
         </array></dict>");
    assert_eq!(
        snapshot_count(grouped, mount, || Some(per_volume)),
        Some(Evidence::reported(2, Source::TmutilAndDiskutil))
    );
    assert_eq!(
        snapshot_count(b"Snapshots for disk /Volumes/test volume:\n", mount, || {
            panic!("direct report must not query diskutil");
        }),
        Some(Evidence::reported(0, Source::Tmutil))
    );
    assert!(
        tmutil_names(
            b"Snapshots for disk /Volumes/test volume:\ntruncated or unreadable\n",
            mount
        )
        .is_none()
    );
    assert!(
        diskutil_snapshot_names(&xml(
            "<dict><key>Snapshots</key><integer>1</integer></dict>"
        ))
        .is_none()
    );
}

#[test]
fn empty_group_report_still_counts_manual_snapshots_on_the_requested_volume() {
    let mount = Path::new("/Volumes/test volume");
    let grouped = b"Snapshots for volume group containing disk /Volumes/test volume:\n";
    let per_volume = xml("<dict><key>Snapshots</key><array>\
         <dict><key>Name</key><string>manual-snapshot</string></dict>\
         </array></dict>");
    assert_eq!(
        snapshot_count(grouped, mount, || Some(per_volume)),
        Some(Evidence::reported(1, Source::TmutilAndDiskutil))
    );
}

#[test]
fn flags_distinguish_dataless_from_missing_evidence() {
    assert_eq!(
        placeholder_flags(SF_DATALESS | libc::UF_COMPRESSED),
        Evidence::reported(Placeholder::Dataless, Source::DarwinDatalessFlag)
    );
    assert_eq!(placeholder_flags(libc::UF_COMPRESSED), Evidence::Unknown);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    std::fs::write(&file, b"plain").unwrap();
    assert_eq!(placeholder_at(&file), Evidence::Unknown);
}

#[test]
fn entry_classifies_symlinks_without_following_them() {
    let dir = tempfile::tempdir().unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(dir.path(), &link).unwrap();
    let entry = entry_at(&link).unwrap();
    assert!(entry.skip);
    assert!(!entry.directory);
    let entry = entry_at(dir.path()).unwrap();
    assert!(!entry.skip);
    assert!(entry.directory);
}

#[test]
fn native_temporary_volume_has_a_parseable_disk_identity() {
    let dir = tempfile::tempdir().unwrap();
    let local = volume(dir.path()).unwrap();
    let info = checked(Command::new("/usr/sbin/diskutil").args(["info", "-plist", &local.device]))
        .unwrap();
    assert!(disk_facts(&info, &local.device, local.apfs).is_some());
    assert_eq!(
        volume_at(dir.path()).unwrap().volume,
        Some(VolumeId::Darwin {
            device: local.device,
            mount: local.mount,
        })
    );
}
