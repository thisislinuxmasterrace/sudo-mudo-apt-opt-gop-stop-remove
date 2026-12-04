use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::storage::mountinfo::Entry;

use super::{Gap, LinkKind, Node, NodeId, NodeKind, Topology, Vdev, sysfs};

pub(super) fn collect(sys: &Path, mounts: &[Entry], topology: &mut Topology) {
    collect_btrfs(&sys.join("fs/btrfs"), topology);
    if sys.join("module/zfs").exists() || mounts.iter().any(|mount| mount.fs_type == "zfs") {
        let pools = read_zfs();
        if let Some(pools) = pools {
            for (pool, vdevs) in pools {
                topology.nodes.insert(
                    NodeId::Zfs(pool.clone()),
                    Node::new(pool, NodeKind::Zfs { vdevs }),
                );
            }
        } else {
            topology.gaps.insert(Gap::ZfsInventory);
        }
    }
}

fn collect_btrfs(root: &Path, topology: &mut Topology) {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return,
        Err(_) => {
            topology.gaps.insert(Gap::Sysfs(root.to_owned()));
            return;
        }
    };
    for entry in entries {
        let Ok(entry) = entry else {
            topology.gaps.insert(Gap::Sysfs(root.to_owned()));
            continue;
        };
        let Some(uuid) = entry
            .file_name()
            .into_string()
            .ok()
            .filter(|uuid| is_uuid(uuid))
        else {
            continue;
        };
        let directory = entry.path();
        let devices = directory.join("devices");
        let entries = match fs::read_dir(&devices) {
            Ok(entries) => entries,
            Err(_) => {
                topology.gaps.insert(Gap::BtrfsMember(devices));
                continue;
            }
        };
        let mut members = BTreeSet::new();
        for entry in entries {
            match entry {
                Ok(entry) => {
                    let path = entry.path().join("dev");
                    if let Some(member) = sysfs::read_number(topology, &path) {
                        members.insert(member);
                    }
                }
                Err(_) => {
                    topology.gaps.insert(Gap::BtrfsMember(devices.clone()));
                }
            }
        }
        // devinfo also includes missing devices, which have no link under devices.
        let devinfo = directory.join("devinfo");
        let known_count = fs::read_dir(&devinfo)
            .and_then(|mut entries| entries.try_fold(0, |count, entry| entry.map(|_| count + 1)));
        if known_count.ok() != Some(members.len()) || members.is_empty() {
            topology.gaps.insert(Gap::BtrfsMember(devinfo));
        }
        let id = NodeId::Btrfs(uuid.clone());
        topology.nodes.insert(
            id.clone(),
            Node::new(
                uuid,
                NodeKind::Btrfs {
                    members: members.clone(),
                },
            ),
        );
        for member in members {
            topology.link(NodeId::Block(member), id.clone(), LinkKind::BtrfsMember);
        }
    }
}

pub(super) fn is_uuid(uuid: &str) -> bool {
    uuid.len() == 36
        && uuid.bytes().enumerate().all(|(i, byte)| match i {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

fn read_zfs() -> Option<BTreeMap<String, Vec<Vdev>>> {
    let zpool = crate::advisory::system_tool("zpool")?;
    let (status, bytes) = crate::advisory::checked_output(
        Command::new(zpool)
            .args(["status", "-P"])
            .env("LC_ALL", "C")
            .env_remove("ZPOOL_VDEV_NAME_GUID"),
    )
    .ok()?;
    status.success().then(|| parse_zpool(&bytes)).flatten()
}

pub(super) fn parse_zpool(bytes: &[u8]) -> Option<BTreeMap<String, Vec<Vdev>>> {
    if bytes.trim_ascii() == b"no pools available" {
        return Some(BTreeMap::new());
    }
    let lines: Vec<_> = bytes.split(|&byte| byte == b'\n').collect();
    let mut pools = BTreeMap::new();
    let mut groups = lines.split(|line| line.trim_ascii_start().starts_with(b"pool:"));
    groups.next()?;
    let pool_lines = lines
        .iter()
        .filter_map(|line| line.trim_ascii_start().strip_prefix(b"pool:"));
    for (name, group) in pool_lines.zip(groups) {
        let name = std::str::from_utf8(name.trim_ascii()).ok()?;
        if name.is_empty() || name.contains(char::is_whitespace) {
            return None;
        }
        let mut table = group
            .iter()
            .skip_while(|line| line.trim_ascii() != b"config:");
        table.next()?;
        let header = table.find(|line| !line.trim_ascii().is_empty())?;
        if !words(header).eq([b"NAME".as_slice(), b"STATE", b"READ", b"WRITE", b"CKSUM"]) {
            return None;
        }
        let mut rows = Vec::new();
        loop {
            let line = table.next()?;
            if line.trim_ascii_start().starts_with(b"errors:") {
                break;
            }
            if !line.trim_ascii().is_empty() {
                rows.push(parse_row(line)?);
            }
        }
        let vdevs = vdevs_from_rows(name, &rows)?;
        if pools.insert(name.to_owned(), vdevs).is_some() {
            return None;
        }
    }
    (!pools.is_empty()).then_some(pools)
}

fn words(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes
        .split(u8::is_ascii_whitespace)
        .filter(|word| !word.is_empty())
}

struct Row<'a> {
    depth: usize,
    name: &'a [u8],
    class: bool,
}

fn parse_row(line: &[u8]) -> Option<Row<'_>> {
    let text = line.trim_ascii_start();
    let depth = line[..line.len() - text.len()]
        .iter()
        .fold(0, |depth, byte| {
            if *byte == b'\t' {
                (depth / 8 + 1) * 8
            } else {
                depth + 1
            }
        });
    let text = text.trim_ascii_end();
    if matches!(text, b"logs" | b"special" | b"dedup" | b"cache" | b"spares") {
        return Some(Row {
            depth,
            name: text,
            class: true,
        });
    }
    let mut fields = words(text);
    fields.next()?;
    let mut row = None;
    for state in fields {
        if !matches!(
            state,
            b"ONLINE"
                | b"DEGRADED"
                | b"FAULTED"
                | b"OFFLINE"
                | b"UNAVAIL"
                | b"REMOVED"
                | b"AVAIL"
                | b"INUSE"
                | b"SUSPENDED"
        ) {
            continue;
        }
        let start = state.as_ptr() as usize - text.as_ptr() as usize;
        let tail = text[start + state.len()..].trim_ascii_start();
        let has_counters = words(tail).take(3).filter(|word| is_counter(word)).count() == 3;
        if has_counters
            || state == b"AVAIL" && tail.is_empty()
            || state == b"INUSE" && tail.starts_with(b"in use")
        {
            if row.is_some() {
                return None;
            }
            row = Some(Row {
                depth,
                name: text[..start].trim_ascii_end(),
                class: false,
            });
        }
    }
    row
}

fn is_counter(word: &[u8]) -> bool {
    word == b"-"
        || word.first().is_some_and(u8::is_ascii_digit)
            && word
                .iter()
                .all(|byte| byte.is_ascii_digit() || b".KMGTPE".contains(byte))
}

fn vdevs_from_rows(pool: &str, rows: &[Row<'_>]) -> Option<Vec<Vdev>> {
    let root = rows.first()?;
    if root.name != pool.as_bytes() || root.class {
        return None;
    }
    let mut groups: Vec<(usize, &str)> = Vec::new();
    let mut vdevs = Vec::new();
    for (index, row) in rows.iter().enumerate().skip(1) {
        if row.depth < root.depth || (row.depth == root.depth) != row.class {
            return None;
        }
        while groups.last().is_some_and(|(depth, _)| *depth >= row.depth) {
            groups.pop();
        }
        let has_children = rows
            .get(index + 1)
            .is_some_and(|next| next.depth > row.depth);
        if has_children {
            if row.name.starts_with(b"/") {
                return None;
            }
            groups.push((row.depth, std::str::from_utf8(row.name).ok()?));
        } else if !row.class {
            if row.name.contains(&0) {
                return None;
            }
            vdevs.push(Vdev {
                name: PathBuf::from(OsString::from_vec(row.name.to_vec())),
                parents: groups.iter().map(|(_, name)| (*name).to_owned()).collect(),
            });
        }
    }
    (!vdevs.is_empty()).then_some(vdevs)
}
