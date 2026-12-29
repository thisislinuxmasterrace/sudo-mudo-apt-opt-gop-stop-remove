//! a device named on the command line: the path as typed and as resolved, its sysfs entry, and the checks
//! that need only these names (the same device listed twice, a disk together with its own partition).

use std::fs;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};

use super::partitions;
use super::refusal::{not_block, virtual_device};
use super::sysfs::read_required;
use crate::run::refusal::plain;
use crate::ui::error::Error;

/// a device named on the command line. `shown` is the path as typed, `path` is the resolved node.
pub(super) struct Target {
    pub(super) shown: PathBuf,
    pub(super) typed: String,
    pub(super) path: PathBuf,
    pub(super) name: String,
    /// the sysfs directory of the device, resolved (a partition's is under its disk).
    pub(super) sys: PathBuf,
    pub(super) partition: bool,
    pub(super) rdev: u64,
}

impl Target {
    pub(super) fn resolve(shown: &Path) -> Result<Self, Error> {
        let text = |text: String| plain(format!("{}: {text}", crate::ui::shown(shown)));
        let typed = shown
            .to_str()
            .ok_or_else(|| {
                text("the path is not valid utf-8, it cannot be typed to confirm".to_owned())
            })?
            .to_owned();
        if !confirmable(&typed) {
            return Err(text(
                "the device path cannot be typed unambiguously, use another name for the device"
                    .to_owned(),
            ));
        }
        let path = fs::canonicalize(shown).map_err(|err| text(err.to_string()))?;
        let meta = fs::metadata(&path).map_err(|err| text(err.to_string()))?;
        if !meta.file_type().is_block_device() {
            return Err(not_block(shown));
        }
        // the sysfs entry comes from the device number of the node, not from its file name: a node
        // can carry any name.
        let sys = sys_entry(Path::new("/sys"), meta.rdev()).map_err(text)?;
        let name = sys
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| text("unexpected sysfs entry".to_owned()))?
            .to_owned();
        if sys.components().any(|part| part.as_os_str() == "virtual") {
            return Err(virtual_device(shown));
        }
        let partition = sys
            .join("partition")
            .try_exists()
            .map_err(|err| text(format!("could not read {}: {err}", crate::ui::shown(&sys))))?;
        Ok(Self {
            shown: shown.to_path_buf(),
            typed,
            path,
            name,
            sys,
            partition,
            rdev: meta.rdev(),
        })
    }

    /// the sysfs directory of the whole disk: the device itself, or the parent of a partition.
    pub(super) fn disk_dir(&self) -> PathBuf {
        if self.partition {
            self.sys
                .parent()
                .map_or_else(|| self.sys.clone(), Path::to_path_buf)
        } else {
            self.sys.clone()
        }
    }

    pub(super) fn disk_name(&self) -> String {
        self.disk_dir()
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
    }

    /// compares a selected device with another target or a device holding the log.
    pub(super) fn overlaps(&self, sys: &Path, disk: &Path) -> Result<bool, String> {
        let selected_disk = self.disk_dir();
        if self.sys == sys || self.sys == disk || selected_disk == sys {
            return Ok(true);
        }
        if selected_disk != disk {
            if sys.parent() == Some(selected_disk.as_path()) {
                return Err(format!(
                    "could not identify the partition at {}",
                    crate::ui::shown(sys)
                ));
            }
            return Ok(false);
        }
        partitions::overlap(disk, &self.sys, sys)
    }
}

/// a relative node name must not let an ordinary yes, refusal or details request confirm an erase.
fn confirmable(typed: &str) -> bool {
    !typed.is_empty()
        && typed.trim() == typed
        && crate::ui::shown_str(typed) == typed
        && !matches!(
            typed.to_ascii_lowercase().as_str(),
            "?" | "n" | "no" | "y" | "yes"
        )
}

/// two selections on the same disk must be provably disjoint.
pub(super) fn overlap_error(targets: &[Target]) -> Option<String> {
    for (index, target) in targets.iter().enumerate() {
        for other in &targets[..index] {
            if target.shown == other.shown || target.rdev == other.rdev {
                return Some(format!(
                    "{}: the same device is listed more than once",
                    crate::ui::shown(&target.shown)
                ));
            }
            match target.overlaps(&other.sys, &other.disk_dir()) {
                Ok(false) => {}
                Ok(true) => {
                    return Some(format!(
                        "{}: the disk or partition overlaps {}",
                        crate::ui::shown(&target.shown),
                        crate::ui::shown(&other.shown)
                    ));
                }
                Err(err) => return Some(format!("{}: {err}", crate::ui::shown(&target.shown))),
            }
        }
    }
    None
}

/// the sysfs directory of the block device `rdev`, resolved through `{sys_root}/dev/block/major:minor`.
/// its `dev` file must name the same numbers, so an entry that does not match is refused, not trusted.
pub(super) fn sys_entry(sys_root: &Path, rdev: u64) -> Result<PathBuf, String> {
    let number = format!("{}:{}", libc::major(rdev), libc::minor(rdev));
    let link = sys_root.join("dev/block").join(&number);
    let sys = fs::canonicalize(&link)
        .map_err(|err| format!("no sysfs entry for device {number}: {err}"))?;
    let dev = read_required(&sys.join("dev"))?;
    if dev != number {
        return Err(format!(
            "the sysfs entry {} is device {dev}, not {number}",
            crate::ui::shown(&sys)
        ));
    }
    Ok(sys)
}

/// node of a device or partition by its kernel name.
pub(super) fn node_of(name: &str) -> PathBuf {
    Path::new("/dev").join(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;

    #[test]
    fn kernel_node_name_is_looked_up_under_dev() {
        assert_eq!(node_of("vda1"), Path::new("/dev/vda1"));
    }

    fn target(name: &str, sys: &str, partition: bool, rdev: u64) -> Target {
        Target {
            shown: PathBuf::from(format!("/dev/{name}")),
            typed: format!("/dev/{name}"),
            path: PathBuf::from(format!("/dev/{name}")),
            name: name.to_owned(),
            sys: PathBuf::from(sys),
            partition,
            rdev,
        }
    }

    #[test]
    fn a_disk_and_its_partition_overlap_but_another_disk_does_not() {
        let disk = target("sdb", "/sys/devices/pci/block/sdb", false, 0x800);
        let part = target("sdb1", "/sys/devices/pci/block/sdb/sdb1", true, 0x801);
        let part2 = target("sdb2", "/sys/devices/pci/block/sdb/sdb2", true, 0x802);
        let other = target("sdc", "/sys/devices/pci/block/sdc", false, 0x820);

        assert!(overlap_error(&[disk, part]).is_some());
        assert!(overlap_error(&[part2, other]).is_none());
        let first = target("sdb", "/sys/devices/pci/block/sdb", false, 0x800);
        let second = target("sdb", "/sys/devices/pci/block/sdb", false, 0x800);
        assert!(overlap_error(&[first, second]).is_some());
    }

    #[test]
    fn only_known_disjoint_siblings_can_be_selected_together() {
        let disk = tempfile::tempdir().unwrap();
        let disk = disk.path();
        fs::write(disk.join("size"), "100\n").unwrap();
        let pair = || {
            [1, 2].map(|index| {
                let name = format!("sdb{index}");
                let sys = disk.join(&name);
                target(&name, sys.to_str().unwrap(), true, 0x810 + index)
            })
        };
        for part in pair() {
            fs::create_dir(&part.sys).unwrap();
            fs::write(part.sys.join("size"), "20\n").unwrap();
        }
        fs::write(disk.join("sdb1/start"), "1\n").unwrap();
        assert!(overlap_error(&pair()).unwrap().contains("sdb2/start"));
        fs::write(disk.join("sdb2/start"), "20\n").unwrap();
        assert!(overlap_error(&pair()).unwrap().contains("overlaps"));
        fs::write(disk.join("sdb2/start"), "21\n").unwrap();
        assert!(overlap_error(&pair()).is_none());
    }

    #[test]
    fn a_repeated_name_cannot_select_two_devices_if_the_alias_changes() {
        let mut first = target("sdb", "/sys/devices/pci/block/sdb", false, 0x810);
        let mut second = target("sdc", "/sys/devices/pci/block/sdc", false, 0x820);
        first.shown = "/dev/disk/by-id/id".into();
        second.shown = first.shown.clone();
        assert!(overlap_error(&[first, second]).is_some());
    }

    #[test]
    fn duplicate_device_number_under_distinct_names_is_refused() {
        let first = target("sdb", "/sys/devices/pci/block/sdb", false, 0x810);
        let second = target("sdc", "/sys/devices/pci/block/sdc", false, 0x810);
        let expected = format!(
            "{}: the same device is listed more than once",
            crate::ui::shown(&second.shown)
        );

        assert_eq!(
            overlap_error(&[first, second]).as_deref(),
            Some(expected.as_str())
        );
    }

    #[test]
    fn ambiguous_answers_and_escaped_paths_cannot_confirm_a_device() {
        for name in [
            "",
            "?",
            "n",
            "NO",
            "y",
            "Yes",
            " disk",
            "disk ",
            "disk\t1",
            "disk\n1",
            "disk\u{202e}1",
        ] {
            assert!(!confirmable(name), "{name:?}");
        }
        for name in ["/dev/sdb", "./no", "/dev/disk/by-label/disk 1", "disk.1"] {
            assert!(confirmable(name), "{name:?}");
        }
    }

    #[test]
    fn resolve_refuses_a_regular_file() {
        let file = tempfile::NamedTempFile::new().unwrap();

        let err = Target::resolve(file.path()).err().unwrap().what.to_string();

        assert!(err.ends_with(" is not a block device"), "{err}");
    }

    #[test]
    fn resolve_refuses_a_path_with_invalid_utf8() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(std::ffi::OsStr::from_bytes(b"device-\xff"));

        let err = Target::resolve(&path).err().unwrap().what.to_string();

        assert!(
            err.ends_with(": the path is not valid utf-8, it cannot be typed to confirm"),
            "{err}"
        );
    }

    /// a sysfs tree with one disk, `sdb` (8:16), and its partition `sdb1` whose `dev` file says `dev1`.
    fn fake_sysfs(dev1: &str) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let disk = root.path().join("devices/pci/block/sdb");
        fs::create_dir_all(disk.join("sdb1")).unwrap();
        fs::write(disk.join("dev"), "8:16\n").unwrap();
        fs::write(disk.join("sdb1/dev"), format!("{dev1}\n")).unwrap();
        fs::create_dir_all(root.path().join("dev/block")).unwrap();
        std::os::unix::fs::symlink(&disk, root.path().join("dev/block/8:16")).unwrap();
        std::os::unix::fs::symlink(disk.join("sdb1"), root.path().join("dev/block/8:17")).unwrap();
        root
    }

    #[test]
    fn sysfs_entry_is_found_by_major_and_minor() {
        let root = fake_sysfs("8:17");

        let disk = sys_entry(root.path(), libc::makedev(8, 16)).unwrap();
        let part = sys_entry(root.path(), libc::makedev(8, 17)).unwrap();

        assert!(disk.ends_with("devices/pci/block/sdb"));
        assert!(part.ends_with("devices/pci/block/sdb/sdb1"));
    }

    #[test]
    fn sysfs_entry_whose_dev_file_differs_is_refused() {
        let root = fake_sysfs("8:18");

        let err = sys_entry(root.path(), libc::makedev(8, 17)).unwrap_err();

        assert!(err.contains("is device 8:18, not 8:17"), "{err}");
    }

    #[test]
    fn missing_sysfs_entry_is_refused() {
        let root = fake_sysfs("8:17");

        let err = sys_entry(root.path(), libc::makedev(8, 32)).unwrap_err();

        assert!(err.contains("no sysfs entry for device 8:32"), "{err}");
    }
}
