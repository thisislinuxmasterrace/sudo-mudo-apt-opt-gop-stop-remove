//! the `--log` file of a device run: it must not be on the device being erased, and the filesystem that
//! holds it must be a plain block device.

use std::fs::File;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use crate::log;

use super::sysfs::{read_names, sys_disk};
use super::target::{Target, sys_entry};

/// checks the log's parent before confirmation. only a filesystem whose device number
/// resolves to a plain block device is accepted.
pub(super) fn check_log(log: &Path, paths: &[PathBuf], targets: &[Target]) -> Result<(), String> {
    log::check_path(log, paths)?;
    let shown = crate::ui::shown(log);
    let dir = match log.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let meta = File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY)
        .open(dir)
        .and_then(|file| file.metadata())
        .map_err(|err| format!("{shown}: {err}"))?;
    check_log_device(&shown, meta.dev(), targets)
}

pub(super) fn check_open_log(
    path: &Path,
    log: &log::Log,
    targets: &[Target],
) -> Result<(), String> {
    let shown = crate::ui::shown(path);
    let number = log
        .filesystem_device()
        .map_err(|err| format!("{shown}: {err}"))?;
    check_log_device(&shown, number, targets)
}

fn check_log_device(shown: &str, number: u64, targets: &[Target]) -> Result<(), String> {
    let sys = sys_entry(Path::new("/sys"), number).map_err(|err| {
        format!(
            "{shown}: could not identify a block device for the log ({err}), choose another file"
        )
    })?;
    let disk = sys_disk(&sys)?;
    for target in targets {
        if overlaps(target, &sys, &disk) {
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
    Ok(())
}

/// a disk overlaps its partitions, but two partitions of one disk do not overlap.
fn overlaps(target: &Target, sys: &Path, disk: &Path) -> bool {
    target.sys == sys
        || if target.partition {
            target.disk_dir() == sys
        } else {
            target.sys == disk
        }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn log_device_overlap_checks_disk_and_partition_relationships() {
        let disk = Path::new("/sys/devices/pci/block/sdb");
        let partition = disk.join("sdb1");
        let sibling = disk.join("sdb2");
        let other_disk = Path::new("/sys/devices/pci/block/sdc");
        let disk_target = target("sdb", disk, false, 0x810);
        let partition_target = target("sdb1", &partition, true, 0x811);

        assert!(overlaps(&partition_target, &partition, disk));
        assert!(overlaps(&disk_target, &partition, disk));
        assert!(overlaps(&partition_target, disk, disk));
        assert!(!overlaps(&partition_target, &sibling, disk));
        assert!(!overlaps(&disk_target, other_disk, other_disk));
    }

    #[test]
    fn log_on_an_unidentified_filesystem_is_refused() {
        let nonexistent = nix::sys::stat::makedev(65_535, 65_535);
        let error = check_log_device("erase.log", nonexistent, &[]).unwrap_err();
        assert!(error.contains("could not identify a block device for the log"));
    }

    #[test]
    fn a_log_without_an_open_file_is_refused() {
        let path = Path::new("erase.log");
        let log = log::Log::new(path, 1, Box::new(log::test_support::Memory::default()));
        let error = check_open_log(path, &log, &[]).unwrap_err();
        assert!(error.contains("log has no file"));
    }

    #[test]
    fn log_location_under_a_selected_directory_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().to_path_buf();
        let log = target.join("erase.log");
        let error = check_log(&log, &[target], &[]).unwrap_err();
        assert!(error.contains("the log would be erased with"));
    }

    #[test]
    fn a_relative_log_name_checks_the_current_filesystem() {
        let name = format!("mudo-unwritten-log-{:016x}", rand::random::<u64>());
        let relative = Path::new(&name);
        let absolute = std::env::current_dir().unwrap().join(relative);
        let check = |path: &Path| {
            let prefix = format!("{}: ", crate::ui::shown(path));
            check_log(path, &[], &[])
                .map_err(|error| error.strip_prefix(&prefix).unwrap_or(&error).to_owned())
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
        assert!(error.contains("could not identify a block device for the log"));
    }

    #[test]
    #[ignore = "requires the disposable virtio mutation disk and a guest loop node"]
    fn log_validation_distinguishes_plain_and_virtual_block_sources() {
        let plain = std::fs::metadata("/dev/disk/by-id/virtio-mutation-probe")
            .unwrap()
            .rdev();
        let virtual_source = std::fs::metadata("/dev/loop0").unwrap().rdev();

        assert!(check_log_device("fixture.log", plain, &[]).is_ok());
        let error = check_log_device("fixture.log", virtual_source, &[]).unwrap_err();
        assert!(error.contains("log is on a virtual or stacked device"));
    }
}
