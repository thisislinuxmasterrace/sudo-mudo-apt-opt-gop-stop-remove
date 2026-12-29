//! the rename to a hidden name before every delete of the unix erase. `hide_entry` verifies the entry
//! after the rename and puts a swapped one back; the delete then goes by the hidden name. the one
//! exception is an emptied lower-layer directory on overlay, which cannot be renamed (see
//! `remove_checked`).

use std::ffi::{CStr, CString, OsStr};
use std::fs::File;
use std::io;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use nix::errno::Errno;
use nix::fcntl::{AtFlags, renameat};
use nix::sys::stat::{FileStat, SFlag, fstatat};
use nix::unistd::{UnlinkatFlags, unlinkat};

#[cfg(test)]
use super::at::seam;
use super::at::{file_kind, same_entry};

/// renames the entry to a random hidden name in `parent`, then checks it against `st`. the check
/// comes after the rename, so a swapped entry is moved first and then put back. when supported, an
/// exclusive rename keeps an entry that took the hidden name. the fallback only checks the name first.
#[cfg(unix)]
pub(super) fn hide_entry(
    parent: &File,
    name: &CStr,
    st: &FileStat,
    shown: &Path,
) -> io::Result<CString> {
    #[cfg(test)]
    seam::fire(seam::Stage::Hide, name);
    let hidden = rename_to_hidden(parent, name)?;
    check_hidden(parent, name, hidden, st, shown)
}

/// checks the entry under its hidden name against `st`, and puts a swapped entry back.
#[cfg(unix)]
fn check_hidden(
    parent: &File,
    name: &CStr,
    hidden: CString,
    st: &FileStat,
    shown: &Path,
) -> io::Result<CString> {
    let checked = fstatat(parent, hidden.as_c_str(), AtFlags::AT_SYMLINK_NOFOLLOW)
        .map_err(io::Error::from)
        .and_then(|now| {
            if same_entry(&now, st) {
                Ok(())
            } else {
                Err(io::Error::other("entry changed while it was being erased"))
            }
        });
    match checked {
        Ok(()) => Ok(hidden),
        Err(err) => Err(restore_name(parent, name, &hidden, shown, err)),
    }
}

/// renames the entry to a hidden name, checks it against `st` (`check_hidden`), then deletes the hidden
/// name, so the original name does not stay in the directory and a swapped entry is put back, not
/// deleted. used for links and for directories that were already emptied.
///
/// an overlay without `redirect_dir=on` cannot rename a directory that comes from a lower layer (the
/// rename fails with exdev), but it can remove the emptied directory. there the directory is checked
/// against `st` by name and removed by name (`remove_lower_dir`).
#[cfg(unix)]
pub(super) fn remove_checked(
    parent: &File,
    name: &CStr,
    st: &FileStat,
    shown: &Path,
) -> io::Result<()> {
    #[cfg(test)]
    seam::fire(seam::Stage::Hide, name);
    let hidden = match rename_to_hidden(parent, name) {
        Ok(hidden) => hidden,
        Err(err) if is_overlay_lower_dir(parent, st, &err) => {
            return remove_lower_dir(parent, name, st);
        }
        Err(err) => return Err(err),
    };
    let hidden = check_hidden(parent, name, hidden, st, shown)?;
    remove_hidden(parent, name, &hidden, st, shown)
}

/// true when the rename of a directory failed with exdev in a parent on overlay: the directory
/// comes from a lower layer and the overlay does not redirect directory renames.
#[cfg(unix)]
fn is_overlay_lower_dir(parent: &File, st: &FileStat, err: &io::Error) -> bool {
    err.raw_os_error() == Some(libc::EXDEV)
        && file_kind(st) == SFlag::S_IFDIR
        && parent_is_overlay(parent)
}

#[cfg(unix)]
fn parent_is_overlay(parent: &File) -> bool {
    #[cfg(test)]
    if seam::overlay() {
        return true;
    }
    crate::storage::opened_filesystem_name(parent).as_deref() == Some("overlay")
}

/// removes an emptied directory by its name, after checking that the name still holds the entry
/// `st` describes, like the hidden name before the final unlink. the gap between the check and the
/// removal is the same as there; rmdir refuses a directory that is not empty. nothing was renamed,
/// so nothing has to be put back.
#[cfg(unix)]
fn remove_lower_dir(parent: &File, name: &CStr, st: &FileStat) -> io::Result<()> {
    let now = fstatat(parent, name, AtFlags::AT_SYMLINK_NOFOLLOW).map_err(|err| {
        io::Error::new(
            io::Error::from(err).kind(),
            format!("could not check the directory again: {err}"),
        )
    })?;
    if !same_entry(&now, st) {
        return Err(io::Error::other("entry changed while it was being erased"));
    }
    super::check_interrupted().and_then(|()| {
        super::note_changed();
        fault_errno!("unlinkat", unlinkat(parent, name, UnlinkatFlags::RemoveDir))
            .map_err(io::Error::from)
    })
}

/// checks the hidden entry again before the final unlink. if unlink fails, the name is put back.
#[cfg(unix)]
pub(super) fn remove_hidden(
    parent: &File,
    name: &CStr,
    hidden: &CStr,
    st: &FileStat,
    shown: &Path,
) -> io::Result<()> {
    remove_hidden_with(parent, name, hidden, st, shown, || {
        fstatat(parent, hidden, AtFlags::AT_SYMLINK_NOFOLLOW)
    })
}

pub(super) fn remove_hidden_with(
    parent: &File,
    name: &CStr,
    hidden: &CStr,
    st: &FileStat,
    shown: &Path,
    mut inspect: impl FnMut() -> nix::Result<FileStat>,
) -> io::Result<()> {
    let now = match inspect() {
        Ok(now) => now,
        Err(err) => {
            let location = shown.with_file_name(OsStr::from_bytes(hidden.to_bytes()));
            let failure = io::Error::new(
                io::Error::from(err).kind(),
                format!(
                    "could not check the hidden entry {}: {err}",
                    crate::ui::shown(&location)
                ),
            );
            // a transient lookup failure can leave the entry staged. only restore a known inode.
            return Err(if inspect().is_ok_and(|now| same_entry(&now, st)) {
                restore_name(parent, name, hidden, shown, failure)
            } else {
                failure
            });
        }
    };
    if !same_entry(&now, st) {
        return Err(io::Error::other("entry changed while it was being erased"));
    }
    let flags = if file_kind(st) == SFlag::S_IFDIR {
        UnlinkatFlags::RemoveDir
    } else {
        UnlinkatFlags::NoRemoveDir
    };
    super::check_interrupted()
        .and_then(|()| {
            fault_errno!("unlinkat", unlinkat(parent, hidden, flags)).map_err(io::Error::from)
        })
        .map_err(|err| restore_name(parent, name, hidden, shown, err))
}

/// renames the hidden entry back to `name`, unless `name` was taken meanwhile. on failure returns
/// where the entry is now.
#[cfg(unix)]
fn put_back(parent: &File, name: &CStr, hidden: &CStr, shown: &Path) -> Result<(), PathBuf> {
    #[cfg(test)]
    seam::fire(seam::Stage::PutBack, name);
    // the original name may have been reused, so only a no-replace rename can restore it.
    if matches!(rename_noreplace(parent, hidden, name), Ok(true)) {
        return Ok(());
    }
    Err(shown.with_file_name(OsStr::from_bytes(hidden.to_bytes())))
}

/// renames `name` to a random hidden name that is free, and returns that name.
#[cfg(unix)]
fn rename_to_hidden(parent: &File, name: &CStr) -> io::Result<CString> {
    // a taken name is only a collision of random names, or someone creating it on purpose; give up
    // after a few.
    for _ in 0..8 {
        let hidden = hidden_name(parent)?;
        #[cfg(test)]
        seam::fire(seam::Stage::HiddenName, &hidden);
        super::note_changed();
        match rename_noreplace(parent, name, &hidden) {
            Ok(true) => return Ok(hidden),
            // no RENAME_NOREPLACE: the hidden name was free just before.
            Ok(false) => {
                renameat(parent, name, parent, hidden.as_c_str())?;
                return Ok(hidden);
            }
            Err(Errno::EEXIST) => {}
            Err(err) => return Err(io::Error::from(err)),
        }
    }
    Err(io::Error::other("could not find a free hidden name"))
}

/// renames `from` to `to` in `parent` only if `to` does not exist. `Ok(false)` means the kernel or
/// the filesystem has no RENAME_NOREPLACE and nothing was renamed; the caller falls back.
#[cfg(target_os = "linux")]
pub(super) fn rename_noreplace(parent: &File, from: &CStr, to: &CStr) -> Result<bool, Errno> {
    let result = fault_errno!("renameat2", {
        // safety: both names are nul-terminated and remain valid for the call; parent owns both dirfds.
        // the syscall is used directly because nix exposes renameat2 only on glibc builds.
        Errno::result(unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                parent.as_raw_fd(),
                from.as_ptr(),
                parent.as_raw_fd(),
                to.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        })
    });
    match result {
        Ok(_) => Ok(true),
        Err(Errno::EINVAL | Errno::ENOSYS) => Ok(false),
        Err(err) => Err(err),
    }
}

#[cfg(target_os = "macos")]
pub(super) fn rename_noreplace(parent: &File, from: &CStr, to: &CStr) -> Result<bool, Errno> {
    // safety: parent owns both descriptors and both names remain valid for the call.
    let result = unsafe {
        libc::renameatx_np(
            parent.as_raw_fd(),
            from.as_ptr(),
            parent.as_raw_fd(),
            to.as_ptr(),
            libc::RENAME_EXCL,
        )
    };
    match Errno::result(result) {
        Ok(_) => Ok(true),
        Err(Errno::ENOTSUP) => Ok(false),
        Err(err) => Err(err),
    }
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
pub(super) fn rename_noreplace(_parent: &File, _from: &CStr, _to: &CStr) -> Result<bool, Errno> {
    Ok(false)
}

/// puts a hidden entry back under `name` after a failed step. if that fails too, the error says
/// where the entry is.
#[cfg(unix)]
fn restore_name(
    parent: &File,
    name: &CStr,
    hidden: &CStr,
    shown: &Path,
    err: io::Error,
) -> io::Error {
    match put_back(parent, name, hidden, shown) {
        Ok(()) => err,
        Err(left) => io::Error::new(
            err.kind(),
            format!("{err}; the entry is left as {}", crate::ui::shown(&left)),
        ),
    }
}

/// puts back a file whose overwrite failed. the error says the file is kept under its name, or where
/// it is left.
#[cfg(unix)]
pub(super) fn keep_partly_overwritten(
    parent: &File,
    name: &CStr,
    hidden: &CStr,
    shown: &Path,
    err: io::Error,
) -> io::Error {
    let text = match put_back(parent, name, hidden, shown) {
        Ok(()) => format!("{err}, the file is kept"),
        Err(left) => format!("{err}; the entry is left as {}", crate::ui::shown(&left)),
    };
    // wrapping the message alone loses a read-back failure's code in the log and json.
    let code = crate::document::Code::of_io(&err, crate::document::Code::Io);
    crate::document::Refusal::new(code, text).into_io_kind(err.kind())
}

/// a random name that is free in `parent` (ENOENT from fstatat). free at check time only.
#[cfg(unix)]
fn hidden_name(parent: &File) -> io::Result<CString> {
    loop {
        let name =
            CString::new(format!(".{:016x}", rand::random::<u64>())).map_err(io::Error::other)?;
        match fstatat(parent, name.as_c_str(), AtFlags::AT_SYMLINK_NOFOLLOW) {
            Err(Errno::ENOENT) => return Ok(name),
            Ok(_) => {}
            Err(err) => return Err(io::Error::from(err)),
        }
    }
}
