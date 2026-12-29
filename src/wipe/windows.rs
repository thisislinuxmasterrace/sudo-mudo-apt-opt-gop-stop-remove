//! windows fill files and volume queries, relative to the selected directory handle.

use std::fs::File;
use std::io;
use std::mem::size_of;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::{Path, PathBuf};
use std::ptr;

use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::Storage::FileSystem::{
    FILE_CREATE, FILE_DELETE_ON_CLOSE, FILE_NON_DIRECTORY_FILE, FILE_OPEN_REPARSE_POINT,
    FILE_SYNCHRONOUS_IO_NONALERT, FS_INFORMATION_CLASS, FileFsDeviceInformation,
    FileFsFullSizeInformation, NtCreateFile, NtQueryVolumeInformationFile,
};
use windows_sys::Wdk::System::SystemServices::{
    FILE_FS_DEVICE_INFORMATION, FILE_FS_FULL_SIZE_INFORMATION, FILE_REMOTE_DEVICE,
};
use windows_sys::Win32::Foundation::{
    ERROR_PATH_NOT_FOUND, GENERIC_WRITE, NTSTATUS, OBJ_CASE_INSENSITIVE, RtlNtStatusToDosError,
    STATUS_SUCCESS, UNICODE_STRING,
};
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_DELETE, FILE_SHARE_READ,
    GetVolumeInformationByHandleW, SYNCHRONIZE,
};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;
use windows_sys::Win32::System::SystemServices::FILE_READ_ONLY_VOLUME;

use super::volume::Space;
use crate::document::{Code, Refusal};
use crate::platform::windows;

pub(super) fn open_directory(path: &Path) -> io::Result<File> {
    let dir = windows::open_for_query(path, true)?;
    if !dir.metadata()?.is_dir() {
        return Err(Refusal::new(Code::NotADirectory, "not a directory").into_io());
    }
    Ok(dir)
}

pub(super) fn checked_location(dir: &File) -> io::Result<PathBuf> {
    // a volume mounted in a folder has a parent in dos spelling, but none in the guid path.
    let volume_location = windows::volume_path_of(dir)?;
    if volume_location.parent().is_none() {
        return Ok(volume_location);
    }
    let location = match windows::final_path_of(dir) {
        Err(err) if err.raw_os_error() == Some(ERROR_PATH_NOT_FOUND as i32) => volume_location,
        result => result?,
    };
    if windows::file_id(&location, true)? != windows::file_id_of(dir)? {
        return Err(io::Error::other("fill directory changed"));
    }
    Ok(location)
}

pub(super) fn create_temporary(dir: &File, name: &str) -> io::Result<File> {
    if !name.strip_prefix(".fill-").is_some_and(|suffix| {
        suffix.len() == 16 && suffix.bytes().all(|byte| byte.is_ascii_hexdigit())
    }) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid temporary fill name",
        ));
    }
    let mut wide = name.encode_utf16().collect::<Vec<_>>();
    let bytes = (wide.len() * size_of::<u16>()) as u16;
    let name = UNICODE_STRING {
        Length: bytes,
        MaximumLength: bytes,
        Buffer: wide.as_mut_ptr(),
    };
    let object = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: dir.as_raw_handle(),
        ObjectName: &name,
        Attributes: OBJ_CASE_INSENSITIVE,
        ..Default::default()
    };
    let mut handle = ptr::null_mut();
    let mut io_status = IO_STATUS_BLOCK::default();
    // safety: dir keeps the root handle alive and name is a single relative component. all input
    // storage lives through the call, and handle and io_status are writable outputs.
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            GENERIC_WRITE | DELETE | SYNCHRONIZE,
            &object,
            &mut io_status,
            ptr::null(),
            FILE_ATTRIBUTE_NORMAL,
            FILE_SHARE_READ | FILE_SHARE_DELETE,
            FILE_CREATE,
            FILE_NON_DIRECTORY_FILE
                | FILE_DELETE_ON_CLOSE
                | FILE_OPEN_REPARSE_POINT
                | FILE_SYNCHRONOUS_IO_NONALERT,
            ptr::null(),
            0,
        )
    };
    check_status(status)?;
    // safety: successful creation returned a new owned handle.
    Ok(unsafe { File::from_raw_handle(handle) })
}

pub(super) fn is_remote(dir: &File) -> io::Result<bool> {
    let mut info = FILE_FS_DEVICE_INFORMATION::default();
    query_volume(dir, FileFsDeviceInformation, &mut info)?;
    Ok(info.Characteristics & FILE_REMOTE_DEVICE != 0)
}

pub(super) fn read_only(dir: &File) -> io::Result<bool> {
    let mut flags = 0;
    // safety: dir owns the live handle, flags is writable and unused outputs are null.
    let ok = unsafe {
        GetVolumeInformationByHandleW(
            dir.as_raw_handle(),
            ptr::null_mut(),
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut flags,
            ptr::null_mut(),
            0,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(flags & FILE_READ_ONLY_VOLUME != 0)
}

pub(super) fn volume_space(dir: &File) -> io::Result<Space> {
    let mut info = FILE_FS_FULL_SIZE_INFORMATION::default();
    query_volume(dir, FileFsFullSizeInformation, &mut info)?;
    let unit = u64::from(info.SectorsPerAllocationUnit) * u64::from(info.BytesPerSector);
    Space::from_units(
        info.TotalAllocationUnits,
        info.CallerAvailableAllocationUnits,
        info.ActualAvailableAllocationUnits,
        unit,
    )
    .ok_or_else(|| io::Error::other("the volume reported inconsistent space counts"))
}

pub(super) fn check_quota(dir: &File) -> io::Result<()> {
    volume_space(dir)?.check_quota()
}

fn query_volume<T>(dir: &File, class: FS_INFORMATION_CLASS, info: &mut T) -> io::Result<()> {
    let mut status = IO_STATUS_BLOCK::default();
    // safety: callers select the correctly typed output for the class, and dir is a live,
    // synchronous handle. both output buffers remain valid until the call completes.
    let result = unsafe {
        NtQueryVolumeInformationFile(
            dir.as_raw_handle(),
            &mut status,
            ptr::from_mut(info).cast(),
            size_of::<T>() as u32,
            class,
        )
    };
    check_status(result)
}

fn check_status(status: NTSTATUS) -> io::Result<()> {
    if status != STATUS_SUCCESS {
        // safety: the converter accepts any ntstatus and takes no pointers.
        let error = unsafe { RtlNtStatusToDosError(status) };
        return Err(io::Error::from_raw_os_error(error as i32));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Write;

    use super::*;

    #[test]
    fn volume_queries_use_an_open_directory() {
        let root = tempfile::tempdir().unwrap();
        let dir = open_directory(root.path()).unwrap();
        assert!(volume_space(&dir).unwrap().total > 0);
        assert!(!read_only(&dir).unwrap());
        assert!(!is_remote(&dir).unwrap());
    }

    #[test]
    fn temporary_file_is_created_in_the_open_directory_after_a_rename() {
        let root = tempfile::tempdir().unwrap();
        let original = root.path().join("original");
        let moved = root.path().join("moved");
        fs::create_dir(&original).unwrap();
        let dir = open_directory(&original).unwrap();
        fs::rename(&original, &moved).unwrap();
        fs::create_dir(&original).unwrap();

        let name = ".fill-0123456789abcdef";
        let mut file = create_temporary(&dir, name).unwrap();
        file.write_all(b"data").unwrap();
        assert!(
            fs::read_dir(&moved)
                .unwrap()
                .any(|entry| entry.unwrap().file_name() == name)
        );
        assert_eq!(fs::read_dir(&original).unwrap().count(), 0);
        drop(file);
        assert_eq!(fs::read_dir(&moved).unwrap().count(), 0);
    }
}
