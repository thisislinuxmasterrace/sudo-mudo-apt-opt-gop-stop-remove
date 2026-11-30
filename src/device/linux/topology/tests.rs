use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::symlink;

use proptest::prelude::*;

use super::*;

struct Fixture(tempfile::TempDir);

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("dev/block")).unwrap();
        Self(root)
    }

    fn root(&self) -> &Path {
        self.0.path()
    }

    fn add(&self, name: &str, id: &str) -> PathBuf {
        let dir = self.root().join("devices").join(name);
        for entry in ["holders", "slaves"] {
            fs::create_dir_all(dir.join(entry)).unwrap();
        }
        fs::write(dir.join("dev"), format!("{id}\n")).unwrap();
        symlink(&dir, self.root().join("dev/block").join(id)).unwrap();
        dir
    }

    fn partition(&self, disk: &str, label: &str, id: &str, number: u32) -> PathBuf {
        let dir = self.add(&format!("{disk}/{label}"), id);
        fs::remove_dir(dir.join("slaves")).unwrap();
        fs::write(dir.join("partition"), format!("{number}\n")).unwrap();
        fs::write(dir.join("start"), "2048\n").unwrap();
        dir
    }

    fn mapper(&self, name: &str, id: &str, uuid: &str) -> PathBuf {
        let dir = self.add(name, id);
        fs::create_dir(dir.join("dm")).unwrap();
        fs::write(dir.join("dm/uuid"), format!("{uuid}\n")).unwrap();
        dir
    }

    fn graph(&self, target: &str, mounts: &[u8]) -> Topology {
        Topology::read(number(target), self.root(), Some(mounts)).unwrap()
    }
}

fn number(text: &str) -> DeviceNumber {
    DeviceNumber::parse(text).unwrap()
}

fn block(text: &str) -> NodeId {
    NodeId::Block(number(text))
}

#[test]
fn resolves_partition_and_device_mapper_edges_without_following_siblings() {
    let fixture = Fixture::new();
    fixture.add("disk", "8:0");
    let first = fixture.partition("disk", "disk1", "8:1", 1);
    fixture.partition("disk", "disk2", "8:2", 2);
    let crypt = fixture.mapper("dm-0", "253:0", "CRYPT-LUKS2-test");
    let lvm = fixture.mapper("dm-1", "253:1", "LVM-a");
    let other = fixture.mapper("dm-2", "253:2", "mpath-x");
    fixture.mapper("dm-3", "253:3", "");
    symlink(&crypt, first.join("holders/dm-0")).unwrap();
    symlink(&first, crypt.join("slaves/disk1")).unwrap();
    symlink(&crypt, lvm.join("slaves/dm-0")).unwrap();
    symlink(&other, lvm.join("holders/dm-2")).unwrap();
    let mounts = b"30 2 8:2 / /sibling rw - ext4 /dev/disk2 rw\n\
        31 2 253:1 / /logical rw - ext4 /dev/mapper/test rw\n\
        32 2 253:1 / /alias\\040mount ro - ext4 /dev/dm-1 ro\n\
        33 2 253:2 / /other rw - ext4 /dev/dm-2 rw\n\
        34 2 8:0 / /raw rw - ext4 /dev/disk rw\n";
    let graph = fixture.graph("8:1", mounts);
    assert_eq!(
        graph.nodes[&block("8:1")].kind,
        NodeKind::Partition {
            parent: Some(number("8:0")),
            number: Some(1),
            start_sector: Some(2048),
        }
    );
    assert_eq!(
        graph.nodes[&block("253:0")].kind,
        NodeKind::Mapper(MapperKind::Crypt)
    );
    assert_eq!(
        graph.nodes[&block("253:1")].kind,
        NodeKind::Mapper(MapperKind::Lvm)
    );
    assert_eq!(
        graph.nodes[&block("253:2")].kind,
        NodeKind::Mapper(MapperKind::Other)
    );
    assert_eq!(
        graph.nodes[&block("253:3")].kind,
        NodeKind::Mapper(MapperKind::Unknown)
    );
    assert_eq!(graph.links[&block("8:1")].len(), 1);
    assert_eq!(
        graph.backing_devices(&block("253:1")),
        [number("8:0"), number("253:0"), number("253:1")].into()
    );
    assert_eq!(
        graph.indirect_mount_points(),
        ["/alias mount", "/logical", "/other", "/raw"]
            .map(Path::new)
            .into()
    );
    assert!(!graph.reaches_multi_device_filesystem());
    let disk = fixture.graph("8:0", mounts);
    assert_eq!(
        disk.indirect_mount_points(),
        ["/alias mount", "/logical", "/other", "/sibling"]
            .map(Path::new)
            .into()
    );
    assert!(disk.gaps.is_empty());
}

#[test]
fn reaches_an_md_mount_from_both_members_and_handles_graph_cycles() {
    let fixture = Fixture::new();
    let left = fixture.add("left", "8:0");
    let right = fixture.add("right", "8:16");
    let md = fixture.add("md0", "9:0");
    fs::create_dir(md.join("md")).unwrap();
    symlink(&left, md.join("slaves/left")).unwrap();
    symlink(&right, md.join("slaves/right")).unwrap();
    // a topology race can yield observations that would not coexist in a stable kernel graph.
    symlink(&left, md.join("holders/left")).unwrap();
    let mounts = b"30 2 9:0 / /mirror rw - ext4 /dev/md0 rw\n";
    for device in ["8:0", "8:16"] {
        let graph = fixture.graph(device, mounts);
        assert_eq!(graph.nodes[&block("9:0")].kind, NodeKind::Md);
        assert_eq!(graph.indirect_mount_points(), [Path::new("/mirror")].into());
    }
}

#[test]
fn pairs_a_loop_with_the_filesystem_of_its_backing_file() {
    let fixture = Fixture::new();
    let file = fixture.root().join("image with spaces");
    fs::write(&file, b"fixture").unwrap();
    let backing = DeviceNumber::from_dev(fs::metadata(&file).unwrap().dev());
    let backing_id = format!("{}:{}", backing.major, backing.minor);
    fixture.add("disk", &backing_id);
    let loop_id = if backing_id == "7:0" { "7:1" } else { "7:0" };
    let loop_sysfs = fixture.add("loop0", loop_id);
    fs::create_dir(loop_sysfs.join("loop")).unwrap();
    let bytes = [file.as_os_str().as_bytes(), b"\n"].concat();
    fs::write(loop_sysfs.join("loop/backing_file"), bytes).unwrap();
    let mounts = format!("30 2 {loop_id} / /loop-mount rw - ext4 /dev/loop0 rw\n");
    let graph = fixture.graph(&backing_id, mounts.as_bytes());
    assert_eq!(
        graph.nodes[&block(loop_id)].kind,
        NodeKind::Loop {
            backing: Some(file.clone())
        }
    );
    assert!(graph.links[&block(&backing_id)].contains(&Link {
        consumer: block(loop_id),
        kind: LinkKind::FileBacking,
    }));
    assert_eq!(
        graph.indirect_mount_points(),
        [Path::new("/loop-mount")].into()
    );
    fs::remove_file(&file).unwrap();
    let graph = fixture.graph(&backing_id, mounts.as_bytes());
    assert!(graph.indirect_mount_points().is_empty());
    assert!(graph.gaps.contains(&Gap::BackingFile(file)));
}

#[test]
fn links_zfs_file_vdevs_and_marks_unresolved_membership() {
    let fixture = Fixture::new();
    let file = fixture.root().join("zfs image");
    fs::write(&file, b"fixture").unwrap();
    let backing = DeviceNumber::from_dev(fs::metadata(&file).unwrap().dev());
    let id = format!("{}:{}", backing.major, backing.minor);
    fixture.add("disk", &id);
    let mut graph = fixture.graph(&id, b"");
    let pool = NodeId::Zfs("tank".to_owned());
    let unresolved = PathBuf::from("8281735661");
    let vdevs = [file, unresolved.clone()]
        .map(|name| Vdev {
            name,
            parents: vec!["mirror-0".to_owned()],
        })
        .to_vec();
    graph.nodes.insert(
        pool.clone(),
        Node::new("tank".to_owned(), NodeKind::Zfs { vdevs }),
    );
    let table = b"30 2 0:24 / /tank rw - zfs tank/data rw\n\
        31 2 0:25 / /other rw - bcachefs /dev/other:/dev/disk rw\n";
    graph.attach_mounts(&mountinfo::parse(table).unwrap());
    graph.attach_zfs_vdevs(Some(table));
    assert!(graph.links[&block(&id)].contains(&Link {
        consumer: pool,
        kind: LinkKind::ZfsVdev,
    }));
    assert_eq!(graph.indirect_mount_points(), [Path::new("/tank")].into());
    assert!(graph.reaches_multi_device_filesystem());
    assert!(graph.gaps.contains(&Gap::ZfsVdev(unresolved)));
    assert!(graph.gaps.contains(&Gap::MountSource("/other".into())));
}

#[test]
fn a_btrfs_mount_on_one_member_is_visible_from_the_other() {
    let fixture = Fixture::new();
    let left = fixture.add("left", "8:0");
    let right = fixture.add("right", "8:16");
    fixture.add("unrelated", "8:32");
    let uuid = "01234567-89ab-cdef-0123-456789abcdef";
    let fsid = fixture.root().join("fs/btrfs").join(uuid);
    fs::create_dir_all(fsid.join("devices")).unwrap();
    fs::create_dir_all(fsid.join("devinfo/1")).unwrap();
    fs::create_dir_all(fsid.join("devinfo/2")).unwrap();
    symlink(left, fsid.join("devices/left")).unwrap();
    symlink(right, fsid.join("devices/right")).unwrap();
    let mounts = b"30 2 8:0 / /btrfs rw - btrfs /dev/left rw\n";
    let graph = fixture.graph("8:16", mounts);
    let group = NodeId::Btrfs(uuid.to_owned());
    assert_eq!(
        graph.nodes[&group].kind,
        NodeKind::Btrfs {
            members: [number("8:0"), number("8:16")].into()
        }
    );
    assert_eq!(graph.indirect_mount_points(), [Path::new("/btrfs")].into());
    assert!(graph.reaches_multi_device_filesystem());
    assert!(graph.gaps.is_empty());
    assert_eq!(
        graph.backing_devices(&group),
        [number("8:0"), number("8:16")].into()
    );
    assert!(
        !fixture
            .graph("8:32", mounts)
            .reaches_multi_device_filesystem()
    );
    fs::remove_file(fsid.join("devices/right")).unwrap();
    let graph = fixture.graph("8:16", mounts);
    assert!(!graph.reaches_multi_device_filesystem());
    assert!(graph.gaps.contains(&Gap::BtrfsMember(fsid.join("devinfo"))));
}

#[test]
fn malformed_tables_and_dangling_links_keep_read_gaps() {
    let fixture = Fixture::new();
    let root = fixture.add("root", "8:0");
    let vanished = fixture.add("gone", "8:16");
    fs::remove_file(fixture.root().join("dev/block/8:16")).unwrap();
    symlink(vanished, root.join("holders/gone")).unwrap();
    symlink(
        fixture.root().join("missing"),
        root.join("holders/vanished"),
    )
    .unwrap();
    let graph = fixture.graph("8:0", b"incomplete mountinfo");
    assert!(graph.gaps.contains(&Gap::MountTable));
    assert!(graph.gaps.contains(&Gap::MissingBlock(number("8:16"))));
    assert!(
        graph
            .gaps
            .contains(&Gap::Sysfs(root.join("holders/vanished/dev")))
    );
    assert!(graph.indirect_mount_points().is_empty());
    assert_eq!(
        Topology::resolve(fixture.root()).unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
}

#[test]
fn device_number_and_backing_file_parsers_round_trip() {
    for i in 0_u32..1024 {
        let major = i.wrapping_mul(577_215_665);
        let minor = i.wrapping_mul(997_451_321);
        assert_eq!(
            DeviceNumber::parse(&format!("{major}:{minor}\n")),
            Some(DeviceNumber { major, minor })
        );
        let path = [
            b"/file ".as_slice(),
            &i.to_le_bytes()
                .map(|byte| if byte == 0 { b'\n' } else { byte }),
            b" \r",
        ]
        .concat();
        let bytes = [path.as_slice(), b"\n"].concat();
        assert_eq!(
            sysfs::backing_path(bytes).unwrap().as_os_str().as_bytes(),
            path
        );
    }
    for invalid in [
        "",
        "8",
        "8::1",
        ":1",
        "+8:0",
        "8:4294967296",
        "8: 1",
        "non-ascii:☃",
    ] {
        assert_eq!(DeviceNumber::parse(invalid), None, "{invalid}");
    }
    for invalid in [
        b"relative\n".as_slice(),
        b"/no newline",
        b"/gone (deleted)\n",
        b"/nul\0\n",
    ] {
        assert_eq!(sysfs::backing_path(invalid.to_vec()), None);
    }
}

#[test]
fn zpool_parser_keeps_group_classes_and_unresolvable_names() {
    let output = b"  pool: tank\n  state: DEGRADED\nconfig:\n\n\
        \tNAME                   STATE     READ WRITE CKSUM\n\
        \ttank                   DEGRADED     0     0     0\n\
        \t  mirror-0             DEGRADED     0     0     0\n\
        \t    /dev/one  two      ONLINE       0     0     0\n\
        \t    7913276829222      UNAVAIL      0     0     0  was /dev/gone\n\
        \tlogs\n\
        \t  /dev/log             ONLINE       0     0     0\n\
        \tspares\n\
        \t  /dev/spare           AVAIL\n\nerrors: no known data errors\n\
        \n  pool: backup\nconfig:\n\n\
        \tNAME                   STATE     READ WRITE CKSUM\n\
        \tbackup                 ONLINE       0     0     0\n\
        \t  /disk/backup         ONLINE       0     0     0\n\nerrors: no known data errors\n";
    let pools = filesystems::parse_zpool(output).unwrap();
    let vdev = |name: &str, parents: &[&str]| Vdev {
        name: name.into(),
        parents: parents.iter().map(|parent| (*parent).to_owned()).collect(),
    };
    assert_eq!(
        pools["tank"],
        [
            vdev("/dev/one  two", &["mirror-0"]),
            vdev("7913276829222", &["mirror-0"]),
            vdev("/dev/log", &["logs"]),
            vdev("/dev/spare", &["spares"]),
        ]
    );
    assert_eq!(pools["backup"], [vdev("/disk/backup", &[])]);
    assert!(
        filesystems::parse_zpool(b"no pools available\n")
            .unwrap()
            .is_empty()
    );
    assert!(filesystems::parse_zpool(b"pool: truncated\nconfig:\nNAME").is_none());
}

#[test]
fn zpool_path_parser_preserves_spaces_and_arbitrary_bytes() {
    let start = b"pool: tank\nconfig:\n\n\tNAME STATE READ WRITE CKSUM\n\ttank ONLINE 0 0 0\n\t  ";
    let end = b"  ONLINE 0 0 0\n\nerrors: no known data errors\n";
    for byte in 1..=255 {
        if byte == b'\n' {
            continue;
        }
        let name = [b"/mnt/a ".as_slice(), &[byte], b" b"].concat();
        let table = [start.as_slice(), &name, end].concat();
        let pools = filesystems::parse_zpool(&table).unwrap();
        assert_eq!(pools["tank"][0].name.as_os_str().as_bytes(), name);
    }
}

#[test]
fn zpool_keeps_ambiguous_state_columns_unknown() {
    let table = b"pool: tank\nconfig:\n\tNAME STATE READ WRITE CKSUM\n\
        \ttank ONLINE 0 0 0\n\t  /mnt/a ONLINE 1 2 3 image ONLINE 0 0 0\n\
        errors: no known data errors\n";
    assert!(filesystems::parse_zpool(table).is_none());
}

proptest! {
    #[test]
    fn zpool_round_trips_mirror_leaves(
        pool in "[a-z]{1,12}",
        leaves in proptest::collection::vec(
            proptest::collection::vec(
                (1_u8..=255).prop_filter("no row separators or state tokens", |byte| {
                    *byte != b'\n' && !byte.is_ascii_uppercase()
                }),
                0..24,
            ),
            1..8,
        ),
        reads in any::<u16>(),
        tabs in any::<bool>(),
    ) {
        let indent = if tabs { "\t" } else { "        " };
        let mut output = format!(
            "pool: {pool}\nconfig:\n\n{indent}NAME STATE READ WRITE CKSUM\n{indent}{pool} ONLINE 0 0 0\n{indent}  mirror-0 ONLINE 0 0 0\n"
        ).into_bytes();
        let mut expected = Vec::new();
        for (index, bytes) in leaves.iter().enumerate() {
            let mut name = format!("/mnt/disk-{index} ").into_bytes();
            name.extend(bytes);
            name.extend_from_slice(b" image");
            output.extend_from_slice(indent.as_bytes());
            output.extend_from_slice(b"    ");
            output.extend_from_slice(&name);
            output.extend_from_slice(format!(" ONLINE {reads} 0 0\n").as_bytes());
            expected.push(Vdev {
                name: std::ffi::OsString::from_vec(name).into(),
                parents: vec!["mirror-0".to_owned()],
            });
        }
        output.extend_from_slice(b"errors: no known data errors\n");
        let pools = filesystems::parse_zpool(&output);
        prop_assert_eq!(pools, Some([(pool, expected)].into_iter().collect()));
    }

    #[test]
    fn zpool_rejects_malformed_leaf_rows(
        pool in "[a-z]{1,12}",
        path in "/dev/[a-z0-9]{1,16}",
        invalid in "[a-z]{1,16}",
    ) {
        let header = format!("pool: {pool}\nconfig:\n\tNAME STATE READ WRITE CKSUM\n\t{pool} ONLINE 0 0 0\n");
        for row in [
            format!("\t  {path} ONLINE 0 {invalid} 0"),
            format!("\t  {path} ONLINE 0 0"),
            format!("\t  {path}\0 ONLINE 0 0 0"),
            format!("\t{path} ONLINE 0 0 0"),
        ] {
            prop_assert_eq!(filesystems::parse_zpool(format!("{header}{row}\n").as_bytes()), None);
        }
    }
}

#[test]
#[ignore = "requires the disposable kvm fixtures from tests/device-topology/guest.sh"]
fn resolves_native_guest_stack() {
    fn inspect(path: &str) -> Topology {
        Topology::resolve(Path::new(path)).unwrap()
    }

    fn named(graph: &Topology, path: &str) -> DeviceNumber {
        let id = DeviceNumber::from_block_node(Path::new(path)).unwrap();
        assert!(graph.nodes.contains_key(&NodeId::Block(id)));
        id
    }

    fn reaches(graph: &Topology, mount: &str) {
        assert!(
            graph.indirect_mount_points().contains(Path::new(mount)),
            "{mount} was not reached: {graph:#?}"
        );
    }

    let base = "/dev/disk/by-id/virtio-topology-fixture-";
    let disk = inspect(&format!("{base}a"));
    for mount in [
        "/mnt/topology/files",
        "/mnt/topology/loop",
        "/mnt/topology/lvm",
    ] {
        reaches(&disk, mount);
    }
    let backing = inspect(&format!("{base}a-part1"));
    assert!(
        !backing
            .indirect_mount_points()
            .contains(Path::new("/mnt/topology/lvm"))
    );
    reaches(&backing, "/mnt/topology/loop");
    assert!(backing.nodes.values().any(|node| node.kind
        == NodeKind::Loop {
            backing: Some("/mnt/topology/files/loop image".into()),
        }));
    let encrypted = inspect(&format!("{base}a-part2"));
    reaches(&encrypted, "/mnt/topology/lvm");
    let dm = named(&encrypted, "/dev/mapper/topology-crypt");
    let lv = named(&encrypted, "/dev/mudo_topology/data");
    assert_eq!(
        encrypted.nodes[&NodeId::Block(dm)].kind,
        NodeKind::Mapper(MapperKind::Crypt)
    );
    assert_eq!(
        encrypted.nodes[&NodeId::Block(lv)].kind,
        NodeKind::Mapper(MapperKind::Lvm)
    );
    for side in ["b", "c"] {
        let md = inspect(&format!("{base}{side}-part1"));
        reaches(&md, "/mnt/topology/md");
        let array = named(&md, "/dev/md/mudo-topology");
        assert_eq!(md.nodes[&NodeId::Block(array)].kind, NodeKind::Md);
        assert!(!md.reaches_multi_device_filesystem());

        let btrfs = inspect(&format!("{base}{side}-part2"));
        reaches(&btrfs, "/mnt/topology/btrfs");
        reaches(&btrfs, "/mnt/topology/btrfs-alias");
        assert!(btrfs.reaches_multi_device_filesystem());

        let zfs = inspect(&format!("{base}{side}-part3"));
        reaches(&zfs, "/mnt/topology/zfs");
        assert!(zfs.reaches_multi_device_filesystem());
        let pool = &zfs.nodes[&NodeId::Zfs("mudo_topology".to_owned())];
        let NodeKind::Zfs { vdevs } = &pool.kind else {
            panic!("expected a zfs pool");
        };
        assert_eq!(vdevs.len(), 2);
        assert!(vdevs.iter().all(|vdev| vdev.parents == ["mirror-0"]));
    }
}
