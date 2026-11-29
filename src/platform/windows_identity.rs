use std::fs::File;
use std::io;
use std::mem::size_of;
use std::os::windows::io::AsRawHandle;
use std::ptr;

use windows_sys::Win32::Foundation::{
    ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ID_INFO, FileIdInfo, GetFileInformationByHandleEx, GetVolumeInformationByHandleW,
};

/// the volume and file identifiers returned by the same query.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileId {
    Extended(u64, [u8; 16]),
    Legacy(u32, u64),
}

pub fn file_id_of(file: &File) -> io::Result<FileId> {
    let mut info = FILE_ID_INFO::default();
    // safety: file owns the handle and info is a writable FileIdInfo output.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            ptr::from_mut(&mut info).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
    };
    if ok != 0 {
        return Ok(FileId::Extended(
            info.VolumeSerialNumber,
            info.FileId.Identifier,
        ));
    }

    let err = io::Error::last_os_error();
    // refs requires all 128 bits. older smb servers can reject both the extended id
    // and the volume query, so keep the legacy query when the filesystem is unknown.
    if !err.raw_os_error().is_some_and(|code| {
        matches!(
            code as u32,
            ERROR_INVALID_FUNCTION | ERROR_INVALID_PARAMETER | ERROR_NOT_SUPPORTED
        )
    }) || filesystem_name_of(file).as_deref() == Some("refs")
    {
        return Err(err);
    }
    let info = super::handle_info(file)?;
    Ok(FileId::Legacy(
        info.dwVolumeSerialNumber,
        (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
    ))
}

pub fn filesystem_name_of(file: &File) -> Option<String> {
    let mut name = [0u16; 64];
    // safety: the handle is live and name is writable; unused outputs are null.
    let ok = unsafe {
        GetVolumeInformationByHandleW(
            file.as_raw_handle(),
            ptr::null_mut(),
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            name.as_mut_ptr(),
            name.len() as u32,
        )
    };
    if ok == 0 {
        return None;
    }
    let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    Some(String::from_utf16_lossy(&name[..len]).to_ascii_lowercase())
}
