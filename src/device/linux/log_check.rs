//! the `--log` file of a device run: it must not be on the device being erased, and the filesystem that
//! holds it must be on plain block devices.

use std::fs::{self, File};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use crate::document::{Code, Refusal};
use crate::log;
use crate::storage::mountinfo::{self, Entry};

use super::sysfs::{read_names, sys_disk};
use super::target::{Target, sys_entry};

/// checks the log's parent before confirmation. a device that holds the log, or a filesystem whose
/// devices cannot be told, is a place the log cannot be created.
pub(super) fn check_log(log: &Path, paths: &[PathBuf], targets: &[Target]) -> Result<(), Refusal> {
    log::check_path(log, paths)?;
    let shown = crate::ui::shown(log);
    let dir = match log.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let dir = File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY)
        .open(dir)
        .map_err(|err| format!("{shown}: {err}"))
        .map_err(unusable)?;
    check_log_file(&shown, &dir, targets).map_err(unusable)
}

pub(super) fn check_open_log(
    path: &Path,
    log: &log::Log,
    targets: &[Target],
) -> Result<(), Refusal> {
    let shown = crate::ui::shown(path);
    log.with_file(|file| check_log_file(&shown, file, targets))
        .map_err(|err| format!("{shown}: {err}"))
        .and_then(|checked| checked)
        .map_err(unusable)
}

fn unusable(text: String) -> Refusal {
    Refusal::new(Code::LogCreateFailed, text)
}

/// only a filesystem on plain disks or partitions is accepted. a block filesystem names its device in the
/// device number of `file`. btrfs reports an anonymous number (major 0): its devices are then the members
/// that sysfs lists for the btrfs filesystem holding the source of the open file's mount. every other
/// filesystem with an anonymous number (tmpfs, overlay, nfs, zfs and the like) is refused.
fn check_log_file(shown: &str, file: &File, targets: &[Target]) -> Result<(), String> {
    let number = file
        .metadata()
        .map_err(|err| format!("{shown}: {err}"))?
        .dev();
    let members = if libc::major(number) == 0 {
        anonymous_members(file)
    } else {
        sys_entry(Path::new("/sys"), number).map(|sys| vec![sys])
    }
    .map_err(|err| {
        format!(
            "{shown}: could not identify a block device for the log ({err}), choose another file"
        )
    })?;
    check_members(shown, &members, targets)
}

fn anonymous_members(file: &File) -> Result<Vec<PathBuf>, String> {
    let table =
        mountinfo::read_table().map_err(|err| format!("could not read the mount table: {err}"))?;
    mount_members(
        Path::new("/sys"),
        mountinfo::entry_for_file(&table, file).as_ref(),
        block_number,
    )
}

fn block_number(node: &Path) -> Result<u64, String> {
    let meta = fs::metadata(node).map_err(|err| format!("{}: {err}", crate::ui::shown(node)))?;
    if !meta.file_type().is_block_device() {
        return Err(format!("{} is not a block device", crate::ui::shown(node)));
    }
    Ok(meta.rdev())
}

/// the sysfs entries of the devices under a mount whose device number is anonymous. only btrfs is
/// resolved, through its mount source; `number_of` gives the device number of that source.
fn mount_members(
    sys_root: &Path,
    entry: Option<&Entry>,
    number_of: impl Fn(&Path) -> Result<u64, String>,
) -> Result<Vec<PathBuf>, String> {
    let entry = entry.ok_or_else(|| "the mount table does not show its mount".to_owned())?;
    if entry.fs_type != "btrfs" {
        return Err(format!("{} reports no block device", entry.fs_type));
    }
    if !entry.source.is_absolute() {
        return Err(format!(
            "the btrfs source {} is not a device",
            crate::ui::shown(&entry.source)
        ));
    }
    let source = sys_entry(sys_root, number_of(&entry.source)?)?;
    btrfs_members(sys_root, &source)
}

/// every device of the one btrfs filesystem that lists `source` (a canonical sysfs entry) as a member.
/// entries of `fs/btrfs` without a `devices` directory (such as `features`) are not filesystems.
fn btrfs_members(sys_root: &Path, source: &Path) -> Result<Vec<PathBuf>, String> {
    let root = sys_root.join("fs/btrfs");
    let mut found = None;
    for name in read_names(&root)? {
        let devices = root.join(name).join("devices");
        let listed = devices
            .try_exists()
            .map_err(|err| format!("could not read {}: {err}", crate::ui::shown(&devices)))?;
        if !listed {
            continue;
        }
        let mut members = read_names(&devices)?
            .into_iter()
            .map(|member| {
                let link = devices.join(member);
                fs::canonicalize(&link)
                    .map_err(|err| format!("could not read {}: {err}", crate::ui::shown(&link)))
            })
            .collect::<Result<Vec<_>, _>>()?;
        if members.iter().any(|member| member == source) {
            if found.is_some() {
                return Err(format!(
                    "{} is listed in more than one btrfs filesystem",
                    crate::ui::shown(source)
                ));
            }
            members.sort();
            found = Some(members);
        }
    }
    found.ok_or_else(|| {
        format!(
            "{} is not listed as a member of a btrfs filesystem",
            crate::ui::shown(source)
        )
    })
}

/// each device that holds the log must be a plain disk or partition, and none may overlap a target.
fn check_members(shown: &str, members: &[PathBuf], targets: &[Target]) -> Result<(), String> {
    for sys in members {
        let disk = sys_disk(sys)?;
        for target in targets {
            if target
                .overlaps(sys, &disk)
                .map_err(|err| format!("{shown}: cannot check the log device: {err}"))?
            {
                return Err(format!(
                    "{shown}: the log would be on {}, choose another file",
                    crate::ui::shown(&target.shown)
                ));
            }
        }
        if disk.starts_with("/sys/devices/virtual/block")
            || !read_names(&disk.join("slaves"))?.is_empty()
        {
            return Err(format!(
                "{shown}: the log is on a virtual or stacked device, choose another file"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const UUID: &str = "0a1b2c3d-4e5f-6071-8293-a4b5c6d7e8f9";
    const OTHER_UUID: &str = "f9e8d7c6-b5a4-9382-7160-5f4e3d2c1b0a";

    fn target(name: &str, sys: &Path, partition: bool, rdev: u64) -> Target {
        let typed = format!("/dev/{name}");
        Target {
            shown: PathBuf::from(&typed),
            path: PathBuf::from(&typed),
            typed,
            name: name.to_owned(),
            sys: sys.to_path_buf(),
            partition,
            rdev,
        }
    }

    /// a synthetic sysfs: disks `sdb` (with partitions `sdb1`, `sdb2`), `sdc`, `sdd` and `sde`; one btrfs
    /// filesystem on `sdb1` and `sdc`, another on `sdd`, and the `features` entry that is not a filesystem.
    struct Sysfs {
        dir: tempfile::TempDir,
    }

    impl Sysfs {
        fn new() -> Self {
            let sysfs = Self {
                dir: tempfile::tempdir().unwrap(),
            };
            for (name, dev) in [
                ("sdb", "8:16"),
                ("sdc", "8:32"),
                ("sdd", "8:48"),
                ("sde", "8:64"),
            ] {
                sysfs.device(name, dev, false);
            }
            sysfs.device("sdb/sdb1", "8:17", true);
            sysfs.device("sdb/sdb2", "8:18", true);
            fs::write(sysfs.sys("sdb/size"), "128\n").unwrap();
            fs::write(sysfs.sys("sdb/sdb1/start"), "16\n").unwrap();
            fs::write(sysfs.sys("sdb/sdb2/start"), "48\n").unwrap();
            fs::create_dir_all(sysfs.root().join("fs/btrfs/features")).unwrap();
            sysfs.member(UUID, "sdb/sdb1");
            sysfs.member(UUID, "sdc");
            sysfs.member(OTHER_UUID, "sdd");
            sysfs
        }

        fn root(&self) -> PathBuf {
            fs::canonicalize(self.dir.path()).unwrap()
        }

        fn sys(&self, path: &str) -> PathBuf {
            self.root().join("devices/pci/block").join(path)
        }

        fn device(&self, path: &str, dev: &str, partition: bool) {
            let sys = self.sys(path);
            fs::create_dir_all(&sys).unwrap();
            fs::write(sys.join("dev"), format!("{dev}\n")).unwrap();
            if partition {
                fs::write(sys.join("partition"), "1\n").unwrap();
                fs::write(sys.join("size"), "32\n").unwrap();
            } else {
                fs::create_dir(sys.join("slaves")).unwrap();
            }
            let links = self.root().join("dev/block");
            fs::create_dir_all(&links).unwrap();
            std::os::unix::fs::symlink(&sys, links.join(dev)).unwrap();
        }

        fn member(&self, uuid: &str, path: &str) {
            let devices = self.root().join("fs/btrfs").join(uuid).join("devices");
            fs::create_dir_all(&devices).unwrap();
            let name = Path::new(path).file_name().unwrap();
            std::os::unix::fs::symlink(self.sys(path), devices.join(name)).unwrap();
        }
    }

    fn mount(fs_type: &str, source: &str) -> Entry {
        Entry {
            dev: "0:42".to_owned(),
            point: PathBuf::from("/var/log"),
            fs_type: fs_type.to_owned(),
            source: PathBuf::from(source),
            options: String::new(),
        }
    }

    #[test]
    fn log_device_overlap_checks_disk_and_partition_relationships() {
        let sysfs = Sysfs::new();
        let disk = &sysfs.sys("sdb");
        let partition = disk.join("sdb1");
        let sibling = disk.join("sdb2");
        let other_disk = &sysfs.sys("sdc");
        let disk_target = target("sdb", disk, false, 0x810);
        let partition_target = target("sdb1", &partition, true, 0x811);

        assert!(partition_target.overlaps(&partition, disk).unwrap());
        assert!(disk_target.overlaps(&partition, disk).unwrap());
        assert!(partition_target.overlaps(disk, disk).unwrap());
        assert!(!partition_target.overlaps(&sibling, disk).unwrap());
        assert!(partition_target.overlaps(&sibling, &sibling).is_err());
        assert!(!disk_target.overlaps(other_disk, other_disk).unwrap());
    }

    #[test]
    fn a_log_on_an_overlapping_or_uncertain_sibling_is_refused() {
        let sysfs = Sysfs::new();
        let targets = [target("sdb1", &sysfs.sys("sdb/sdb1"), true, 0x811)];
        let members = [sysfs.sys("sdb/sdb2")];
        let check = || check_members("erase.log", &members, &targets);
        assert!(check().is_ok());
        fs::write(members[0].join("start"), "47\n").unwrap();
        assert!(check().unwrap_err().contains("log would be on /dev/sdb1"));
        fs::write(members[0].join("size"), "unknown\n").unwrap();
        assert!(check().unwrap_err().contains("cannot check the log device"));
    }

    #[test]
    fn btrfs_members_are_every_device_of_the_filesystem_holding_the_source() {
        let sysfs = Sysfs::new();
        let root = sysfs.root();

        assert_eq!(
            btrfs_members(&root, &sysfs.sys("sdb/sdb1")).unwrap(),
            [sysfs.sys("sdb/sdb1"), sysfs.sys("sdc")]
        );
        assert_eq!(
            btrfs_members(&root, &sysfs.sys("sdc")).unwrap(),
            [sysfs.sys("sdb/sdb1"), sysfs.sys("sdc")]
        );
        assert_eq!(
            btrfs_members(&root, &sysfs.sys("sdd")).unwrap(),
            [sysfs.sys("sdd")]
        );
        let error = btrfs_members(&root, &sysfs.sys("sde")).unwrap_err();
        assert!(error.contains("is not listed as a member of a btrfs filesystem"));
    }

    #[test]
    fn btrfs_members_fail_closed_on_ambiguous_or_missing_inventory() {
        let sysfs = Sysfs::new();
        sysfs.member(OTHER_UUID, "sdc");
        let error = btrfs_members(&sysfs.root(), &sysfs.sys("sdc")).unwrap_err();
        assert!(error.contains("more than one btrfs filesystem"));

        let empty = tempfile::tempdir().unwrap();
        assert!(btrfs_members(empty.path(), &sysfs.sys("sdc")).is_err());
    }

    #[test]
    fn anonymous_mounts_resolve_only_btrfs_device_sources() {
        let sysfs = Sysfs::new();
        let root = sysfs.root();
        let number_of = |source: &Path| {
            if source == Path::new("/dev/sdb1") {
                Ok(nix::sys::stat::makedev(8, 17))
            } else {
                Err(format!("{} is not a block device", source.display()))
            }
        };

        assert_eq!(
            mount_members(&root, Some(&mount("btrfs", "/dev/sdb1")), number_of).unwrap(),
            [sysfs.sys("sdb/sdb1"), sysfs.sys("sdc")]
        );
        let refused = [
            (None, "does not show its mount"),
            (
                Some(mount("zfs", "tank/home")),
                "zfs reports no block device",
            ),
            (
                Some(mount("tmpfs", "tmpfs")),
                "tmpfs reports no block device",
            ),
            (Some(mount("btrfs", "none")), "is not a device"),
            (Some(mount("btrfs", "/dev/sdz")), "is not a block device"),
        ];
        for (entry, expected) in refused {
            let error = mount_members(&root, entry.as_ref(), number_of).unwrap_err();
            assert!(error.contains(expected), "{error}");
        }
    }

    #[test]
    fn a_btrfs_log_is_refused_when_any_member_is_a_target_or_stacked() {
        let sysfs = Sysfs::new();
        let members = [sysfs.sys("sdb/sdb1"), sysfs.sys("sdc")];
        let refused = [
            target("sdc", &sysfs.sys("sdc"), false, 0x820),
            target("sdb", &sysfs.sys("sdb"), false, 0x810),
            target("sdb1", &sysfs.sys("sdb/sdb1"), true, 0x811),
        ];
        for target in refused {
            let error = check_members("erase.log", &members, &[target]).unwrap_err();
            assert!(error.contains("the log would be on /dev/sd"), "{error}");
        }

        let sibling = target("sdb2", &sysfs.sys("sdb/sdb2"), true, 0x812);
        let other = target("sdd", &sysfs.sys("sdd"), false, 0x830);
        assert!(check_members("erase.log", &members, &[sibling, other]).is_ok());

        fs::create_dir(sysfs.sys("sdc/slaves/dm-0")).unwrap();
        let error = check_members("erase.log", &members, &[]).unwrap_err();
        assert!(error.contains("the log is on a virtual or stacked device"));
    }

    #[test]
    fn log_on_procfs_is_refused() {
        let dir = File::open("/proc").unwrap();
        let error = check_log_file("erase.log", &dir, &[]).unwrap_err();
        assert!(error.contains("could not identify a block device for the log"));
        assert!(error.contains("proc reports no block device"), "{error}");
    }

    #[test]
    fn a_log_without_an_open_file_is_refused() {
        let path = Path::new("erase.log");
        let log = log::Log::new(path, Box::new(log::test_support::Memory::default()));
        let error = check_open_log(path, &log, &[]).unwrap_err();
        assert!(error.text.contains("log has no file"));
        assert_eq!(error.code, Code::LogCreateFailed);
    }

    #[test]
    fn log_location_under_a_selected_directory_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().to_path_buf();
        let log = target.join("erase.log");
        let error = check_log(&log, &[target], &[]).unwrap_err();
        assert!(error.text.contains("the log would be erased with"));
        assert_eq!(error.code, Code::LogInsideTarget);
    }

    #[test]
    fn a_relative_log_name_checks_the_current_filesystem() {
        let name = format!("mudo-unwritten-log-{:016x}", rand::random::<u64>());
        let relative = Path::new(&name);
        let absolute = std::env::current_dir().unwrap().join(relative);
        let check = |path: &Path| {
            let prefix = format!("{}: ", crate::ui::shown(path));
            check_log(path, &[], &[]).map_err(|error| {
                error
                    .text
                    .strip_prefix(&prefix)
                    .unwrap_or(&error.text)
                    .to_owned()
            })
        };

        assert_eq!(check(relative), check(&absolute));
    }

    #[test]
    fn log_check_uses_the_specified_parent_filesystem() {
        let path = PathBuf::from(format!(
            "/proc/mudo-unwritten-log-{:016x}",
            rand::random::<u64>()
        ));
        let error = check_log(&path, &[], &[]).unwrap_err();
        assert!(
            error
                .text
                .contains("could not identify a block device for the log")
        );
    }

    #[test]
    #[ignore = "requires the disposable virtio mutation disk and a guest loop node"]
    fn log_validation_distinguishes_plain_and_virtual_block_sources() {
        let sys = |node: &str| {
            let number = fs::metadata(node).unwrap().rdev();
            sys_entry(Path::new("/sys"), number).unwrap()
        };
        let plain = sys("/dev/disk/by-id/virtio-mutation-probe");
        let virtual_source = sys("/dev/loop0");

        assert!(check_members("fixture.log", &[plain], &[]).is_ok());
        let error = check_members("fixture.log", &[virtual_source], &[]).unwrap_err();
        assert!(error.contains("log is on a virtual or stacked device"));
    }
}
