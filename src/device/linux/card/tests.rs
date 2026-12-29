use std::path::PathBuf;
use std::time::Duration;

use super::super::partitions::Partition;
use super::*;
use crate::ui::stream::{ColorChoice, Env, Output};

fn text(lines: &[Line]) -> String {
    let env = Env {
        utf8_locale: true,
        ..Env::default()
    };
    crate::card::render(lines, &Output::decide(ColorChoice::Never, &env, true, None))
}

/// a device whose sysfs directory is a temporary one, so no real disk is read.
struct Fixture {
    _sys: tempfile::TempDir,
    target: Target,
}

/// `sdb1` is a partition of `sdb`; every other name in these tests is a whole disk.
fn fixture(name: &str, partition: bool, identity: Option<(&str, &str)>) -> Fixture {
    let sys = tempfile::tempdir().unwrap();
    let disk_name = if partition { "sdb" } else { name };
    let disk = sys.path().join(disk_name);
    std::fs::create_dir_all(disk.join("device")).unwrap();
    if let Some((model, serial)) = identity {
        std::fs::write(disk.join("device/model"), format!("{model}\n")).unwrap();
        std::fs::write(disk.join("device/serial"), format!("{serial}\n")).unwrap();
    }
    let dir = if partition { disk.join(name) } else { disk };
    let target = Target {
        shown: PathBuf::from(format!("/dev/{name}")),
        typed: format!("/dev/{name}"),
        path: PathBuf::from(format!("/dev/{name}")),
        name: name.to_owned(),
        sys: dir,
        partition,
        rdev: 0,
    };
    Fixture { _sys: sys, target }
}

/// a clean 1 gib disk with this report of its medium.
fn medium(rotational: Rotational, untrusted: Option<&'static str>) -> Facts {
    let mut facts = Facts::fixture();
    facts.rotational = rotational;
    facts.untrusted = untrusted;
    facts
}

fn two_partitions() -> Facts {
    let mut facts = Facts::fixture();
    facts.size = 2 << 40;
    facts.partitions = vec![
        Partition {
            name: "sdb1".to_owned(),
            bytes: 0..1 << 40,
        },
        Partition {
            name: "sdb2".to_owned(),
            bytes: 1 << 40..2 << 40,
        },
    ];
    facts
}

#[test]
fn a_hard_disk_card_has_its_facts_verdict_advice_and_not_checked() {
    let disk = fixture("sdb", false, Some(("WDC WD20EZRZ", "WD-1234")));
    let facts = two_partitions();
    let device = Device::new(&disk.target, &facts);
    assert_eq!(
        text(&lines(std::slice::from_ref(&device), Notes::default())),
        "  /dev/sdb  whole disk, 2.0 tib\n\
         \x20   · model WDC WD20EZRZ, serial WD-1234\n\
         \x20   · 2 partitions, none mounted\n\
         \n\
         \x20 · overwrite writes in place: reported rotational\n\
         \x20 to erase a whole disk, check the device name first, then:\n\
         \x20   → nwipe, or boot shredos (it runs nwipe) to erase the system disk\n\
         \x20 none of these is run from here; each destroys everything on the whole drive and cannot be undone.\n\
         \x20 blkdiscard and trim are not an erase.\n\
         \x20 not checked: spare and remapped blocks, hidden areas (hpa, dco), backup tools\n"
    );
    assert_eq!(
        device.question(),
        "erase 1 whole disk (2.0 tib)? type /dev/sdb to confirm [?]:"
    );
    assert_eq!(
        text(&[device.erased(Duration::from_millis(400))]),
        "erased /dev/sdb (whole disk, 2.0 tib)\n"
    );
    // the time the write took, and only the first word in color.
    let env = Env {
        utf8_locale: true,
        ..Env::default()
    };
    assert_eq!(
        crate::card::render(
            &[device.erased(Duration::from_secs(4 * 3600 + 7 * 60))],
            &Output::decide(ColorChoice::Always, &env, true, None)
        ),
        "\x1b[32merased\x1b[0m /dev/sdb (whole disk, 2.0 tib) in 4 h 7 min\n"
    );
}

#[test]
fn an_nvme_drive_gets_the_read_only_check_of_its_controller() {
    let drive = fixture("nvme0n1", false, None);
    let facts = medium(Rotational::No, None);
    let device = Device::new(&drive.target, &facts);
    let card = text(&lines(std::slice::from_ref(&device), Notes::default()));
    assert!(
        card.contains("  ! overwrite may miss old blocks: ssd (nvme0n1)\n"),
        "{card}"
    );
    assert!(
        card.contains(
            "    → nvme ssd: the drive's sanitize or format erases data. this command only checks support:\n      sudo nvme id-ctrl /dev/nvme0\n"
        ),
        "{card}"
    );
    assert!(!card.contains("hdparm"), "{card}");
    // nothing about the identity is printed when sysfs does not know it.
    assert!(!card.contains("model"), "{card}");
    // the namespace's own `device` holds the controller's model and serial.
    let known = fixture("nvme0n1", false, Some(("Samsung SSD 980", "S64DNX0R")));
    let card = text(&lines(
        &[Device::new(&known.target, &facts)],
        Notes::default(),
    ));
    assert!(
        card.contains("    · model Samsung SSD 980, serial S64DNX0R\n"),
        "{card}"
    );
}

#[test]
fn a_scsi_disk_without_a_serial_file_takes_the_unit_serial_number_page() {
    let disk = fixture("sdb", false, None);
    let device = disk.target.disk_dir().join("device");
    std::fs::write(device.join("model"), "MUDO HDD\n").unwrap();
    let mut page = vec![0x00, 0x80, 0x00, 12];
    page.extend_from_slice(b"  WD-WCC4M12");
    std::fs::write(device.join("vpd_pg80"), &page).unwrap();
    let facts = Facts::fixture();
    let card = text(&lines(
        &[Device::new(&disk.target, &facts)],
        Notes::default(),
    ));
    assert!(
        card.contains("    · model MUDO HDD, serial WD-WCC4M12\n"),
        "{card}"
    );
}

#[test]
fn a_unit_serial_number_page_is_read_only_when_it_is_one() {
    assert_eq!(
        unit_serial(b"\x00\x80\x00\x06ABC123"),
        Some("ABC123".to_owned())
    );
    assert_eq!(
        unit_serial(b"\x00\x80\x00\x08 XY9\0\0\0\0"),
        Some("XY9".to_owned())
    );
    // another page, a length past the end, an empty or binary serial.
    assert_eq!(unit_serial(b"\x00\x83\x00\x06ABC123"), None);
    assert_eq!(unit_serial(b"\x00\x80\x00\x09ABC123"), None);
    assert_eq!(unit_serial(b"\x00\x80\x00\x04    "), None);
    assert_eq!(unit_serial(b"\x00\x80\x00\x02\x01\x02"), None);
    assert_eq!(unit_serial(b"\x00\x80"), None);
}

#[test]
fn a_sata_ssd_gets_the_hdparm_look_and_a_usb_disk_does_not() {
    let disk = fixture("sdc", false, None);
    let ssd = medium(Rotational::No, None);
    let card = text(&lines(&[Device::new(&disk.target, &ssd)], Notes::default()));
    assert!(
        card.contains("      look first: sudo hdparm -I /dev/sdc\n"),
        "{card}"
    );
    let usb = medium(Rotational::No, Some("usb transport"));
    assert_eq!(hints(&disk.target, &usb), Hints::default());
    let untrusted = medium(Rotational::Reported, Some("usb transport"));
    let card = text(&lines(
        &[Device::new(&disk.target, &untrusted)],
        Notes::default(),
    ));
    assert!(card.contains(
        "  ? cannot tell if overwrite reaches old blocks: the reported type cannot be trusted (usb transport)\n"
    ), "{card}");
    let unknown = medium(Rotational::Other("x".to_owned()), None);
    assert_eq!(
        Device::new(&disk.target, &unknown).verdict(),
        (
            Glyph::Unknown,
            "cannot tell if overwrite reaches old blocks: sdc does not report its disk type"
                .to_owned()
        )
    );
}

#[test]
fn a_partition_names_its_disk_and_the_question_names_a_partition() {
    let part = fixture("sdb1", true, None);
    let facts = Facts::fixture();
    let device = Device::new(&part.target, &facts);
    let card = text(&lines(std::slice::from_ref(&device), Notes::default()));
    assert!(
        card.starts_with("  /dev/sdb1  partition of /dev/sdb, 1.0 gib\n\n"),
        "{card}"
    );
    // every way the advice names takes the whole drive, not only this partition.
    assert!(
        card.contains(
            "  none of these is run from here; each destroys everything on the whole drive, other partitions included, and cannot be undone.\n"
        ),
        "{card}"
    );
    let details = text(&depth(std::slice::from_ref(&device)));
    assert!(
        details.contains(
            "    → a partition: firmware commands erase the whole drive, including other partitions; never put a partition path into one\n"
        ),
        "{details}"
    );
    assert_eq!(
        device.question(),
        "erase 1 partition (1.0 gib)? type /dev/sdb1 to confirm [?]:"
    );
    assert_eq!(
        text(&[device.erased(Duration::from_secs(11))]),
        "erased /dev/sdb1 (partition of /dev/sdb, 1.0 gib) in 11 s\n"
    );
}

#[test]
fn only_a_refused_whole_disk_adds_to_the_advice_after_the_refusals() {
    let facts = medium(Rotational::No, None);
    let part = fixture("sdb1", true, None);
    assert_eq!(refusal_hints(&part.target, &facts), None);
    let disk = fixture("sdb", false, None);
    assert_eq!(
        refusal_hints(&disk.target, &facts),
        Some(Hints {
            sata_ssd: Some("/dev/sdb".to_owned()),
            ..Hints::default()
        })
    );
}

#[test]
fn a_link_shows_where_it_resolved_and_the_question_takes_it_as_typed() {
    let mut disk = fixture("sdb", false, None);
    disk.target.shown = PathBuf::from("/dev/disk/by-id/ata-x");
    disk.target.typed = "/dev/disk/by-id/ata-x".to_owned();
    let facts = Facts::fixture();
    let device = Device::new(&disk.target, &facts);
    let card = text(&lines(std::slice::from_ref(&device), Notes::default()));
    assert!(
        card.starts_with(
            "  /dev/disk/by-id/ata-x  whole disk, 1.0 gib\n    · resolved to /dev/sdb\n    · no partitions\n"
        ),
        "{card}"
    );
    assert!(
        device
            .question()
            .ends_with("type /dev/disk/by-id/ata-x to confirm [?]:")
    );
}

#[test]
fn the_notes_end_the_card() {
    let disk = fixture("sdb", false, None);
    let facts = Facts::fixture();
    let devices = [Device::new(&disk.target, &facts)];
    let card = text(&lines(
        &devices,
        Notes {
            log_not_written: true,
            yes: true,
        },
    ));
    assert!(card.ends_with(
        "backup tools\n  --log is not written in a dry run\n  -y does not skip the question: a device is erased only after its path is typed\n"
    ), "{card}");
}

#[test]
fn the_details_list_every_fact_and_the_drives_own_commands() {
    let disk = fixture("sdb", false, None);
    let mut facts = two_partitions();
    facts.mounts = vec![("sdb1".to_owned(), PathBuf::from("/mnt/fixture"))];
    let devices = [Device::new(&disk.target, &facts)];
    let details = text(&depth(&devices));
    for line in [
        "  details\n",
        "    /dev/sdb  whole disk, 2.0 tib\n",
        "      · 2 partitions, 1 mounted\n",
        "      · logical block 512 bytes\n",
        "      · media: reported rotational (queue/rotational is 1)\n",
        "      · /dev/sdb1: 1.0 tib, mounted at /mnt/fixture\n",
        "      · /dev/sdb2: 1.0 tib, not mounted\n",
        "    → what reaches old blocks: one pass of random data",
        "/dev/<namespace>",
        "  not checked: spare and remapped blocks",
    ] {
        assert!(details.contains(line), "{line:?} in {details}");
    }
    assert!(!details.contains("may keep blocks"), "{details}");
    let flash = medium(Rotational::No, None);
    let details = text(&depth(&[Device::new(&disk.target, &flash)]));
    assert!(
        details.contains(
            "      · flash or unknown media may keep blocks that an overwrite cannot reach\n"
        ),
        "{details}"
    );
    assert!(details.contains("media: not known to be a hard disk (queue/rotational is 0)"));
}

#[test]
fn multi_device_mounts_limit_what_the_card_and_details_can_claim() {
    let disk = fixture("sdb", false, None);
    for kind in ["btrfs", "bcachefs", "zfs"] {
        let mut facts = two_partitions();
        facts.multi_device_fs = Some((kind.to_owned(), "/pool".into()));
        for visible in [0, 1] {
            if visible == 1 {
                facts.mounts.push(("sdb1".to_owned(), "/mnt/data".into()));
            }
            let devices = [Device::new(&disk.target, &facts)];
            let card = text(&lines(&devices, Notes::default()));
            let details = text(&depth(&devices));
            assert!(card.contains(&format!("{visible} shown as mounted")));
            assert!(card.contains("mount table may omit members"));
            assert!(!card.contains("none mounted"));
            assert!(!details.contains("not mounted"));
            assert!(details.contains("/dev/sdb2: 1.0 tib, mount status unknown"));
            if visible == 1 {
                assert!(details.contains("/dev/sdb1: 1.0 tib, mounted at /mnt/data"));
            }
        }
    }
}

#[test]
fn several_devices_share_the_advice_and_list_the_worse_verdict_first() {
    let first = fixture("sdb", false, None);
    let second = fixture("nvme1n1", false, None);
    let rotating = Facts::fixture();
    let flash = medium(Rotational::No, None);
    let devices = [
        Device::new(&first.target, &rotating),
        Device::new(&second.target, &flash),
    ];
    let card = text(&lines(&devices, Notes::default()));
    let warn = card.find("  ! overwrite may miss").unwrap();
    let fact = card.find("  · overwrite writes in place").unwrap();
    assert!(warn < fact, "{card}");
    assert_eq!(card.matches("to erase a whole disk").count(), 1, "{card}");
    assert!(card.contains("sudo nvme id-ctrl /dev/nvme1\n"), "{card}");
}

#[test]
fn nvme_namespaces_are_on_their_controller() {
    assert_eq!(nvme_controller("nvme0n1").as_deref(), Some("nvme0"));
    assert_eq!(nvme_controller("nvme12n1").as_deref(), Some("nvme12"));
    assert_eq!(nvme_controller("sdb"), None);
}
