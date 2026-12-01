//! read-only observations of the relationships between linux block devices and mounted filesystems.

mod filesystems;
mod sysfs;

pub(crate) use sysfs::mapper_kind;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};

use crate::storage::mountinfo::{self, Entry};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct DeviceNumber {
    pub(crate) major: u32,
    pub(crate) minor: u32,
}

impl DeviceNumber {
    fn parse(text: &str) -> Option<Self> {
        let (major, minor) = text.trim_ascii().split_once(':')?;
        let field = |text: &str| {
            text.bytes()
                .all(|byte| byte.is_ascii_digit())
                .then(|| text.parse().ok())
                .flatten()
        };
        Some(Self {
            major: field(major)?,
            minor: field(minor)?,
        })
    }

    fn from_dev(dev: u64) -> Self {
        Self {
            major: libc::major(dev),
            minor: libc::minor(dev),
        }
    }

    fn from_block_node(path: &Path) -> io::Result<Self> {
        let metadata = fs::metadata(path)?;
        if !metadata.file_type().is_block_device() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a block device",
            ));
        }
        Ok(Self::from_dev(metadata.rdev()))
    }
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum NodeId {
    Block(DeviceNumber),
    Btrfs(String),
    Zfs(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum MapperKind {
    Crypt,
    Lvm,
    Other,
    Unknown,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum NodeKind {
    Block,
    Partition {
        parent: Option<DeviceNumber>,
        number: Option<u32>,
        start_sector: Option<u64>,
    },
    Mapper(MapperKind),
    Md,
    Loop {
        backing: Option<PathBuf>,
    },
    Btrfs {
        members: BTreeSet<DeviceNumber>,
    },
    Zfs {
        vdevs: Vec<Vdev>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Vdev {
    pub(crate) name: PathBuf,
    /// the group or class containing this leaf, from the pool towards the leaf.
    pub(crate) parents: Vec<String>,
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct Node {
    pub(crate) name: String,
    pub(crate) kind: NodeKind,
    pub(crate) mounts: BTreeSet<PathBuf>,
}

impl Node {
    fn new(name: String, kind: NodeKind) -> Self {
        Self {
            name,
            kind,
            mounts: BTreeSet::new(),
        }
    }
}

/// each edge points from the backing storage towards a consumer that can use its blocks.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum LinkKind {
    Partition,
    Holder,
    BtrfsMember,
    ZfsVdev,
    FileBacking,
}

#[derive(Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct Link {
    pub(crate) consumer: NodeId,
    pub(crate) kind: LinkKind,
}

#[derive(Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum Gap {
    Sysfs(PathBuf),
    MissingBlock(DeviceNumber),
    MountTable,
    MountSource(PathBuf),
    BtrfsMember(PathBuf),
    ZfsInventory,
    ZfsVdev(PathBuf),
    BackingFile(PathBuf),
}

#[derive(Debug)]
pub(crate) struct Topology {
    pub(crate) target: Option<DeviceNumber>,
    pub(crate) nodes: BTreeMap<NodeId, Node>,
    pub(crate) links: BTreeMap<NodeId, BTreeSet<Link>>,
    /// a missing edge or mount is not evidence of non-use.
    pub(crate) gaps: BTreeSet<Gap>,
}

impl Topology {
    /// the mount view is that of the resolving process. kernel tables and external tool output
    /// are read separately, so the observation does not certify a stable topology.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "reserved for future user-facing reporting")
    )]
    pub(crate) fn resolve(path: &Path) -> io::Result<Self> {
        let target = DeviceNumber::from_block_node(path)?;
        let mount_table = mountinfo::read_table();
        Self::read(target, Path::new("/sys"), mount_table.as_deref().ok())
    }

    fn read(target: DeviceNumber, sys: &Path, mount_table: Option<&[u8]>) -> io::Result<Self> {
        let mut topology = Self::read_inventory(sys, mount_table)?;
        if !topology.nodes.contains_key(&NodeId::Block(target)) {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "target is absent from sysfs",
            ));
        }
        topology.target = Some(target);
        Ok(topology)
    }

    fn read_inventory(sys: &Path, mount_table: Option<&[u8]>) -> io::Result<Self> {
        let mut topology = Self {
            target: None,
            nodes: BTreeMap::new(),
            links: BTreeMap::new(),
            gaps: BTreeSet::new(),
        };
        sysfs::collect(sys, &mut topology)?;
        let mounts = mount_table.and_then(|table| mountinfo::parse(table).ok());
        if mounts.is_none() {
            topology.gaps.insert(Gap::MountTable);
        }
        let mounts = mounts.as_deref().unwrap_or_default();
        filesystems::collect(sys, mounts, &mut topology);
        topology.attach_mounts(mounts);
        topology.attach_loops(mount_table);
        topology.attach_zfs_vdevs(mount_table);
        Ok(topology)
    }

    fn link(&mut self, backing: NodeId, consumer: NodeId, kind: LinkKind) {
        for id in [&backing, &consumer] {
            if !self.nodes.contains_key(id) {
                if let NodeId::Block(number) = id {
                    self.gaps.insert(Gap::MissingBlock(*number));
                }
                return;
            }
        }
        self.links
            .entry(backing)
            .or_default()
            .insert(Link { consumer, kind });
    }

    fn block_source(&self, mount: &Entry) -> Option<DeviceNumber> {
        DeviceNumber::parse(&mount.dev)
            .filter(|device| self.nodes.contains_key(&NodeId::Block(*device)))
            .or_else(|| {
                mount
                    .source
                    .is_absolute()
                    .then(|| DeviceNumber::from_block_node(&mount.source).ok())
                    .flatten()
                    .filter(|device| self.nodes.contains_key(&NodeId::Block(*device)))
            })
    }

    fn mount_source(&self, mount: &Entry) -> Option<NodeId> {
        match mount.fs_type.as_str() {
            "btrfs" => {
                let device = self.block_source(mount)?;
                let mut matches = self.nodes.iter().filter_map(|(id, node)| match &node.kind {
                    NodeKind::Btrfs { members } if members.contains(&device) => Some(id),
                    _ => None,
                });
                let first = matches.next()?;
                matches.next().is_none().then(|| first.clone())
            }
            "zfs" => {
                let pool = mount.source.to_str()?.split('/').next()?;
                let id = NodeId::Zfs(pool.to_owned());
                self.nodes.contains_key(&id).then_some(id)
            }
            "bcachefs" => None,
            _ => self.block_source(mount).map(NodeId::Block),
        }
    }

    fn attach_mounts(&mut self, mounts: &[Entry]) {
        for mount in mounts {
            if let Some(source) = self.mount_source(mount) {
                if let Some(node) = self.nodes.get_mut(&source) {
                    node.mounts.insert(mount.point.clone());
                }
            } else if matches!(mount.fs_type.as_str(), "btrfs" | "bcachefs" | "zfs")
                || DeviceNumber::parse(&mount.dev).is_none_or(|number| number.major != 0)
            {
                self.gaps.insert(Gap::MountSource(mount.point.clone()));
            }
        }
    }

    fn file_backing(&self, path: &Path, mount_table: Option<&[u8]>) -> Option<NodeId> {
        let metadata = fs::metadata(path).ok()?;
        let number = if metadata.file_type().is_block_device() {
            metadata.rdev()
        } else if metadata.is_file() {
            metadata.dev()
        } else {
            return None;
        };
        let id = NodeId::Block(DeviceNumber::from_dev(number));
        if self.nodes.contains_key(&id) {
            return Some(id);
        }
        let entry = mountinfo::entry_for(mount_table?, &fs::canonicalize(path).ok()?)?;
        // verify that the matching path refers to the same mounted filesystem.
        if DeviceNumber::parse(&entry.dev)? != DeviceNumber::from_dev(number) {
            return None;
        }
        self.mount_source(&entry)
    }

    fn attach_loops(&mut self, mount_table: Option<&[u8]>) {
        let loop_files: Vec<_> = self
            .nodes
            .iter()
            .filter_map(|(id, node)| match &node.kind {
                NodeKind::Loop {
                    backing: Some(path),
                } => Some((id.clone(), path.clone())),
                _ => None,
            })
            .collect();
        for (consumer, path) in loop_files {
            if let Some(backing) = self.file_backing(&path, mount_table) {
                self.link(backing, consumer, LinkKind::FileBacking);
            } else {
                self.gaps.insert(Gap::BackingFile(path));
            }
        }
    }

    fn attach_zfs_vdevs(&mut self, mount_table: Option<&[u8]>) {
        let leaves: Vec<_> = self
            .nodes
            .iter()
            .flat_map(|(id, node)| {
                let vdevs = match &node.kind {
                    NodeKind::Zfs { vdevs } => vdevs.as_slice(),
                    _ => &[],
                };
                vdevs
                    .iter()
                    .map(move |vdev| (id.clone(), vdev.name.clone()))
            })
            .collect();
        for (consumer, path) in leaves {
            if let Some(backing) = path
                .is_absolute()
                .then(|| self.file_backing(&path, mount_table))
                .flatten()
            {
                self.link(backing, consumer, LinkKind::ZfsVdev);
            } else {
                self.gaps.insert(Gap::ZfsVdev(path));
            }
        }
    }

    fn reachable(&self) -> BTreeSet<NodeId> {
        let mut visited = BTreeSet::new();
        let Some(target) = self.target else {
            return BTreeSet::new();
        };
        let mut pending = vec![(NodeId::Block(target), false)];
        while let Some((id, parent_only)) = pending.pop() {
            if !visited.insert((id.clone(), parent_only)) {
                continue;
            }
            if let Some(outgoing) = self.links.get(&id) {
                pending.extend(
                    outgoing
                        .iter()
                        .filter(|link| !parent_only || link.kind != LinkKind::Partition)
                        .map(|link| (link.consumer.clone(), false)),
                );
            }
            if let Some(NodeKind::Partition {
                parent: Some(parent),
                ..
            }) = self.nodes.get(&id).map(|node| &node.kind)
            {
                // a raw consumer of the whole disk overlaps the partition. its sibling
                // partitions do not overlap merely because they share that disk.
                pending.push((NodeId::Block(*parent), true));
            }
        }
        visited.into_iter().map(|(id, _)| id).collect()
    }

    /// mounted uses reached through partitions, whole-disk consumers, holders or filesystems.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "reserved for future user-facing reporting")
    )]
    pub(crate) fn indirect_mount_points(&self) -> BTreeSet<&Path> {
        self.reachable()
            .iter()
            .filter(|id| Some(*id) != self.target.map(NodeId::Block).as_ref())
            .filter_map(|id| self.nodes.get(id))
            .flat_map(|node| node.mounts.iter().map(PathBuf::as_path))
            .collect()
    }

    /// an observed member path to an active filesystem with multiple members or vdevs.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "reserved for future user-facing reporting")
    )]
    pub(crate) fn reaches_multi_device_filesystem(&self) -> bool {
        self.reachable()
            .iter()
            .filter_map(|id| self.nodes.get(id))
            .any(|node| match &node.kind {
                NodeKind::Btrfs { members } => members.len() > 1,
                NodeKind::Zfs { vdevs } => vdevs.len() > 1,
                _ => false,
            })
    }

    pub(crate) fn from_mount(mount: &Entry, table: &[u8]) -> io::Result<(Self, NodeId)> {
        let graph = Self::read_inventory(Path::new("/sys"), Some(table))?;
        let source = graph.mount_source(mount).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "mount source is absent from the inventory",
            )
        })?;
        Ok((graph, source))
    }

    /// block queues below a selected consumer, including partition parents and all known members.
    pub(crate) fn backing_devices(&self, source: &NodeId) -> BTreeSet<DeviceNumber> {
        let mut incoming: BTreeMap<&NodeId, Vec<&NodeId>> = BTreeMap::new();
        for (backing, links) in &self.links {
            for link in links {
                incoming.entry(&link.consumer).or_default().push(backing);
            }
        }
        let mut pending = vec![source];
        let mut seen = BTreeSet::new();
        let mut devices = BTreeSet::new();
        while let Some(id) = pending.pop() {
            if !seen.insert(id) {
                continue;
            }
            if let NodeId::Block(number) = id
                && !matches!(
                    self.nodes.get(id).map(|node| &node.kind),
                    Some(NodeKind::Partition { .. })
                )
            {
                // partitions share their parent's queue.
                devices.insert(*number);
            }
            if let Some(parents) = incoming.get(id) {
                pending.extend(parents);
            }
        }
        devices
    }
}

#[cfg(test)]
mod tests;
