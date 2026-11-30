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
