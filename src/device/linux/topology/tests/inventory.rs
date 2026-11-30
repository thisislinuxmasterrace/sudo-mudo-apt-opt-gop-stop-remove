use super::*;

#[test]
fn missing_required_sysfs_links_and_unreadable_btrfs_inventory_are_gaps() {
    let fixture = Fixture::new();
    let disk = fixture.add("sdb", "8:16");
    let holders = disk.join("holders");
    fs::remove_dir(&holders).unwrap();
    let inventory = fixture.root().join("fs/btrfs");
    fs::create_dir_all(inventory.parent().unwrap()).unwrap();
    fs::write(&inventory, b"not a directory").unwrap();

    let graph = fixture.graph("8:16", b"");
    assert!(graph.gaps.contains(&Gap::Sysfs(holders)));
    assert!(graph.gaps.contains(&Gap::Sysfs(inventory)));
}

#[test]
fn btrfs_inventory_requires_uuid_shape_and_hex_digits() {
    assert!(filesystems::is_uuid("01234567-89ab-cdef-0123-456789ABCDEF"));
    assert!(!filesystems::is_uuid("01234567-89ab-cdef-0123-456789ABCDE"));
    assert!(!filesystems::is_uuid(
        "01234567_89ab-cdef-0123-456789ABCDEF"
    ));
    assert!(!filesystems::is_uuid(
        "0123456g-89ab-cdef-0123-456789ABCDEF"
    ));
}

#[test]
fn unresolved_mounts_keep_gaps_only_when_a_block_source_is_expected() {
    let fixture = Fixture::new();
    fixture.add("disk", "8:0");
    let mounts = b"30 2 8:0 / /bcache rw - bcachefs /dev/disk:/dev/unknown rw\n\
        31 2 9:99 / /absent rw - ext4 /dev/unknown rw\n\
        32 2 0:77 / /memory rw - tmpfs tmpfs rw\n";
    let graph = fixture.graph("8:0", mounts);

    assert!(graph.nodes[&block("8:0")].mounts.is_empty());
    assert!(graph.gaps.contains(&Gap::MountSource("/bcache".into())));
    assert!(graph.gaps.contains(&Gap::MountSource("/absent".into())));
    assert!(!graph.gaps.contains(&Gap::MountSource("/memory".into())));
}
