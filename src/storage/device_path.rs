//! whether a path names a device. a run that names one becomes a device run, so this is decided
//! before any other check of the paths.

use std::path::Path;

/// a link that names no device the run may use. the device run words each case as an error.
#[derive(Debug)]
#[cfg_attr(
    not(unix),
    allow(dead_code, reason = "windows names a device without links")
)]
pub(crate) enum BadLink {
    /// a link under `/dev/disk/` that does not resolve.
    Unresolved(std::io::Error),
    /// a link under `/dev/disk/` named with `..` or `.`.
    Dotted,
    /// a link to a device anywhere else, which is not followed.
    ToDevice,
}

/// a block or character device named directly. a symbolic link is not followed to a device, so a link to one
/// is refused. the exception is a link under `/dev/disk/` (by-id, by-uuid and the like) that resolves to a block
/// device: it names that device and is erased through the resolved path. a link to anything else, such as a
/// file, takes the file rules and is removed as a link, which does not touch its target.
#[cfg(unix)]
pub(crate) fn names_device(path: &Path) -> Result<bool, BadLink> {
    use std::os::unix::fs::FileTypeExt;
    use std::path::Component;

    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return Ok(false);
    };
    if meta.file_type().is_symlink() {
        let under_disk = path.starts_with("/dev/disk");
        let target = match std::fs::metadata(path) {
            Ok(target) => target,
            Err(err) if under_disk || parent_under_dev_disk(path) => {
                return Err(BadLink::Unresolved(err));
            }
            Err(_) => return Ok(false),
        };
        if under_disk && target.file_type().is_block_device() {
            if path
                .components()
                .any(|part| matches!(part, Component::ParentDir | Component::CurDir))
            {
                return Err(BadLink::Dotted);
            }
            return Ok(true);
        }
        if target.file_type().is_block_device() || target.file_type().is_char_device() {
            return Err(BadLink::ToDevice);
        }
        return Ok(false);
    }
    Ok(meta.file_type().is_block_device() || meta.file_type().is_char_device())
}

#[cfg(unix)]
fn parent_under_dev_disk(path: &Path) -> bool {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::canonicalize(parent).is_ok_and(|real| real.starts_with("/dev/disk"))
}

/// windows physical drives and volumes are named `\\.\...`.
#[cfg(not(unix))]
pub(crate) fn names_device(path: &Path) -> Result<bool, BadLink> {
    Ok(path.to_string_lossy().starts_with(r"\\.\"))
}
