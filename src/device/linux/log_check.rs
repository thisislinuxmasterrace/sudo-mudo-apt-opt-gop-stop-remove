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
