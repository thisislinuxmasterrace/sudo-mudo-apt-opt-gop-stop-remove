use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io;
use std::iter::once;
use std::mem::{offset_of, size_of};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::ptr;

use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_READONLY,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_BASIC_INFO, FILE_DISPOSITION_FLAG_DELETE,
    FILE_DISPOSITION_FLAG_POSIX_SEMANTICS, FILE_DISPOSITION_INFO, FILE_DISPOSITION_INFO_EX,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_NAME_NORMALIZED,
    FILE_READ_ATTRIBUTES, FILE_RENAME_INFO, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    FILE_WRITE_ATTRIBUTES, FileBasicInfo, FileDispositionInfo, FileDispositionInfoEx,
    FileRenameInfo, GetFileInformationByHandle, GetFinalPathNameByHandleW,
    MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW, SetFileInformationByHandle, VOLUME_NAME_DOS,
    VOLUME_NAME_GUID,
};

pub use super::console::set_interrupt_handler;

#[path = "windows_identity.rs"]
mod identity;
pub use identity::{FileId, file_id_of, filesystem_name_of};
#[path = "windows_restart.rs"]
mod restart;
pub use restart::{Holder, holder_session, holders};

/// access for `open_for_erase`: read and write to overwrite, delete to unlink later.
const ERASE_ACCESS: u32 = GENERIC_READ | GENERIC_WRITE | DELETE;
/// full sharing, so our handles never block other normal handles.
const SHARE_ALL: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
const PATH_ATTEMPTS: usize = 3;

/// the refusal of a reparse point that reports a cloud or offline placeholder flag.
pub(crate) const PLACEHOLDER_REFUSAL: &str =
    "cloud or offline placeholder, refusing to erase it; delete it through its service";

/// shows cloud placeholders to this process as what they are: reparse points with their placeholder
/// attributes. windows may disguise a placeholder as a plain file to some processes, and such a
/// file would be overwritten instead of refused, and its sync service could upload the result. set
/// once, before any path is looked at; the threads of the process start in this mode. returns false
/// when windows refused the mode.
pub(crate) fn expose_placeholders() -> bool {
    use windows_sys::Wdk::Storage::FileSystem::RtlSetProcessPlaceholderCompatibilityMode;

    /// `PHCM_EXPOSE_PLACEHOLDERS` of ntifs.h; a negative return is one of its errors.
    const EXPOSE: i8 = 2;
    static VISIBLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *VISIBLE.get_or_init(|| {
        // safety: the call takes the mode by value and changes only this process's placeholder mode.
        unsafe { RtlSetProcessPlaceholderCompatibilityMode(EXPOSE) >= 0 }
    })
}

/// opens `path` for overwriting, with read, write and delete access.
pub fn open_for_erase(path: &Path) -> io::Result<File> {
    // open the entry itself, not a link it may have been replaced with since the check
    let file = fault_io!(
        "create_file",
        OpenOptions::new()
            .access_mode(ERASE_ACCESS)
            .share_mode(SHARE_ALL)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
    )?;
    let meta = file.metadata()?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        if !crate::storage::placeholder_of(&meta).is_empty() {
            return Err(io::Error::other(PLACEHOLDER_REFUSAL));
        }
        return Err(io::Error::other(
            "entry is a link or reparse point (for example a cloud file), refusing to overwrite it",
        ));
    }
    Ok(file)
}

/// opens `path` with delete access only, for `posix_delete`. the entry itself is opened, so a
/// link swapped in for the file is never followed: deleting the target would reach outside the tree.
pub fn open_for_delete(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .access_mode(DELETE | FILE_READ_ATTRIBUTES)
        .share_mode(SHARE_ALL)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::other(
            "entry is a link or reparse point, not deleting it through a handle",
        ));
    }
    Ok(file)
}

/// marks the file for a posix delete. the file must have been opened with delete access.
///
/// the name goes when this handle closes, even while other handles stay open, so the path can be
/// reused while the data stays alive until the last handle closes.
pub fn posix_delete(file: &File) -> io::Result<()> {
    let info = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_FLAG_DELETE | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
    };
    set_info(file, FileDispositionInfoEx, &info)
}

/// the classic delete-on-close: the file disappears when the last handle to it is closed. for
/// filesystems without posix delete (fat, exfat) and old windows. the file must have been opened
/// with delete access.
pub fn delete_on_close(file: &File) -> io::Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    set_info(file, FileDispositionInfo, &info)
}

/// renames the open file to `new_path`, a full path, and never replaces an existing entry. the file
/// must have been opened with delete access. the name that is changed is the one the handle was opened
/// through, so a swap of the old path afterwards cannot redirect the rename.
pub fn rename_by_handle(file: &File, new_path: &Path) -> io::Result<()> {
    let name: Vec<u16> = new_path.as_os_str().encode_wide().collect();
    let (buf, size) = rename_info(&name);
    fault_io!("rename_file_information", {
        // safety: the handle is valid while `file` is borrowed; buf is live and holds at least `size` bytes.
        let ok = unsafe {
            SetFileInformationByHandle(
                file.as_raw_handle(),
                FileRenameInfo,
                buf.as_ptr().cast(),
                size as u32,
            )
        };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    })
}

/// a FILE_RENAME_INFO for `name`, and its size in bytes. the name is followed by a nul wide char
/// that the length field does not count, as the filesystem expects.
fn rename_info(name: &[u16]) -> (Vec<u64>, usize) {
    let name_bytes = std::mem::size_of_val(name);
    let header = offset_of!(FILE_RENAME_INFO, FileName);
    let size = (header + name_bytes + size_of::<u16>()).max(size_of::<FILE_RENAME_INFO>());
    // u64 words give the buffer the alignment of the structure. zeroed memory means no replacing
    // (ReplaceIfExists false), no root directory handle and the terminating nul.
    let mut buf = vec![0u64; size.div_ceil(size_of::<u64>())];
    let base = buf.as_mut_ptr();
    // safety: buf is zeroed, aligned for FILE_RENAME_INFO and at least `size` bytes long, which is
    // the header plus the name plus one wide char, so both writes stay inside it; the name is copied
    // where FileName starts, and the zeroed bytes after it are the terminator.
    unsafe {
        (*base.cast::<FILE_RENAME_INFO>()).FileNameLength = name_bytes as u32;
        ptr::copy_nonoverlapping(
            name.as_ptr(),
            base.cast::<u8>().add(header).cast::<u16>(),
            name.len(),
        );
    }
    (buf, size)
}

fn handle_info(file: &File) -> io::Result<BY_HANDLE_FILE_INFORMATION> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    fault_io!("get_file_information", {
        // safety: the handle is valid while `file` is borrowed and info is a writable output structure.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(info)
        }
    })
}

/// number of names the open file has.
pub fn link_count_of(file: &File) -> io::Result<u32> {
    Ok(handle_info(file)?.nNumberOfLinks)
}

/// opens `path` for attribute queries only, with full sharing. a link is opened itself unless `follow`.
pub(crate) fn open_for_query(path: &Path, follow: bool) -> io::Result<File> {
    let flags = if follow {
        FILE_FLAG_BACKUP_SEMANTICS
    } else {
        FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT
    };
    OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(SHARE_ALL)
        .custom_flags(flags)
        .open(path)
}

/// identity of `path`, following links when `follow` is set.
pub fn file_id(path: &Path, follow: bool) -> io::Result<FileId> {
    file_id_of(&open_for_query(path, follow)?)
}

/// number of hard links of the entry at `path`, without following links. `None` when it cannot be read.
pub fn link_count_at(path: &Path) -> Option<u64> {
    let file = open_for_query(path, false).ok()?;
    link_count_of(&file).ok().map(u64::from)
}

/// opens the entry at `path` itself, never the target of a link, for attribute queries only.
pub fn open_entry(path: &Path) -> io::Result<File> {
    open_for_query(path, false)
}

pub fn open_for_attribute_update(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES)
        .share_mode(SHARE_ALL)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

/// changes only the read-only flag on the open entry. returns whether it changed.
pub fn set_readonly(file: &File, readonly: bool) -> io::Result<bool> {
    let mut attributes = handle_info(file)?.dwFileAttributes;
    if (attributes & FILE_ATTRIBUTE_READONLY != 0) == readonly {
        return Ok(false);
    }
    attributes &= !(FILE_ATTRIBUTE_NORMAL | FILE_ATTRIBUTE_READONLY);
    if readonly {
        attributes |= FILE_ATTRIBUTE_READONLY;
    }
    let info = FILE_BASIC_INFO {
        FileAttributes: if attributes == 0 {
            FILE_ATTRIBUTE_NORMAL
        } else {
            attributes
        },
        ..Default::default()
    };
    set_info(file, FileBasicInfo, &info)?;
    Ok(true)
}

/// whether the open entry is a reparse point: a link, a junction or a placeholder.
pub fn is_reparse_point(file: &File) -> io::Result<bool> {
    Ok(handle_info(file)?.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0)
}

/// the current full path of the open file, in the `\\?\` form. it names the entry as it is now, even
/// when the path the handle was opened with has been replaced since.
pub fn final_path_of(file: &File) -> io::Result<PathBuf> {
    path_with_volume(file, VOLUME_NAME_DOS)
}

pub(crate) fn volume_path_of(file: &File) -> io::Result<PathBuf> {
    path_with_volume(file, VOLUME_NAME_GUID)
}

fn path_with_volume(file: &File, volume: u32) -> io::Result<PathBuf> {
    let mut buf = vec![0u16; 512];
    for _ in 0..PATH_ATTEMPTS {
        // safety: the handle is valid while `file` is borrowed; buf is writable for its whole length.
        let len = unsafe {
            GetFinalPathNameByHandleW(
                file.as_raw_handle(),
                buf.as_mut_ptr(),
                buf.len() as u32,
                FILE_NAME_NORMALIZED | volume,
            )
        } as usize;
        if len == 0 {
            return Err(io::Error::last_os_error());
        }
        if len < buf.len() {
            return Ok(PathBuf::from(OsString::from_wide(&buf[..len])));
        }
        // too small: the result is the size needed, with the terminator.
        buf.resize(len, 0);
    }
    Err(io::Error::other("the path of the file keeps changing"))
}

/// schedules the entry at `path` for deletion at the next reboot. needs administrator rights.
/// resolves the full name from a no-follow handle after checking the erased file's identity.
pub fn delete_on_reboot(path: &Path, expected: FileId) -> io::Result<()> {
    let file = open_for_query(path, false)?;
    if file_id_of(&file)? != expected {
        return Err(io::Error::other(
            "the entry at this name is not the file that was erased, it is kept",
        ));
    }
    let full = final_path_of(&file)?;
    move_file_delay_until_reboot(&wide_nul(full.as_os_str()))
}

/// renames `from` to `to` by path and never replaces an existing entry at `to`.
pub fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (wide_nul(from.as_os_str()), wide_nul(to.as_os_str()));
    // safety: both names are nul-terminated and live for the call; flags 0 means no replacing
    // and no copying across volumes.
    let ok = unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// sets a fixed-size information class. `class` must be the one `info`'s type belongs to.
fn set_info<T>(file: &File, class: i32, info: &T) -> io::Result<()> {
    fault_io!("set_file_information", {
        // safety: the handle is valid while `file` is borrowed; info is live and its exact size is passed.
        let ok = unsafe {
            SetFileInformationByHandle(
                file.as_raw_handle(),
                class,
                ptr::from_ref(info).cast(),
                size_of::<T>() as u32,
            )
        };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    })
}

fn move_file_delay_until_reboot(wide: &[u16]) -> io::Result<()> {
    // safety: wide is nul-terminated; a null destination with MOVEFILE_DELAY_UNTIL_REBOOT
    // schedules the deletion instead of moving the file.
    let ok = unsafe { MoveFileExW(wide.as_ptr(), ptr::null(), MOVEFILE_DELAY_UNTIL_REBOOT) };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// nul-terminated UTF-16 form of `s`.
pub(crate) fn wide_nul(s: impl AsRef<OsStr>) -> Vec<u16> {
    let s: &OsStr = s.as_ref();
    s.encode_wide().chain(once(0)).collect()
}

#[cfg(test)]
#[path = "windows_tests.rs"]
mod tests;
