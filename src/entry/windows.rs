//! read the selected entry's metadata without following a reparse point.

use std::fs::{Metadata, OpenOptions};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE,
};

pub(super) fn opened_metadata(path: &Path, initial: &Metadata) -> Option<Metadata> {
    open(path, initial).map(|(_, meta)| meta)
}

fn open(path: &Path, initial: &Metadata) -> Option<(std::fs::File, Metadata)> {
    if (!initial.is_file() && !initial.is_dir())
        || initial.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    {
        return None;
    }
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        // attributes only: no-recall keeps an offline or cloud-backed file where it is.
        .custom_flags(
            FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
        )
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if (!meta.is_file() && !meta.is_dir())
        || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    {
        return None;
    }
    Some((file, meta))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entry::counted_metadata;

    #[test]
    fn file_and_directory_metadata_come_from_open_handles() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        std::fs::write(&path, b"data").unwrap();
        for path in [path.as_path(), dir.path()] {
            let initial = std::fs::symlink_metadata(path).unwrap();
            let opened = opened_metadata(path, &initial).unwrap();
            assert_eq!(opened.is_file(), initial.is_file());
            assert_eq!(opened.is_dir(), initial.is_dir());
            if opened.is_file() {
                assert_eq!(opened.len(), 4);
            }
        }
    }

    #[test]
    fn native_compression_is_counted_by_the_preview() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("compressed");
        std::fs::write(&path, vec![b'x'; 128 * 1024]).unwrap();
        let output = std::process::Command::new("compact.exe")
            .args(["/c", "/i"])
            .arg(&path)
            .output()
            .unwrap();
        assert!(output.status.success());
        let meta = counted_metadata(&path).unwrap();
        assert!(crate::storage::compressed_in(&meta));
        let parts = crate::preview::summarize(&[path], false, &[], false);
        assert_eq!(parts[0].compressed, 1);
    }

    #[test]
    fn replacing_a_file_with_a_symlink_never_supplies_the_targets_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        let link = dir.path().join("link");
        std::fs::write(&target, b"data").unwrap();
        std::fs::write(&link, b"selected").unwrap();
        let before = std::fs::symlink_metadata(&link).unwrap();
        std::fs::remove_file(&link).unwrap();
        if std::os::windows::fs::symlink_file(&target, &link).is_err() {
            return;
        }
        let initial = std::fs::symlink_metadata(&link).unwrap();
        assert!(opened_metadata(&link, &initial).is_none());
        assert!(opened_metadata(&link, &before).is_none());
        assert!(counted_metadata(&link).unwrap().is_symlink());
        let facts = crate::assessment::target::observe(&link);
        assert!(facts.volume.filesystem.is_none());
    }
}
