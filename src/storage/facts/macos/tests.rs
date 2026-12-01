use std::fmt::Write;

use proptest::prelude::*;

use super::*;

fn xml(body: &str) -> Vec<u8> {
    format!(r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0">{body}</plist>"#)
        .into_bytes()
}

proptest! {
    #[test]
    fn diskutil_facts_round_trip(
        disk in 0_u16..100,
        slice in 1_u16..100,
        solid_state in any::<bool>(),
        filevault in any::<bool>(),
        apfs in any::<bool>(),
    ) {
        let device = format!("disk{disk}s{slice}");
        let boolean = |value| if value { "<true/>" } else { "<false/>" };
        let info = xml(&format!(
            "<dict><key>DeviceIdentifier</key><string>{device}</string>\
             <key>SolidState</key>{}<key>FileVault</key>{}</dict>",
            boolean(solid_state),
            boolean(filevault),
        ));
        let solid_state = if solid_state {
            Evidence::reported((), Source::DiskutilSolidState)
        } else {
            Evidence::Unknown
        };
        let protection = if apfs {
            let value = if filevault { Protection::Enabled } else { Protection::Disabled };
            Evidence::reported(value, Source::DiskutilFileVault)
        } else {
            Evidence::Unknown
        };
        prop_assert_eq!(disk_facts(&info, &device, apfs), Some((solid_state, protection)));
        prop_assert_eq!(disk_facts(&info, &format!("disk{disk}s{}", slice + 1), apfs), None);
    }

    #[test]
    fn diskutil_snapshot_names_round_trip(
        rows in proptest::collection::vec((0_u8..8, any::<bool>()), 0..16),
    ) {
        let mut body = "<dict><key>Snapshots</key><array>".to_owned();
        let mut expected = BTreeSet::new();
        for (id, alternate_key) in rows {
            let key = if alternate_key { "SnapshotName" } else { "Name" };
            write!(
                body,
                "<dict><key>{key}</key><string>sauvegarde-é&amp;{id}</string></dict>"
            ).unwrap();
            expected.insert(format!("sauvegarde-é&{id}"));
        }
        body.push_str("</array></dict>");
        prop_assert_eq!(diskutil_snapshot_names(&xml(&body)), Some(expected));
    }

    #[test]
    fn diskutil_rejects_wrong_plist_schema_types(
        integer in 0_u16..1000,
        key in prop_oneof![Just("Name"), Just("SnapshotName")],
        wrong_value in prop_oneof![Just("<array/>"), Just("<true/>"), Just("<dict/>")],
    ) {
        let info = xml(&format!(
            "<dict><key>DeviceIdentifier</key><integer>{integer}</integer></dict>"
        ));
        prop_assert_eq!(disk_facts(&info, &integer.to_string(), true), None);

        let snapshots = xml(&format!(
            "<dict><key>Snapshots</key><array>\
             <dict><key>Name</key><string>valid</string></dict>\
             <dict><key>{key}</key>{wrong_value}</dict></array></dict>"
        ));
        prop_assert_eq!(diskutil_snapshot_names(&snapshots), None);
    }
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
    let direct = b"Snapshots for disk /Volumes/test volume:\n";
    assert!(tmutil_confirms_mount(grouped, mount));
    assert!(tmutil_confirms_mount(direct, mount));
    assert!(!tmutil_confirms_mount(grouped, Path::new("/")));
    assert!(!tmutil_confirms_mount(direct, Path::new("/")));
    assert!(!tmutil_confirms_mount(b"No snapshots found\n", mount));
    assert!(!tmutil_confirms_mount(b"", mount));
    let per_volume = xml("<dict><key>Snapshots</key><array>\
         <dict><key>Name</key><string>com.apple.TimeMachine.2026-11-29-191430.local</string></dict>\
         <dict><key>SnapshotName</key><string>com.apple.os.update-image</string></dict>\
         </array></dict>");
    assert_eq!(
        snapshot_count(grouped, mount, || Some(per_volume)),
        Some(Evidence::reported(2, Source::TmutilAndDiskutil))
    );
    // another mount's report is not used, and diskutil is not asked.
    assert_eq!(
        snapshot_count(direct, Path::new("/"), || {
            panic!("a report for another mount must not query diskutil");
        }),
        None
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
fn single_volume_report_counts_third_party_snapshots_from_diskutil() {
    let mount = Path::new("/Volumes/backup");
    let direct = b"Snapshots for disk /Volumes/backup:\n";
    let per_volume = xml("<dict><key>Snapshots</key><array>\
         <dict><key>Name</key><string>com.bombich.ccc.2026-11-29-191430</string></dict>\
         </array></dict>");
    assert_eq!(
        snapshot_count(direct, mount, || Some(per_volume)),
        Some(Evidence::reported(1, Source::TmutilAndDiskutil))
    );
    // a third-party name in the tmutil list does not matter: diskutil gives the count.
    let listed = b"Snapshots for disk /Volumes/backup:\ncom.bombich.ccc.2026-11-29-191430\n";
    let empty = xml("<dict><key>Snapshots</key><array></array></dict>");
    assert_eq!(
        snapshot_count(listed, mount, || Some(empty)),
        Some(Evidence::reported(0, Source::TmutilAndDiskutil))
    );
    // without a diskutil list the count is unknown, never zero.
    assert_eq!(snapshot_count(direct, mount, || None), None);
    assert_eq!(
        snapshot_count(direct, mount, || Some(b"not a plist".to_vec())),
        None
    );
}

#[test]
fn a_snapshot_without_a_name_makes_the_count_unknown() {
    let mount = Path::new("/Volumes/test volume");
    let grouped = b"Snapshots for volume group containing disk /Volumes/test volume:\n";
    let per_volume = xml("<dict><key>Snapshots</key><array>\
         <dict><key>Name</key><string></string></dict>\
         </array></dict>");
    assert_eq!(snapshot_count(grouped, mount, || Some(per_volume)), None);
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
    let entry = entry_at(dir.path()).unwrap();
    assert!(!entry.skip);
}

#[test]
fn native_temporary_volume_has_a_parseable_disk_identity() {
    let dir = tempfile::tempdir().unwrap();
    let local = volume(dir.path()).unwrap();
    let key = volume_key(&local);
    let info = checked(Command::new("/usr/sbin/diskutil").args(["info", "-plist", &local.device]))
        .unwrap();
    let (solid_state, protection) = disk_facts(&info, &local.device, local.apfs).unwrap();
    let facts = volume_at(dir.path()).unwrap();
    assert_eq!(
        facts.volume,
        Some(VolumeId::Darwin {
            device: local.device,
            mount: local.mount,
        })
    );
    // the cached medium agrees with an independent diskutil read, and the cache returns the same
    // facts on a second read.
    assert_eq!(medium_at(dir.path()), Some(solid_state.clone()));
    assert_eq!(facts.solid_state, solid_state);
    assert_eq!(facts.protection, protection);
    assert_eq!(volume_at(dir.path()), Some(facts));
    // the second read and the medium came from the cache: each tier ran once for the volume, and a
    // volume whose details are known starts no job.
    assert!(detail_jobs(&[dir.path().to_path_buf(), dir.path().join("missing")]).is_empty());
    assert_eq!(CACHE.probes(&key), (1, 1));
}
