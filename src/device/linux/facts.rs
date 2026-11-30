//! what the kernel and the mount table say about a device, and the checks on it: `inspect` reads the facts,
//! `problems` lists the refusals, and `layout_error` says whether the writes can use the device at all.

use std::fs;
use std::path::PathBuf;

use super::mounts::{read_mounts, read_swaps, source_is};
use super::sysfs::{read_names, read_optional_u64, read_required, read_sectors, read_u64};
use super::target::{Target, node_of};
use super::{CHUNK, SECTOR};

/// the content of `queue/rotational`, as read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Rotational {
    /// "1": what the kernel reports, which a usb bridge or a hypervisor can make up.
    Reported,
    /// "0".
    No,
    /// any other content.
    Other(String),
}

impl Rotational {
    fn parse(text: &str) -> Self {
        match text {
            "1" => Self::Reported,
            "0" => Self::No,
            other => Self::Other(other.to_owned()),
        }
    }

    /// the text as read.
    pub(super) fn as_text(&self) -> &str {
        match self {
            Self::Reported => "1",
            Self::No => "0",
            Self::Other(text) => text,
        }
    }
}

/// what the kernel and the mount table say about a device and, for a whole disk, its partitions.
/// two readings that differ mean the device changed.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Facts {
    /// distinguishes replacement disks even if the kernel reuses their major and minor numbers.
    pub(super) disk_sequence: Option<u64>,
    /// the start of a selected partition in 512-byte sectors.
    start_sector: Option<u64>,
    /// bytes. zero when there is no medium.
    pub(super) size: u64,
    pub(super) logical_block: u64,
    /// `queue/rotational`. an unreadable file stops the run.
    pub(super) rotational: Rotational,
    /// why a report of "1" cannot be trusted: usb transport, removable media or a virtual disk.
    pub(super) untrusted: Option<&'static str>,
    pub(super) partitions: Vec<Partition>,
    /// (name of the device or partition, mount point).
    pub(super) mounts: Vec<(String, PathBuf)>,
    /// names of the devices or partitions in use as swap.
    pub(super) swap: Vec<String>,
    /// (name of the device or partition, name of the holder, such as `dm-0`).
    pub(super) holders: Vec<(String, String)>,
    /// true when btrfs, bcachefs or zfs is mounted anywhere on the system: a multi-device filesystem may
    /// use this device, and its other members are not all in the mount table (a bcachefs source lists
    /// its members joined by `:`).
    pub(super) multi_device_fs: bool,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Partition {
    pub(super) name: String,
    start_sector: u64,
    /// bytes.
    pub(super) size: u64,
}

impl Facts {
    /// true only when the kernel reports a rotating disk and nothing speaks against the report. this is
    /// still a report, not a proof that the medium is a hard disk.
    pub(super) fn reported_rotating(&self) -> bool {
        self.rotational == Rotational::Reported && self.untrusted.is_none()
    }

    /// reasons to refuse the device unless `--i-know-what-i-am-doing` is given. each one completes
    /// the sentence "<path>: <reason>, refusing to erase it".
    pub(super) fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        problems.extend(
            self.mounts.iter().map(|(name, point)| {
                format!("/dev/{name} is mounted at {}", crate::ui::shown(point))
            }),
        );
        problems.extend(
            self.swap
                .iter()
                .map(|name| format!("/dev/{name} is in use as swap")),
        );
        problems.extend(
            self.holders
                .iter()
                .map(|(name, holder)| format!("/dev/{name} is in use by {holder}")),
        );
        if self.multi_device_fs {
            problems.push(
                "btrfs, bcachefs or zfs is mounted on this system; a multi-device filesystem may use this device and its members are not visible in the mount table"
                    .to_owned(),
            );
        }
        if let (Rotational::Reported, Some(reason)) = (&self.rotational, self.untrusted) {
            problems.push(format!(
                "media is not known to be a hard disk ({reason}, the reported type cannot be trusted), overwriting flash is not reliable"
            ));
        } else if !self.reported_rotating() {
            problems.push(format!(
                "media is not known to be a hard disk (queue/rotational is {}), overwriting flash is not reliable",
                crate::ui::shown_str(self.rotational.as_text())
            ));
        }
        problems
    }
}

/// reads what the device looks like now. errors here are not refusals: the state cannot be trusted.
pub(super) fn inspect(target: &Target) -> Result<Facts, String> {
    let disk = target.disk_dir();
    let disk_sequence = read_optional_u64(&disk.join("diskseq"))?;
    let start_sector = target
        .partition
        .then(|| read_u64(&target.sys.join("start")))
        .transpose()?;
    let size = read_sectors(&target.sys)?;
    let logical_block = read_u64(&disk.join("queue/logical_block_size"))?;
    let rotational = Rotational::parse(&read_required(&disk.join("queue/rotational"))?);
    let untrusted = crate::storage::untrusted_medium_reason(&disk);

    // each member is checked for mounts, swap and holders: the device itself, then for a whole disk its
    // partitions, and for a partition its disk, whose holders and mounts use the partition's blocks too.
    let mut members = vec![(target.name.clone(), target.sys.clone())];
    let mut partitions = Vec::new();
    if target.partition {
        members.push((target.disk_name(), target.disk_dir()));
    } else {
        let entries = fs::read_dir(&disk)
            .map_err(|err| format!("could not read {}: {err}", crate::ui::shown(&disk)))?;
        for entry in entries {
            let entry = entry
                .map_err(|err| format!("could not read {}: {err}", crate::ui::shown(&disk)))?;
            let sys = entry.path();
            if !entry
                .file_type()
                .map_err(|err| format!("could not read {}: {err}", crate::ui::shown(&sys)))?
                .is_dir()
            {
                continue;
            }
            let is_partition = sys
                .join("partition")
                .try_exists()
                .map_err(|err| format!("could not read {}: {err}", crate::ui::shown(&sys)))?;
            if !is_partition {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            partitions.push(Partition {
                name: name.clone(),
                start_sector: read_u64(&sys.join("start"))?,
                size: read_sectors(&sys)?,
            });
            members.push((name, sys));
        }
    }
    partitions.sort();

    let table = read_mounts()?;
    let multi_device_fs = table
        .iter()
        .any(|mount| matches!(mount.fstype.as_str(), "btrfs" | "zfs" | "bcachefs"));
    let swaps = read_swaps()?;
    let mut mounts = Vec::new();
    let mut swap = Vec::new();
    let mut holders = Vec::new();
    for (name, sys) in &members {
        let node = node_of(name);
        let dev = read_required(&sys.join("dev"))?;
        // the target's own entry must still be its device number; the check before writing repeats this.
        if *sys == target.sys {
            let number = format!("{}:{}", libc::major(target.rdev), libc::minor(target.rdev));
            if dev != number {
                return Err(format!(
                    "the sysfs entry {} is device {dev}, not {number}",
                    crate::ui::shown(sys)
                ));
            }
        }
        mounts.extend(
            table
                .iter()
                .filter(|mount| dev == mount.dev || source_is(&mount.source, &node, &dev))
                .map(|mount| (name.clone(), mount.point.clone())),
        );
        if swaps.iter().any(|source| source_is(source, &node, &dev)) {
            swap.push(name.clone());
        }
        holders.extend(
            read_names(&sys.join("holders"))?
                .into_iter()
                .map(|holder| (name.clone(), holder)),
        );
    }
    mounts.sort();
    swap.sort();
    holders.sort();

    Ok(Facts {
        disk_sequence,
        start_sector,
        size,
        logical_block,
        rotational,
        untrusted,
        partitions,
        mounts,
        swap,
        holders,
        multi_device_fs,
    })
}

/// a device with no medium, and a layout the writes cannot use: a power of two from 512 bytes up to one
/// chunk, and a size that is a multiple of it. `--i-know-what-i-am-doing` does not lift these.
pub(super) fn layout_error(facts: &Facts) -> Option<String> {
    if facts.size == 0 {
        return Some("there is no medium (size is zero)".to_owned());
    }
    let block = facts.logical_block;
    if !block.is_power_of_two() || !(SECTOR..=CHUNK as u64).contains(&block) {
        return Some(format!(
            "logical block size {block} is not supported (a power of two from 512 b to 1 mib)"
        ));
    }
    if !facts.size.is_multiple_of(block) {
        return Some(format!(
            "size {} is not a multiple of the logical block size {block}",
            facts.size
        ));
    }
    None
}

#[cfg(test)]
#[path = "facts/inspection_tests.rs"]
mod inspection_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> Facts {
        Facts {
            disk_sequence: None,
            start_sector: None,
            size: 1 << 30,
            logical_block: 512,
            rotational: Rotational::Reported,
            untrusted: None,
            partitions: Vec::new(),
            mounts: Vec::new(),
            swap: Vec::new(),
            holders: Vec::new(),
            multi_device_fs: false,
        }
    }

    #[test]
    fn a_clean_hard_disk_has_no_problems() {
        assert!(facts().problems().is_empty());
    }

    #[test]
    fn a_replacement_disk_with_the_same_layout_changes_the_facts() {
        let original = Facts {
            disk_sequence: Some(41),
            ..facts()
        };
        let replacement = Facts {
            disk_sequence: Some(42),
            ..facts()
        };
        assert_ne!(original, replacement);
    }

    #[test]
    fn partition_start_changes_the_facts_even_when_size_is_unchanged() {
        let before = Facts {
            start_sector: Some(2048),
            ..facts()
        };
        let after = Facts {
            start_sector: Some(4096),
            ..facts()
        };
        assert_ne!(before, after);
    }

    #[test]
    fn mounts_swap_and_holders_are_refusals() {
        let mut busy = facts();
        busy.mounts
            .push(("sdb1".to_owned(), PathBuf::from("/mnt/x")));
        busy.swap.push("sdb2".to_owned());
        busy.holders.push(("sdb".to_owned(), "dm-0".to_owned()));

        assert_eq!(busy.problems().len(), 3);
    }

    #[test]
    fn btrfs_bcachefs_or_zfs_on_the_system_is_a_refusal() {
        let shared = Facts {
            multi_device_fs: true,
            ..facts()
        };

        assert_eq!(shared.problems().len(), 1);
        assert!(shared.problems()[0].contains("bcachefs"));
    }

    #[test]
    fn media_that_is_not_a_hard_disk_is_a_refusal() {
        let flash = Facts {
            rotational: Rotational::No,
            ..facts()
        };
        let unknown = Facts {
            rotational: Rotational::Other("unknown".to_owned()),
            ..facts()
        };

        assert_eq!(flash.problems().len(), 1);
        assert_eq!(unknown.problems().len(), 1);
        assert!(unknown.problems()[0].contains("queue/rotational is unknown"));
    }

    #[test]
    fn a_rotational_report_on_usb_or_virtual_media_is_a_refusal_that_names_the_reason() {
        let usb = Facts {
            untrusted: Some("usb transport"),
            ..facts()
        };

        assert!(!usb.reported_rotating());
        assert_eq!(usb.problems().len(), 1);
        assert!(usb.problems()[0].contains("usb transport, the reported type cannot be trusted"));
    }

    #[test]
    fn only_a_trusted_report_of_one_counts_as_rotating() {
        assert!(facts().reported_rotating());
        assert_eq!(Rotational::parse("1"), Rotational::Reported);
        assert_eq!(Rotational::parse("0"), Rotational::No);
        assert_eq!(Rotational::parse("2").as_text(), "2");
    }

    #[test]
    fn zero_size_is_a_layout_error_not_a_problem() {
        let empty = Facts { size: 0, ..facts() };

        assert!(empty.problems().is_empty());
        assert!(layout_error(&empty).is_some());
    }

    #[test]
    fn layout_needs_whole_logical_blocks() {
        assert!(layout_error(&facts()).is_none());
        let odd = Facts {
            size: 1000,
            ..facts()
        };
        let bad_block = Facts {
            logical_block: 3000,
            ..facts()
        };

        assert!(layout_error(&odd).is_some());
        assert!(layout_error(&bad_block).is_some());
    }

    #[test]
    fn unsupported_block_sizes_are_refused_even_on_aligned_volumes() {
        for logical_block in [256, 3072, 1 << 21] {
            let unsupported = Facts {
                size: 4 * logical_block,
                logical_block,
                ..facts()
            };
            let error = layout_error(&unsupported).unwrap();
            assert!(error.starts_with(&format!("logical block size {logical_block} ")));
        }
    }

    #[test]
    fn disk_summary_attributes_mounts_to_their_own_partitions() {
        let dir = tempfile::tempdir().unwrap();
        let sys = dir.path().join("sdb");
        let identity = sys.join("device");
        std::fs::create_dir_all(&identity).unwrap();
        std::fs::write(identity.join("model"), "fixture-model\n").unwrap();
        std::fs::write(identity.join("serial"), "fixture-serial\n").unwrap();
        let mut target = Target {
            shown: "/dev/disk/by-id/fixture".into(),
            path: "/dev/sdb".into(),
            typed: "/dev/disk/by-id/fixture".to_owned(),
            name: "sdb".to_owned(),
            sys,
            partition: false,
            rdev: 0,
        };
        let mut evidence = facts();
        evidence.partitions = ["sdb1", "sdb2"]
            .into_iter()
            .map(|name| Partition {
                name: name.to_owned(),
                start_sector: 0,
                size: 1024,
            })
            .collect();
        evidence.mounts = vec![("sdb1".to_owned(), "/mnt/fixture".into())];

        let disk = super::super::summary(&target, &evidence, 1);
        let size = crate::preview::human_bytes(1024);
        let mounted = format!("  /dev/sdb1: {size}, mounted at /mnt/fixture");
        let unmounted = format!("  /dev/sdb2: {size}, not mounted");
        assert_eq!(
            disk[0],
            "path: /dev/disk/by-id/fixture (resolved to /dev/sdb)"
        );
        assert!(disk.iter().any(|line| line == "whole disk"));
        assert!(
            disk.iter()
                .any(|line| line == "model: fixture-model, serial: fixture-serial")
        );
        assert!(disk.contains(&mounted));
        assert!(disk.contains(&unmounted));

        target.sys = target.sys.join("sdb1");
        target.path = "/dev/sdb1".into();
        target.shown = target.path.clone();
        target.partition = true;
        evidence.untrusted = Some("usb transport");
        let partition = super::super::summary(&target, &evidence, 1);
        assert_eq!(partition[0], "path: /dev/sdb1");
        assert!(partition.iter().any(|line| line == "partition of /dev/sdb"));
        assert!(
            partition
                .iter()
                .any(|line| line.starts_with("media: unknown (usb transport,"))
        );
        assert!(partition.iter().all(|line| line != "partitions:"));
    }
}
