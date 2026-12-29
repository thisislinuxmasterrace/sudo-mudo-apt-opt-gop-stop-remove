//! a failed or incomplete row invalidates the count, even when the tool exited successfully.

use std::collections::BTreeMap;

fn uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

fn number(value: &str) -> Option<u64> {
    if !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse().ok()
}

/// read only the columns before `path`. a name can contain spaces and even column names.
fn btrfs_row(line: &str) -> Option<(u64, &str, &str)> {
    let columns: Vec<_> = line.split_ascii_whitespace().collect();
    let ["ID", id, "gen", generation, rest @ ..] = columns.as_slice() else {
        return None;
    };
    number(generation)?;
    let rest = if let ["parent", parent, tail @ ..] = rest {
        number(parent)?;
        tail
    } else {
        rest
    };
    let ["top", "level", level, first, a, second, b, "path", _, ..] = rest else {
        return None;
    };
    number(level)?;
    let (own, parent) = match (*first, *second) {
        ("parent_uuid", "uuid") => (*b, *a),
        ("uuid", "parent_uuid") => (*a, *b),
        _ => return None,
    };
    if !uuid(own) || (parent != "-" && !uuid(parent)) || own.eq_ignore_ascii_case(parent) {
        return None;
    }
    Some((number(id)?, own, parent))
}

pub(super) fn btrfs_count(id: u64, output: &str) -> Option<usize> {
    let mut rows = BTreeMap::new();
    for line in output.lines() {
        let (id, own, parent) = btrfs_row(line)?;
        if rows.insert(id, (own, parent)).is_some() {
            return None;
        }
    }
    let (source, _) = rows.get(&id)?;
    Some(
        rows.values()
            .filter(|(_, parent)| parent.eq_ignore_ascii_case(source))
            .count(),
    )
}

/// `zfs list -H -t snapshot -o name` prints one dataset@snapshot per line, or no lines.
pub(super) fn zfs_count(dataset: &str, snapshots: &str) -> Option<usize> {
    let mut count = 0;
    for line in snapshots.lines() {
        let (name, snapshot) = line.split_once('@')?;
        if name.split('/').any(|component| component.trim().is_empty())
            || name.starts_with('-')
            || snapshot.trim().is_empty()
            || snapshot.contains(['@', '/'])
            || line.contains('#')
            || line.chars().any(char::is_control)
        {
            return None;
        }
        if name == dataset {
            count += 1;
        }
    }
    Some(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
    const CHILD: &str = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";

    #[test]
    fn a_bad_btrfs_row_invalidates_the_entire_listing() {
        let live = format!("ID 256 gen 7 top level 5 parent_uuid - uuid {SOURCE} path live\n");
        let child = format!("ID 257 gen 8 top level 5 uuid {CHILD} parent_uuid");
        let valid = format!("{live}{child} {SOURCE} path snap one\n");
        assert_eq!(btrfs_count(256, &live), Some(0));
        assert_eq!(btrfs_count(256, &valid), Some(1));
        let named = format!("{live}{child} - path parent_uuid {SOURCE}\n");
        assert_eq!(btrfs_count(256, &named), Some(0));
        for bad in [
            "partial".to_owned(),
            live.clone(),
            child.clone(),
            format!("{child} 123 path snap"),
            format!("{child} {SOURCE} path"),
            format!("{child} {} path snap", "g".repeat(36)),
            format!("{child} {} path snap", "a".repeat(36)),
            format!("{child} {SOURCE} uuid {CHILD} path snap"),
            format!("ID 258 gen 1 top level 5 uuid {CHILD} path parent_uuid {SOURCE}"),
        ] {
            assert_eq!(btrfs_count(256, &format!("{live}{bad}")), None, "{bad}");
            assert_eq!(btrfs_count(256, &format!("{valid}{bad}")), None, "{bad}");
        }
        assert_eq!(
            btrfs_count(256, &live.replace(SOURCE, &"x".repeat(36))),
            None
        );
        assert_eq!(btrfs_count(256, ""), None);
    }

    #[test]
    fn empty_zfs_output_differs_from_a_partial_or_malformed_listing() {
        let dataset = "pool/home";
        assert_eq!(zfs_count(dataset, ""), Some(0));
        assert_eq!(zfs_count(dataset, "pool/home@day 1\n"), Some(1));
        for bad in [
            "",
            "partial",
            "pool/home",
            "pool/home@",
            "pool/home@ ",
            "@name",
            "pool/home@s@t",
            "pool/home@a/b",
            "pool//home@name",
            "pool/home@name\tstatus",
        ] {
            assert_eq!(zfs_count(dataset, &format!("{bad}\n")), None, "{bad}");
            let mixed = format!("pool/home@valid\n{bad}\n");
            assert_eq!(zfs_count(dataset, &mixed), None, "{mixed}");
        }
    }
}
