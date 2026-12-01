//! the file behind a linux loop device, from `loop/backing_file` in its sysfs directory. the device
//! topology and the key facts read it the same way.

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

/// the backing file of the loop device whose sysfs directory is `block_dir`. `None` when the
/// device has no backing file, the file cannot be read or its name no longer names the file.
pub(crate) fn backing_file(block_dir: &Path) -> Option<PathBuf> {
    backing_path(std::fs::read(block_dir.join("loop/backing_file")).ok()?)
}

/// the kernel appends exactly one newline to the raw path.
pub(crate) fn backing_path(mut bytes: Vec<u8>) -> Option<PathBuf> {
    if bytes.pop() != Some(b'\n') || bytes.first() != Some(&b'/') || bytes.contains(&0) {
        return None;
    }
    // a deleted name cannot identify the backing file in the resolving mount namespace.
    if bytes.ends_with(b" (deleted)") {
        return None;
    }
    Some(OsString::from_vec(bytes).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_backing_file_is_read_from_the_loop_directory() {
        let root = tempfile::tempdir().unwrap();
        let lo = root.path().join("loop0");
        std::fs::create_dir_all(lo.join("loop")).unwrap();
        assert_eq!(backing_file(&lo), None);
        std::fs::write(lo.join("loop/backing_file"), b"/home/ann/vault.img\n").unwrap();
        assert_eq!(
            backing_file(&lo),
            Some(PathBuf::from("/home/ann/vault.img"))
        );
        std::fs::write(
            lo.join("loop/backing_file"),
            b"/home/ann/vault.img (deleted)\n",
        )
        .unwrap();
        assert_eq!(backing_file(&lo), None);
        assert_eq!(backing_file(&root.path().join("missing")), None);
    }
}
