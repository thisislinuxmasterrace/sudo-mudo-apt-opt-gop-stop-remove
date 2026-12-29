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
pub(crate) fn names_device(given: &Path) -> Result<bool, BadLink> {
    use std::os::unix::fs::FileTypeExt;

    // a trailing slash or dot would follow a directory link during lstat. check the same
    // entry the file erase would use, but keep the original spelling for the link policy.
    let normalized = crate::paths::normalize(given);
    let path = normalized.as_path();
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
            if dotted(given) {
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

/// `Path::components` drops interior dots even on a path that has not been normalized.
#[cfg(unix)]
fn dotted(path: &Path) -> bool {
    path.as_os_str()
        .as_encoded_bytes()
        .split(|&byte| byte == b'/')
        .any(|part| matches!(part, b"." | b".."))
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn dot_segments_survive_the_link_policy_check() {
        for path in [
            "/dev/./disk/by-id/name",
            "/dev/disk/by-id/./name",
            "/dev/disk/by-id/../by-id/name",
            "/dev/disk/by-id/name/.",
        ] {
            assert!(dotted(Path::new(path)), "{path}");
        }
        for path in ["/dev/disk/by-id/name.1", "/dev/disk//by-id/..label"] {
            assert!(!dotted(Path::new(path)), "{path}");
        }
    }
}
