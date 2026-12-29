//! leaf policy shared by preview, advisory facts and erase.

use std::fs::Metadata;
use std::path::Path;

#[cfg(windows)]
mod windows;

#[cfg(all(test, windows))]
pub(crate) use tests::Fixture as ReparseFixture;

/// windows uses file attributes from a handle opened without recalling offline data.
pub(crate) fn counted_metadata(path: &Path) -> std::io::Result<Metadata> {
    let meta = std::fs::symlink_metadata(path)?;
    #[cfg(windows)]
    if let Some(opened) = windows::opened_metadata(path, &meta) {
        return Ok(opened);
    }
    Ok(meta)
}

#[cfg(windows)]
pub(crate) fn is_unsupported_reparse(meta: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 && !meta.file_type().is_symlink()
}

#[cfg(not(windows))]
pub(crate) fn is_unsupported_reparse(_meta: &Metadata) -> bool {
    false
}

#[cfg(all(test, windows))]
mod tests;
