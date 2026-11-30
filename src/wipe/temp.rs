//! creates temporary fill files before any data is written to them.

use std::fs::File;
use std::io;

use super::Directory;

fn random_name() -> String {
    format!(".fill-{:016x}", rand::random::<u64>())
}

/// on linux the file never gets a name when the filesystem supports `O_TMPFILE`; otherwise it is
/// created and unlinked at once. on windows it is deleted when the last handle closes.
pub(super) fn create(dir: &Directory) -> io::Result<File> {
    #[cfg(target_os = "linux")]
    if let Some(file) = create_unnamed(dir)? {
        return Ok(file);
    }
    create_named(dir, &random_name())
}

/// `None` when the filesystem or the kernel cannot make a nameless file here.
#[cfg(target_os = "linux")]
fn create_unnamed(dir: &Directory) -> io::Result<Option<File>> {
    use nix::errno::Errno;
    use nix::fcntl::{OFlag, openat};
    use nix::sys::stat::Mode;

    // o_excl keeps the file from ever being linked into the directory. an old kernel that does
    // not know o_tmpfile answers with eisdir or einval.
    match fault_errno!(
        "openat",
        openat(
            &dir.file,
            c".",
            OFlag::O_TMPFILE | OFlag::O_WRONLY | OFlag::O_EXCL | OFlag::O_CLOEXEC,
            Mode::S_IRUSR | Mode::S_IWUSR,
        )
    ) {
        Ok(fd) => Ok(Some(File::from(fd))),
        Err(Errno::EOPNOTSUPP | Errno::EISDIR | Errno::EINVAL | Errno::ENOENT) => Ok(None),
        Err(err) => Err(err.into()),
    }
}

#[cfg(unix)]
fn create_named(dir: &Directory, name: &str) -> io::Result<File> {
    use nix::fcntl::{AtFlags, OFlag, openat};
    use nix::sys::stat::{Mode, SFlag, fstat, fstatat, mkdirat};
    use nix::unistd::geteuid;
    use nix::unistd::{UnlinkatFlags, unlinkat};

    // fat permissions are set at mount time. it can also fail to allocate a directory
    // when there is still room for an empty file entry.
    if matches!(
        crate::storage::opened_filesystem_name(&dir.file).as_deref(),
        Some("vfat" | "msdos" | "exfat")
    ) {
        return open_unlinked(&dir.file, name);
    }
    let device = fstat(&dir.file)?.st_dev;
    let owner = geteuid().as_raw();
    let path = dir.path.join(name);
    mkdirat(&dir.file, name, Mode::S_IRWXU)?;
    let leftover = |err: nix::errno::Errno| {
        io::Error::other(format!(
            "{err}; could not check private fill directory {}",
            crate::ui::shown(&path),
        ))
    };
    let created = fstatat(&dir.file, name, AtFlags::AT_SYMLINK_NOFOLLOW).map_err(leftover)?;
    if created.st_dev != device
        || created.st_uid != owner
        || SFlag::from_bits_truncate(created.st_mode) & SFlag::S_IFMT != SFlag::S_IFDIR
        || Mode::from_bits_truncate(created.st_mode).intersects(Mode::S_IWGRP | Mode::S_IWOTH)
    {
        return Err(leftover(nix::errno::Errno::ESTALE));
    }
    let private = fault_errno!(
        "openat",
        openat(
            &dir.file,
            name,
            OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
            Mode::empty(),
        )
    )
    .map(File::from);
    let result = (|| {
        let private = private.as_ref().map_err(|err| io::Error::from(*err))?;
        let opened = fstat(private)?;
        if (opened.st_dev, opened.st_ino) != (created.st_dev, created.st_ino)
            || opened.st_uid != owner
            || Mode::from_bits_truncate(opened.st_mode).intersects(Mode::S_IWGRP | Mode::S_IWOTH)
        {
            return Err(io::Error::other("fill directory is not private"));
        }
        #[cfg(target_os = "macos")]
        if has_extended_acl(private)? {
            return Err(io::Error::other("fill directory has an extended acl"));
        }
        open_unlinked(private, "data")
    })();

    let removed = fstatat(&dir.file, name, AtFlags::AT_SYMLINK_NOFOLLOW).and_then(|current| {
        if (created.st_dev, created.st_ino) != (current.st_dev, current.st_ino)
            || SFlag::from_bits_truncate(current.st_mode) & SFlag::S_IFMT != SFlag::S_IFDIR
        {
            return Err(nix::errno::Errno::ESTALE);
        }
        unlinkat(&dir.file, name, UnlinkatFlags::RemoveDir)
    });
    if let Err(err) = removed {
        let cleanup = format!(
            "could not remove private fill directory {}: {err}",
            crate::ui::shown(&path),
        );
        return match result {
            Ok(_) => Err(io::Error::other(cleanup)),
            Err(err) => Err(io::Error::other(format!("{err}; {cleanup}"))),
        };
    }
    result
}

#[cfg(target_os = "macos")]
fn has_extended_acl(file: &File) -> io::Result<bool> {
    use libc::{c_int, c_void};
    use std::os::fd::AsRawFd;

    const ACL_TYPE_EXTENDED: c_int = 0x100;
    unsafe extern "C" {
        fn acl_get_fd_np(fd: c_int, kind: c_int) -> *mut c_void;
        fn acl_free(acl: *mut c_void) -> c_int;
    }

    // safety: file keeps the directory descriptor open for the acl query.
    let acl = unsafe { acl_get_fd_np(file.as_raw_fd(), ACL_TYPE_EXTENDED) };
    if acl.is_null() {
        let err = io::Error::last_os_error();
        return match err.raw_os_error() {
            Some(libc::ENOENT | libc::ENOTSUP) => Ok(false),
            _ => Err(err),
        };
    }
    // safety: the non-null acl is owned by this call and freed once.
    unsafe { acl_free(acl) };
    Ok(true)
}

#[cfg(unix)]
fn open_unlinked(dir: &File, name: &str) -> io::Result<File> {
    use nix::fcntl::{AtFlags, OFlag, openat};
    use nix::sys::stat::{Mode, fstat, fstatat};
    use nix::unistd::{UnlinkatFlags, unlinkat};

    let file = File::from(openat(
        dir,
        name,
        OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_CLOEXEC,
        Mode::S_IRUSR | Mode::S_IWUSR,
    )?);
    let opened = fstat(&file)?;
    let current = fstatat(dir, name, AtFlags::AT_SYMLINK_NOFOLLOW)?;
    if (opened.st_dev, opened.st_ino) != (current.st_dev, current.st_ino) {
        return Err(io::Error::other("temporary fill entry changed"));
    }
    unlinkat(dir, name, UnlinkatFlags::NoRemoveDir).map_err(|err| {
        io::Error::other(format!(
            "could not unlink temporary fill file {name}: {err}"
        ))
    })?;
    if fstat(&file)?.st_nlink != 0 {
        return Err(io::Error::other("temporary fill file is still linked"));
    }
    Ok(file)
}

#[cfg(windows)]
fn create_named(dir: &Directory, name: &str) -> io::Result<File> {
    super::windows::create_temporary(&dir.file, name)
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::io::Write;

    use super::*;

    #[test]
    fn created_file_has_no_name_in_the_directory() {
        let dir = tempfile::tempdir().unwrap();
        let selected = Directory::open(dir.path(), false).unwrap();

        let mut file = create(&selected).unwrap();
        file.write_all(b"x").unwrap();

        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn named_fallback_unlinks_the_file_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let selected = Directory::open(dir.path(), false).unwrap();

        let mut file = create_named(&selected, ".fill-test").unwrap();
        file.write_all(b"x").unwrap();

        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn failure_to_open_private_fill_directory_removes_it() {
        let dir = tempfile::tempdir().unwrap();
        let selected = Directory::open(dir.path(), false).unwrap();
        let error = crate::fault::with_failure("openat", 1, libc::EACCES, || {
            create_named(&selected, ".fill-test")
        })
        .unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
