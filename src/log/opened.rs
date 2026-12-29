//! resolves and checks the file actually created for an erase log.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use super::Identity;

#[cfg(target_os = "linux")]
fn path_from_handle(file: &File) -> io::Result<PathBuf> {
    use std::os::fd::AsRawFd;

    std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

#[cfg(windows)]
fn path_from_handle(file: &File) -> io::Result<PathBuf> {
    crate::platform::windows::final_path_of(file)
}

#[cfg(target_os = "macos")]
fn path_from_handle(file: &File) -> io::Result<PathBuf> {
    use std::ffi::{CStr, OsStr};
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;

    let mut bytes = [0u8; libc::PATH_MAX as usize];
    // safety: file owns the descriptor and bytes is a writable path buffer.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETPATH, bytes.as_mut_ptr()) } == -1 {
        return Err(io::Error::last_os_error());
    }
    let path = CStr::from_bytes_until_nul(&bytes).map_err(io::Error::other)?;
    Ok(PathBuf::from(OsStr::from_bytes(path.to_bytes())))
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn path_from_handle(_file: &File) -> io::Result<PathBuf> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(unix)]
fn checked_parent(path: &Path, file: &File) -> io::Result<(File, std::ffi::CString)> {
    use nix::fcntl::AtFlags;
    use nix::sys::stat::{SFlag, fstat, fstatat};
    use std::os::unix::ffi::OsStrExt;

    let parent = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let name = std::ffi::CString::new(name.as_bytes()).map_err(io::Error::other)?;
    let dir = crate::platform::unix::open_directory(parent)?;
    let opened = fstat(file)?;
    let current = fstatat(&dir, name.as_c_str(), AtFlags::AT_SYMLINK_NOFOLLOW)?;
    if SFlag::from_bits_truncate(current.st_mode) & SFlag::S_IFMT != SFlag::S_IFREG
        || opened.st_dev != current.st_dev
        || opened.st_ino != current.st_ino
    {
        return Err(io::Error::other("the log entry changed"));
    }
    Ok((dir, name))
}

/// give the caller access to a log in their own directory. check the parent against the
/// created file and change only that descriptor, even if a directory entry is replaced.
#[cfg(unix)]
pub(super) fn set_owner(requested: &Path, file: &File, uid: nix::unistd::Uid) -> io::Result<()> {
    use nix::sys::stat::fstat;
    use nix::unistd::fchown;

    if uid.is_root() {
        return Ok(());
    }
    let path = path_from_handle(file).unwrap_or_else(|_| requested.to_path_buf());
    let (parent, _) = checked_parent(&path, file)?;
    if fstat(&parent)?.st_uid == uid.as_raw() {
        fchown(file, Some(uid), None)?;
    }
    Ok(())
}

#[cfg(unix)]
#[allow(clippy::unnecessary_cast)]
pub(super) fn directory_chain(requested: &Path, file: &File) -> io::Result<Vec<Identity>> {
    use nix::sys::stat::fstat;

    let path = path_from_handle(file).unwrap_or_else(|_| requested.to_path_buf());
    let (mut dir, _) = checked_parent(&path, file)?;
    let mut chain = Vec::new();
    for _ in 0..4096 {
        let here = fstat(&dir)?;
        chain.push(Identity(here.st_dev as u64, here.st_ino as u64));
        let up = crate::platform::unix::open_parent(&dir)?;
        let above = fstat(&up)?;
        if (here.st_dev, here.st_ino) == (above.st_dev, above.st_ino) {
            return Ok(chain);
        }
        dir = up;
    }
    Err(io::Error::other(
        "could not establish the log directory's ancestors",
    ))
}

#[cfg(not(unix))]
pub(super) fn directory_chain(requested: &Path, file: &File) -> io::Result<Vec<Identity>> {
    let path = path_from_handle(file).unwrap_or_else(|_| requested.to_path_buf());
    check_entry(&path, file)?;
    let chain = super::log_dir_chain(&path)?;
    check_entry(&path, file)?;
    Ok(chain)
}

#[cfg(windows)]
fn check_entry(path: &Path, file: &File) -> io::Result<()> {
    use crate::platform::windows;

    check_windows_handle(&windows::open_entry(path)?, file)
}

#[cfg(windows)]
fn check_windows_handle(current: &File, created: &File) -> io::Result<()> {
    use crate::platform::windows;

    if windows::file_id_of(current)? != windows::file_id_of(created)? {
        return Err(io::Error::other("the log entry changed"));
    }
    Ok(())
}

#[cfg(unix)]
pub(super) fn discard(path: &Path, file: &File) -> io::Result<()> {
    use nix::unistd::{UnlinkatFlags, unlinkat};

    let path = path_from_handle(file).unwrap_or_else(|_| path.to_path_buf());
    let (dir, name) = checked_parent(&path, file)?;
    unlinkat(&dir, name.as_c_str(), UnlinkatFlags::NoRemoveDir).map_err(io::Error::from)
}

#[cfg(windows)]
pub(super) fn discard(path: &Path, file: &File) -> io::Result<()> {
    use crate::platform::windows;

    let path = path_from_handle(file).unwrap_or_else(|_| path.to_path_buf());
    let handle = windows::open_for_delete(&path)?;
    check_windows_handle(&handle, file)?;
    windows::posix_delete(&handle).or_else(|_| windows::delete_on_close(&handle))
}

#[cfg(not(any(unix, windows)))]
fn check_entry(_path: &Path, _file: &File) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(not(any(unix, windows)))]
pub(super) fn discard(_path: &Path, _file: &File) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    #[test]
    fn only_a_log_in_the_callers_own_directory_changes_owner() {
        use nix::unistd::{Uid, fchown, geteuid};
        use std::os::unix::fs::MetadataExt;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log");
        let file = File::create_new(&path).unwrap();
        let original = file.metadata().unwrap().uid();
        let caller = Uid::from_raw(if original == 1 { 2 } else { 1 });
        set_owner(&path, &file, caller).unwrap();
        assert_eq!(file.metadata().unwrap().uid(), original);
        if geteuid().is_root() {
            let parent = File::open(dir.path()).unwrap();
            fchown(&parent, Some(caller), None).unwrap();
            set_owner(&path, &file, caller).unwrap();
            assert_eq!(file.metadata().unwrap().uid(), caller.as_raw());
        }
    }

    #[test]
    fn checked_parent_rejects_a_symlink_or_another_regular_file() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("log");
        let other = dir.path().join("other");
        let link = dir.path().join("link");
        fs::write(&original, b"log").unwrap();
        fs::write(&other, b"keep this file").unwrap();
        symlink(&original, &link).unwrap();
        let opened = File::open(&original).unwrap();

        assert!(checked_parent(&original, &opened).is_ok());
        for path in [&link, &other] {
            let err = checked_parent(path, &opened).unwrap_err();
            assert_eq!(err.to_string(), "the log entry changed");
        }
        assert_eq!(fs::read_link(&link).unwrap(), original);
        assert_eq!(fs::read(&original).unwrap(), b"log");
        assert_eq!(fs::read(&other).unwrap(), b"keep this file");
    }
}
