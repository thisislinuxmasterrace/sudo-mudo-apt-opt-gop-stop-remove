use super::*;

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
fn zpool_rejects_a_status_table_without_its_footer() {
    let table = b"pool: tank\nconfig:\n\tNAME STATE READ WRITE CKSUM\n\
        \ttank ONLINE 0 0 0\n\t  /dev/sdb ONLINE 0 0 0\n";
    assert!(filesystems::parse_zpool(table).is_none());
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

#[test]
fn zpool_aligns_tab_indents_to_eight_columns() {
    let table = concat!(
        "pool: tank\nconfig:\n\tNAME STATE READ WRITE CKSUM\n",
        "  \ttank ONLINE 0 0 0\n",
        "         mirror-0 ONLINE 0 0 0\n",
        "\t    /dev/one ONLINE 0 0 0\n",
        "            /dev/two ONLINE 0 0 0\n",
        "errors: no known data errors\n",
    );
    let pools = filesystems::parse_zpool(table.as_bytes()).unwrap();
    assert_eq!(pools["tank"].len(), 2);
    assert!(
        pools["tank"]
            .iter()
            .all(|leaf| leaf.parents == ["mirror-0"])
    );
}

#[test]
fn zpool_accepts_counterless_rows_only_for_supported_spare_states() {
    let start =
        b"pool: tank\nconfig:\n\tNAME STATE READ WRITE CKSUM\n\ttank ONLINE 0 0 0\n\tspares\n";
    let end = b"\nerrors: no known data errors\n";
    for (state, accepted) in [
        ("AVAIL", true),
        ("INUSE in use", true),
        ("AVAIL unexpected", false),
        ("INUSE unexpected", false),
        ("ONLINE in use", false),
        ("ONLINE 0junk 0 0", false),
    ] {
        let row = format!("\t  /dev/spare {state}");
        let table = [start.as_slice(), row.as_bytes(), end].concat();
        assert_eq!(
            filesystems::parse_zpool(&table).is_some(),
            accepted,
            "{state}"
        );
    }
}

#[test]
fn zpool_root_must_be_the_named_pool_and_cannot_be_a_group() {
    for (pool, root) in [
        ("tank", "root ONLINE 0 0 0"),
        ("logs", "logs"),
        ("bad pool", "bad pool ONLINE 0 0 0"),
    ] {
        let output = format!(
            "pool: {pool}\nconfig:\n\tNAME STATE READ WRITE CKSUM\n\t{root}\n\t  /dev/one ONLINE 0 0 0\nerrors: no known data errors\n"
        );
        assert!(filesystems::parse_zpool(output.as_bytes()).is_none());
    }
}

#[test]
fn zfs_inventory_uses_the_bounded_probe_for_each_independent_signal() {
    const CHILD: &str = "MUDO_TEST_ZPOOL_INVENTORY_CHILD";
    if std::env::var_os(CHILD).is_none() {
        use std::os::unix::fs::PermissionsExt;
        use std::process::Command;

        let bin = tempfile::tempdir().unwrap();
        // the tool is used only from a directory that nobody else can write to.
        fs::set_permissions(bin.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let zpool = bin.path().join("zpool");
        let script = r#"#!/bin/sh
test "$#" = 2 && test "$1" = status && test "$2" = -P || exit 90
test "$LC_ALL" = C && test -z "${ZPOOL_VDEV_NAME_GUID+x}" || exit 91
printf '%s\n' 'pool: tank' 'config:' 'NAME STATE READ WRITE CKSUM' \
    'tank ONLINE 0 0 0' '  /dev/fixture ONLINE 0 0 0' 'errors: no known data errors'
"#;
        fs::write(&zpool, script).unwrap();
        fs::set_permissions(&zpool, fs::Permissions::from_mode(0o700)).unwrap();
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "device::linux::topology::tests::zpool::zfs_inventory_uses_the_bounded_probe_for_each_independent_signal",
            ])
            .env(CHILD, "1")
            .env("MUDO_TEST_TOOL_DIR", bin.path())
            .env("LC_ALL", "en_US.UTF-8")
            .env("ZPOOL_VDEV_NAME_GUID", "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stdout}{stderr}");
        assert!(stdout.contains("1 passed; 0 failed"), "{stdout}{stderr}");
        return;
    }

    let fixture = Fixture::new();
    fixture.add("sdb", "8:16");
    let id = NodeId::Zfs("tank".to_owned());
    assert!(!fixture.graph("8:16", b"").nodes.contains_key(&id));

    let mount = b"30 2 0:25 / /tank rw - zfs tank rw\n";
    assert!(fixture.graph("8:16", mount).nodes.contains_key(&id));

    fs::create_dir_all(fixture.root().join("module/zfs")).unwrap();
    let graph = fixture.graph("8:16", b"");
    assert_eq!(
        graph.nodes[&id].kind,
        NodeKind::Zfs {
            vdevs: vec![Vdev {
                name: "/dev/fixture".into(),
                parents: Vec::new(),
            }],
        }
    );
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
            prop_assert_eq!(
                filesystems::parse_zpool(format!("{header}{row}\nerrors: no known data errors\n").as_bytes()),
                None
            );
        }
    }
}
