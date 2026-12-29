//! flash detection: sysfs on linux, the cached volume medium on macos and windows.

#[cfg(target_os = "linux")]
use std::path::{Path, PathBuf};

#[cfg(target_os = "linux")]
use super::fs_name::mount_source;

/// what is known about the medium under a path. `Rotational` is only what the kernel reports in
/// `queue/rotational`: a disk that lies, such as a usb bridge or a virtual disk, ends up `Unknown`.
// only linux detects the medium; elsewhere the other variants exist for the shared reports.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Medium {
    Flash,
    Rotational,
    Unknown,
}

impl Medium {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Flash => "flash",
            Self::Rotational => "rotational",
            Self::Unknown => "unknown",
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn medium(path: &Path) -> Medium {
    block_dirs(path).map_or(Medium::Unknown, medium_of_members)
}

#[cfg(target_os = "linux")]
fn medium_of_members(members: Vec<PathBuf>) -> Medium {
    static MEDIA: PerDisk<Medium> = PerDisk::new();
    let answers = members
        .into_iter()
        .map(|dir| MEDIA.get_or_walk(dir, |dir| medium_of(dir, 0)));
    combined(answers).unwrap_or(Medium::Unknown)
}

/// an empty list leaves a leaf's own queue to inspect. a disagreement is already an answer.
#[cfg(target_os = "linux")]
fn combined(mut answers: impl Iterator<Item = Medium>) -> Option<Medium> {
    let first = answers.next()?;
    if answers.all(|answer| answer == first) {
        Some(first)
    } else {
        Some(Medium::Unknown)
    }
}

/// targets on the same disk share a sysfs walk. resolving the device and its slaves can take
/// dozens of lookups.
#[cfg(target_os = "linux")]
pub(super) struct PerDisk<T, K = PathBuf>(std::sync::Mutex<Vec<(K, T)>>);

#[cfg(target_os = "linux")]
impl<T: Clone, K: Eq> PerDisk<T, K> {
    pub(super) const fn new() -> Self {
        Self(std::sync::Mutex::new(Vec::new()))
    }

    /// the answer for a disk or mount, from `walk` the first time it is asked.
    pub(super) fn get_or_walk(&self, key: K, walk: impl FnOnce(&K) -> T) -> T {
        let mut answers = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((_, answer)) = answers.iter().find(|(known, _)| *known == key) {
            return answer.clone();
        }
        let answer = walk(&key);
        answers.push((key, answer.clone()));
        answer
    }
}

/// a single block stack can describe encryption and layers only for a single member.
#[cfg(target_os = "linux")]
pub(crate) fn block_dir(path: &Path) -> Option<PathBuf> {
    let mut dirs = block_dirs(path)?;
    if dirs.len() != 1 {
        return None;
    }
    dirs.pop()
}

#[cfg(target_os = "linux")]
fn block_dirs(path: &Path) -> Option<Vec<PathBuf>> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};

    let meta = std::fs::metadata(path).ok()?;
    let mut dev = meta.dev();
    if nix::sys::stat::major(dev) == 0 {
        // the mount source names just one member, even on a mixed btrfs volume.
        if super::filesystem_name(path)? == "btrfs" {
            return btrfs_members(path, &meta);
        }
        let source = mount_source(path).and_then(|source| std::fs::metadata(source).ok());
        match source {
            Some(source) if source.file_type().is_block_device() => dev = source.rdev(),
            _ => return None,
        }
    }
    Some(vec![sysfs_block_dir(dev)])
}

#[cfg(target_os = "linux")]
fn btrfs_members(path: &Path, meta: &std::fs::Metadata) -> Option<Vec<PathBuf>> {
    use std::os::unix::fs::MetadataExt;

    use nix::fcntl::{OFlag, open};
    use nix::sys::stat::Mode;

    use super::mountinfo::{self, Entry};
    use crate::device::linux::topology::{NodeKind, Topology};

    static MEMBERS: PerDisk<Option<Vec<PathBuf>>, (u64, Entry)> = PerDisk::new();
    // assessment passes a /proc/self/fd path to the selected object.
    let file =
        std::fs::File::from(open(path, OFlag::O_PATH | OFlag::O_CLOEXEC, Mode::empty()).ok()?);
    let opened = file.metadata().ok()?;
    if opened.dev() != meta.dev() || opened.ino() != meta.ino() {
        return None;
    }
    let mountinfo::Report { id, mount, table } = mountinfo::for_report(&file)?;
    if mount.fs_type != "btrfs" {
        return None;
    }
    MEMBERS.get_or_walk((id, mount), |(_, mount)| {
        let (graph, source) = Topology::from_mount(mount, &table).ok()?;
        let NodeKind::Btrfs { members } = &graph.nodes.get(&source)?.kind else {
            return None;
        };
        if !graph.gaps.is_empty() || members.is_empty() {
            return None;
        }
        Some(
            members
                .iter()
                .map(|member| sysfs_block_dir(libc::makedev(member.major, member.minor)))
                .collect(),
        )
    })
}

#[cfg(target_os = "linux")]
fn sysfs_block_dir(dev: u64) -> PathBuf {
    PathBuf::from(format!(
        "/sys/dev/block/{}:{}",
        nix::sys::stat::major(dev),
        nix::sys::stat::minor(dev)
    ))
}

/// why the `queue/rotational` value of the disk at `disk_dir` cannot be trusted, `None` when nothing
/// speaks against it. usb bridges, removable media and virtual disks report whatever their firmware or
/// hypervisor makes up, so a report of 1 there proves nothing about the medium.
#[cfg(target_os = "linux")]
pub(crate) fn untrusted_reason(disk_dir: &Path) -> Option<&'static str> {
    let read = |name: &str| {
        std::fs::read_to_string(disk_dir.join(name))
            .ok()
            .map(|text| text.trim().to_owned())
    };
    if read("removable").as_deref() == Some("1") {
        return Some("removable media");
    }
    // fail closed: a path that cannot be inspected keeps the medium unknown.
    let Ok(resolved) = std::fs::canonicalize(disk_dir) else {
        return Some("the device path could not be inspected");
    };
    // hyper-v spells its bus VMBUS in sysfs.
    let resolved = resolved.to_string_lossy().to_ascii_lowercase();
    if resolved.contains("/usb") {
        return Some("usb transport");
    }
    // vendor strings are padded, and some carry a trailing comma ("VMware, ").
    let vendor = read("device/vendor");
    let vendor = vendor.as_deref().map(|v| v.trim_end_matches([',', ' ']));
    let virtual_model = read("device/model")
        .is_some_and(|model| model.contains("Virtual Disk") || model.starts_with("QEMU "));
    if resolved.contains("/virtio")
        || resolved.contains("/vmbus")
        || matches!(vendor, Some("QEMU" | "VMware" | "VBOX" | "Msft"))
        || virtual_model
    {
        return Some("virtual or hypervisor-backed disk");
    }
    None
}

/// the medium of a device. partitions take the answer of their disk, device-mapper and md devices of
/// their slaves; slaves that disagree make it unknown.
#[cfg(target_os = "linux")]
fn medium_of(block_dir: &Path, depth: u32) -> Medium {
    if depth > 4 {
        return Medium::Unknown;
    }
    let Ok(dir) = std::fs::canonicalize(block_dir) else {
        return Medium::Unknown;
    };
    match std::fs::read_dir(dir.join("slaves")) {
        Ok(entries) => {
            let answers = entries.map(|entry| {
                entry.map_or(Medium::Unknown, |entry| medium_of(&entry.path(), depth + 1))
            });
            if let Some(answer) = combined(answers) {
                return answer;
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Medium::Unknown,
    }
    if let Ok(value) = std::fs::read_to_string(dir.join("queue").join("rotational")) {
        return match value.trim() {
            "0" => Medium::Flash,
            "1" if untrusted_reason(&dir).is_none() => Medium::Rotational,
            _ => Medium::Unknown,
        };
    }
    if dir.join("partition").exists() {
        return dir
            .parent()
            .map_or(Medium::Unknown, |disk| medium_of(disk, depth + 1));
    }
    Medium::Unknown
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "linux")]
    use super::*;
    #[cfg(target_os = "linux")]
    use std::fs;

    #[cfg(target_os = "linux")]
    fn disk_with(dir: &Path, rotational: &str) -> PathBuf {
        let disk = dir.join("sda");
        fs::create_dir_all(disk.join("queue")).unwrap();
        fs::write(disk.join("queue").join("rotational"), rotational).unwrap();
        disk
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn sysfs_partition_takes_the_answer_of_its_disk() {
        let dir = tempfile::tempdir().unwrap();
        let disk = disk_with(dir.path(), "0\n");
        fs::create_dir_all(disk.join("sda1")).unwrap();
        fs::write(disk.join("sda1").join("partition"), "1\n").unwrap();

        assert_eq!(medium_of(&disk.join("sda1"), 0), Medium::Flash);
        fs::write(disk.join("queue").join("rotational"), "1\n").unwrap();
        assert_eq!(medium_of(&disk.join("sda1"), 0), Medium::Rotational);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn sysfs_device_mapper_uses_its_slaves() {
        let dir = tempfile::tempdir().unwrap();
        let disk = disk_with(dir.path(), "0\n");
        fs::create_dir_all(disk.join("sda1")).unwrap();
        fs::write(disk.join("sda1").join("partition"), "1\n").unwrap();
        let dm = dir.path().join("dm-0");
        fs::create_dir_all(dm.join("slaves")).unwrap();
        std::os::unix::fs::symlink(disk.join("sda1"), dm.join("slaves").join("sda1")).unwrap();

        assert_eq!(medium_of(&dm, 0), Medium::Flash);
    }

    /// the medium of a path on this system is the walk of its device's sysfs entry, for every
    /// path on that device and every time it is asked.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_path_takes_the_medium_of_its_disk_every_time() {
        let dir = tempfile::tempdir().unwrap();
        let (first, second) = (dir.path().join("first"), dir.path().join("second"));
        fs::write(&first, b"data").unwrap();
        fs::create_dir(&second).unwrap();
        let walked = block_dirs(&first)
            .and_then(|dirs| combined(dirs.iter().map(|dir| medium_of(dir, 0))))
            .unwrap_or(Medium::Unknown);
        assert_eq!(block_dir(&first), block_dir(&second));
        for _ in 0..3 {
            assert_eq!(medium(&first), walked);
            assert_eq!(medium(&second), walked);
        }
        assert_eq!(medium(&dir.path().join("missing")), Medium::Unknown);
        assert_eq!(medium(Path::new("/proc/self")), Medium::Unknown);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn each_disk_entry_is_walked_once() {
        let answers: PerDisk<u8> = PerDisk::new();
        let walks = &std::cell::Cell::new(0);
        let walk = |answer| {
            move |_: &PathBuf| {
                walks.set(walks.get() + 1);
                answer
            }
        };
        let (sda, sdb) = (
            PathBuf::from("/sys/dev/block/8:0"),
            PathBuf::from("/sys/dev/block/8:16"),
        );
        assert_eq!(answers.get_or_walk(sda.clone(), walk(1)), 1);
        assert_eq!(answers.get_or_walk(sda.clone(), walk(2)), 1);
        assert_eq!(answers.get_or_walk(sdb.clone(), walk(3)), 3);
        assert_eq!(answers.get_or_walk(sdb, walk(4)), 3);
        assert_eq!(answers.get_or_walk(sda, walk(5)), 1);
        assert_eq!(walks.get(), 2);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn btrfs_members_must_all_report_the_same_medium() {
        let dir = tempfile::tempdir().unwrap();
        let ssd = disk_with(&dir.path().join("first"), "0\n");
        let ssd2 = disk_with(&dir.path().join("second"), "0\n");
        let hdd = disk_with(&dir.path().join("third"), "1\n");
        let hdd2 = disk_with(&dir.path().join("fourth"), "1\n");
        let missing = dir.path().join("missing");
        assert_eq!(medium_of_members(vec![]), Medium::Unknown);
        for pair in [
            vec![ssd.clone(), hdd.clone()],
            vec![hdd.clone(), ssd.clone()],
            vec![hdd.clone(), missing.clone()],
            vec![missing, ssd.clone()],
        ] {
            assert_eq!(medium_of_members(pair), Medium::Unknown);
        }
        assert_eq!(medium_of_members(vec![ssd, ssd2]), Medium::Flash);
        assert_eq!(medium_of_members(vec![hdd, hdd2]), Medium::Rotational);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_member_with_an_unreadable_stack_cannot_report_rotational() {
        let dir = tempfile::tempdir().unwrap();
        let disk = disk_with(dir.path(), "1\n");
        fs::write(disk.join("slaves"), "invalid listing").unwrap();
        assert_eq!(medium_of_members(vec![disk]), Medium::Unknown);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn sysfs_unknown_device_is_unknown() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(medium_of(dir.path(), 0), Medium::Unknown);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_rotational_report_is_not_trusted_on_removable_usb_or_virtual_disks() {
        let dir = tempfile::tempdir().unwrap();
        let disk = disk_with(dir.path(), "1\n");
        assert_eq!(untrusted_reason(&disk), None);
        assert_eq!(medium_of(&disk, 0), Medium::Rotational);

        fs::write(disk.join("removable"), "1\n").unwrap();
        assert_eq!(untrusted_reason(&disk), Some("removable media"));
        assert_eq!(medium_of(&disk, 0), Medium::Unknown);
        fs::write(disk.join("removable"), "0\n").unwrap();

        fs::create_dir_all(disk.join("device")).unwrap();
        for (vendor, model) in [
            ("QEMU    ", "QEMU HARDDISK"),
            ("ATA     ", "QEMU HARDDISK   "),
            ("VMware, ", "VMware Virtual S"),
            ("VBOX    ", "HARDDISK"),
            ("Msft    ", "x"),
            ("ATA     ", "Virtual Disk"),
        ] {
            fs::write(disk.join("device/vendor"), vendor).unwrap();
            fs::write(disk.join("device/model"), model).unwrap();
            assert_eq!(
                untrusted_reason(&disk),
                Some("virtual or hypervisor-backed disk"),
                "{vendor} {model}"
            );
            assert_eq!(medium_of(&disk, 0), Medium::Unknown);
        }
        fs::write(disk.join("device/vendor"), "ATA     ").unwrap();
        fs::write(disk.join("device/model"), "ST1000DM010").unwrap();
        assert_eq!(untrusted_reason(&disk), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn usb_and_virtio_paths_are_untrusted_and_flash_stays_flash() {
        let dir = tempfile::tempdir().unwrap();
        for (path, reason) in [
            ("pci/usb1/1-2/block/sdb", "usb transport"),
            ("pci/virtio3/block/vda", "virtual or hypervisor-backed disk"),
            ("vmbus/block/sda", "virtual or hypervisor-backed disk"),
        ] {
            let disk = disk_with(&dir.path().join(path), "1\n");
            assert_eq!(untrusted_reason(&disk), Some(reason), "{path}");
            assert_eq!(medium_of(&disk, 0), Medium::Unknown, "{path}");
            fs::write(disk.join("queue").join("rotational"), "0\n").unwrap();
            assert_eq!(medium_of(&disk, 0), Medium::Flash, "{path}");
        }
    }
}
