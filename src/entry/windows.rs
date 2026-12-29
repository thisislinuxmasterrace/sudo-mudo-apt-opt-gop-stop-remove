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

pub(crate) fn open(path: &Path, initial: &Metadata) -> Option<(std::fs::File, Metadata)> {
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
