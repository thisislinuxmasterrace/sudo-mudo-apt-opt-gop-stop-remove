use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use super::{DeviceNumber, Gap, LinkKind, MapperKind, Node, NodeId, NodeKind, Topology};

const LOOP_MAJOR: u32 = 7;

pub(super) fn collect(sys: &Path, topology: &mut Topology) -> io::Result<()> {
    let mut edges = Vec::new();
    for entry in fs::read_dir(sys.join("dev/block"))? {
        let entry = entry?;
        let path = entry.path();
        let Some(id) = entry.file_name().to_str().and_then(DeviceNumber::parse) else {
            topology.gaps.insert(Gap::Sysfs(path));
            continue;
        };
        let device = NodeId::Block(id);
        let Some(dir) = observe(topology, &path, || fs::canonicalize(&path).ok()) else {
            continue;
        };
        let Some(name) = dir.file_name().and_then(|name| name.to_str()) else {
            topology.gaps.insert(Gap::Sysfs(dir));
            continue;
        };
        let device_file = dir.join("dev");
        if read_number(topology, &device_file) != Some(id) {
            topology.gaps.insert(Gap::Sysfs(device_file));
            continue;
        }
        let kind = classify(topology, &dir, id);
        if let NodeKind::Partition {
            parent: Some(parent),
            ..
        } = kind
        {
            edges.push((NodeId::Block(parent), device.clone(), LinkKind::Partition));
        }
        for holder in links(topology, &dir.join("holders"), true) {
            edges.push((device.clone(), NodeId::Block(holder), LinkKind::Holder));
        }
        for slave in links(
            topology,
            &dir.join("slaves"),
            !matches!(kind, NodeKind::Partition { .. }),
        ) {
            edges.push((NodeId::Block(slave), device.clone(), LinkKind::Holder));
        }
        topology
            .nodes
            .insert(device, Node::new(name.to_owned(), kind));
    }
    for (backing, consumer, kind) in edges {
        topology.link(backing, consumer, kind);
    }
    Ok(())
}

fn classify(topology: &mut Topology, dir: &Path, id: DeviceNumber) -> NodeKind {
    let partition = dir.join("partition");
    if present(topology, &partition) {
        let parent = dir
            .parent()
            .and_then(|parent| read_number(topology, &parent.join("dev")));
        let number = observe(topology, &partition, || {
            super::super::sysfs::read_u64(&partition)
                .ok()
                .and_then(|value| value.try_into().ok())
        });
        let start = dir.join("start");
        let start_sector = observe(topology, &start, || {
            super::super::sysfs::read_u64(&start).ok()
        });
        NodeKind::Partition {
            parent,
            number,
            start_sector,
        }
    } else if present(topology, &dir.join("dm")) {
        let path = dir.join("dm/uuid");
        let uuid = observe(topology, &path, || super::super::sysfs::read_text(&path));
        NodeKind::Mapper(mapper_kind(uuid.as_deref()))
    } else if present(topology, &dir.join("md")) {
        NodeKind::Md
    } else if id.major == LOOP_MAJOR {
        let path = dir.join("loop/backing_file");
        let backing = present(topology, &path)
            .then(|| observe(topology, &path, || backing_path(fs::read(&path).ok()?)))
            .flatten();
        NodeKind::Loop { backing }
    } else {
        NodeKind::Block
    }
}

/// the kind of a device-mapper target by its dm uuid prefix. the storage facts classify the layers
/// under a filesystem with the same rule.
pub(crate) fn mapper_kind(uuid: Option<&str>) -> MapperKind {
    match uuid {
        Some(value) if value.starts_with("CRYPT-") => MapperKind::Crypt,
        Some(value) if value.starts_with("LVM-") => MapperKind::Lvm,
        Some(value) if !value.is_empty() => MapperKind::Other,
        _ => MapperKind::Unknown,
    }
}

/// the kernel appends exactly one newline to the raw path.
pub(super) fn backing_path(mut bytes: Vec<u8>) -> Option<PathBuf> {
    if bytes.pop() != Some(b'\n') || bytes.first() != Some(&b'/') || bytes.contains(&0) {
        return None;
    }
    // a deleted name cannot identify the backing file in the resolving mount namespace.
    if bytes.ends_with(b" (deleted)") {
        return None;
    }
    Some(OsString::from_vec(bytes).into())
}

fn links(topology: &mut Topology, path: &Path, required: bool) -> Vec<DeviceNumber> {
    match fs::read_dir(path) {
        Ok(entries) => entries
            .filter_map(|entry| match entry {
                Ok(entry) => read_number(topology, &entry.path().join("dev")),
                Err(_) => {
                    topology.gaps.insert(Gap::Sysfs(path.to_owned()));
                    None
                }
            })
            .collect(),
        Err(err) if !required && err.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(_) => {
            topology.gaps.insert(Gap::Sysfs(path.to_owned()));
            Vec::new()
        }
    }
}

pub(super) fn read_number(topology: &mut Topology, path: &Path) -> Option<DeviceNumber> {
    observe(topology, path, || {
        DeviceNumber::parse(&fs::read_to_string(path).ok()?)
    })
}

fn present(topology: &mut Topology, path: &Path) -> bool {
    observe(topology, path, || path.try_exists().ok()).unwrap_or(false)
}

fn observe<T>(topology: &mut Topology, path: &Path, read: impl FnOnce() -> Option<T>) -> Option<T> {
    let value = read();
    if value.is_none() {
        topology.gaps.insert(Gap::Sysfs(path.to_owned()));
    }
    value
}
