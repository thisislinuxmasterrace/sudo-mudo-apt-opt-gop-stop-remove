//! openat primitives of the unix erase: opens and mode changes with an identity check (dev, ino, type),
//! and the rename to a hidden name before every delete. `hide_entry` verifies the entry after the
//! rename and puts a swapped one back; the delete then goes by the hidden name. the one exception is
//! an emptied lower-layer directory on overlay, which cannot be renamed (see `remove_checked`).

use std::ffi::{CStr, CString, OsStr};
use std::fs::File;
use std::io;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use nix::errno::Errno;
use nix::fcntl::{AtFlags, OFlag, openat, renameat};
use nix::sys::stat::{FchmodatFlags, FileStat, Mode, SFlag, fchmod, fchmodat, fstat, fstatat};
use nix::unistd::{UnlinkatFlags, unlinkat};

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

/// opens `name` in `parent` without following links, then checks the descriptor is still the
/// entry that was stat'ed, so a name swapped after the stat is refused.
#[cfg(unix)]
pub(super) fn open_checked(
    parent: &File,
    name: &CStr,
    flags: OFlag,
    st: &FileStat,
) -> io::Result<File> {
    #[cfg(test)]
    seam::fire(seam::Stage::Open, name);
    #[cfg(target_os = "linux")]
    let file = if file_kind(st) == SFlag::S_IFREG && !flags.contains(OFlag::O_PATH) {
        open_regular_file(parent, name, flags, st)?
    } else {
        File::from(fault_errno!(
            "openat",
            openat(parent, name, flags, Mode::empty())
        )?)
    };
    #[cfg(not(target_os = "linux"))]
    let file = File::from(fault_errno!(
        "openat",
        openat(parent, name, flags, Mode::empty())
    )?);
    if !same_entry(&fault_errno!("fstat", fstat(&file))?, st) {
        return Err(io::Error::other("entry changed while it was being erased"));
    }
    #[cfg(target_os = "linux")]
    if let (Some(parent_mount), Some(entry_mount)) = (mount_id(parent)?, mount_id(&file)?)
        && parent_mount != entry_mount
    {
        return Err(io::Error::other(
            "is a mount point or on another filesystem, skipped",
        ));
    }
    Ok(file)
}

#[cfg(target_os = "linux")]
fn open_regular_file(parent: &File, name: &CStr, flags: OFlag, st: &FileStat) -> io::Result<File> {
    // o_path pins the entry without opening a device driver or a pipe if the name was replaced.
    let path_handle = File::from(fault_errno!(
        "openat",
        openat(
            parent,
            name,
            OFlag::O_PATH | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
            Mode::empty(),
        )
    )?);
    if !same_entry(&fault_errno!("fstat", fstat(&path_handle))?, st) {
        return Err(io::Error::other("entry changed while it was being erased"));
    }
    let path = format!("/proc/self/fd/{}", path_handle.as_raw_fd());
    // the only link followed here is the kernel reference to the checked path handle.
    let opened = fault_errno!(
        "openat",
        openat(
            parent,
            path.as_str(),
            flags - OFlag::O_NOFOLLOW,
            Mode::empty(),
        )
    );
    match opened {
        Ok(fd) => Ok(File::from(fd)),
        Err(Errno::ENOENT | Errno::ENOTDIR | Errno::EACCES | Errno::EPERM | Errno::EMFILE) => {
            // a sandbox can hide this procfs path, and reopening needs one more descriptor.
            // retain the direct, no-follow open on these systems; the caller still checks its identity.
            drop(path_handle);
            Ok(File::from(fault_errno!(
                "openat",
                openat(parent, name, flags, Mode::empty())
            )?))
        }
        Err(err) => Err(err.into()),
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn mount_id(file: &File) -> io::Result<Option<u64>> {
    let mut stat = std::mem::MaybeUninit::<libc::statx>::uninit();
    let result = fault_errno!("statx", {
        // safety: file keeps the descriptor valid and stat points to writable storage.
        Errno::result(unsafe {
            libc::statx(
                file.as_raw_fd(),
                c"".as_ptr(),
                libc::AT_EMPTY_PATH | libc::AT_STATX_DONT_SYNC,
                libc::STATX_MNT_ID,
                stat.as_mut_ptr(),
            )
        })
    });
    match result {
        Ok(_) => {
            // safety: a successful statx call initializes the structure.
            let stat = unsafe { stat.assume_init() };
            if stat.stx_mask & libc::STATX_MNT_ID != 0 {
                return Ok(Some(stat.stx_mnt_id));
            }
        }
        Err(Errno::ENOSYS | Errno::EINVAL | Errno::EPERM) => {}
        Err(err) => return Err(err.into()),
    }
    // older kernels and sandboxed processes may still have fdinfo when statx is unavailable.
    // without either, callers also check the device id and mount table.
    Ok(mount_id_from_fdinfo(file))
}

#[cfg(target_os = "linux")]
fn mount_id_from_fdinfo(file: &File) -> Option<u64> {
    let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{}", file.as_raw_fd())).ok()?;
    parse_mount_id(&info)
}

#[cfg(target_os = "linux")]
fn parse_mount_id(info: &str) -> Option<u64> {
    info.lines()
        .find_map(|line| line.strip_prefix("mnt_id:"))?
        .trim()
        .parse()
        .ok()
}

/// true when `now` is the entry `st` describes: same device, inode and file type.
#[cfg(unix)]
fn same_entry(now: &FileStat, st: &FileStat) -> bool {
    now.st_dev == st.st_dev && now.st_ino == st.st_ino && file_kind(now) == file_kind(st)
}

/// file type bits of a stat result: S_IFDIR, S_IFREG, S_IFLNK and the rest.
#[cfg(unix)]
pub(super) fn file_kind(st: &FileStat) -> SFlag {
    SFlag::from_bits_truncate(st.st_mode) & SFlag::S_IFMT
}

/// opens even mode-000 entries and restores any temporary permissions after the operation.
#[cfg(unix)]
pub(super) fn with_owner_access<T>(
    parent: &File,
    name: &CStr,
    st: &FileStat,
    flags: OFlag,
    owner_bits: Mode,
    action: impl FnOnce(&mut File) -> io::Result<T>,
) -> io::Result<T> {
    let mode = Mode::from_bits_truncate(st.st_mode);
    if mode.contains(owner_bits) {
        return action(&mut open_checked(parent, name, flags, st)?);
    }
    let added = owner_bits - mode;
    #[cfg(target_os = "linux")]
    let mode_handle = open_checked(
        parent,
        name,
        OFlag::O_PATH | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
        st,
    )?;
    #[cfg(target_os = "linux")]
    set_mode_on_path_handle(&mode_handle, mode | added)?;
    #[cfg(not(target_os = "linux"))]
    set_mode_at(parent, name, st, mode | added)?;
    let (result, restored) = match open_checked(parent, name, flags, st) {
        Ok(mut file) => {
            #[cfg(target_os = "linux")]
            drop(mode_handle);
            let result = action(&mut file);
            // preserve changes made by the filesystem during the operation, such as clearing setuid.
            let restored = fault_errno!("fstat", fstat(&file))
                .and_then(|now| {
                    fault_errno!(
                        "fchmod",
                        fchmod(&file, Mode::from_bits_truncate(now.st_mode) - added)
                    )
                })
                .map_err(io::Error::from);
            (result, restored)
        }
        Err(err) => {
            #[cfg(target_os = "linux")]
            let restored = set_mode_on_path_handle(&mode_handle, mode);
            #[cfg(not(target_os = "linux"))]
            let restored = set_mode_at(parent, name, st, mode);
            (Err(err), restored)
        }
    };
    if restored.is_err() {
        super::note_changed();
    }
    match (result, restored) {
        (result, Ok(())) => result,
        (Ok(_), Err(err)) => Err(io::Error::new(
            err.kind(),
            format!("could not restore permissions: {err}"),
        )),
        (Err(err), Err(restore)) => Err(io::Error::new(
            if restore.kind() == io::ErrorKind::Interrupted {
                restore.kind()
            } else {
                err.kind()
            },
            format!("{err}; could not restore permissions: {restore}"),
        )),
    }
}

/// changes the mode of the inode that `st` describes. linux goes through a path handle and
/// /proc, so the change lands on that inode even if the name is swapped meanwhile.
#[cfg(target_os = "linux")]
fn set_mode_on_path_handle(handle: &File, mode: Mode) -> io::Result<()> {
    let proc_path = format!("/proc/self/fd/{}", handle.as_raw_fd());
    // the path is absolute, so the dirfd is ignored; the /proc link resolves to the checked inode.
    fault_errno!(
        "fchmodat",
        fchmodat(
            handle,
            proc_path.as_str(),
            mode,
            FchmodatFlags::FollowSymlink,
        )
    )
    .map_err(io::Error::from)
}

/// other unix systems have no path handle without access to the entry, so the change goes by
/// name, with an identity check immediately before the change.
#[cfg(all(unix, not(target_os = "linux")))]
fn set_mode_at(parent: &File, name: &CStr, st: &FileStat, mode: Mode) -> io::Result<()> {
    let now = fstatat(parent, name, AtFlags::AT_SYMLINK_NOFOLLOW)?;
    if !same_entry(&now, st) {
        return Err(io::Error::other("entry changed while it was being erased"));
    }
    fault_errno!(
        "fchmodat",
        fchmodat(parent, name, mode, FchmodatFlags::NoFollowSymlink)
    )
    .map_err(io::Error::from)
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

fn remove_hidden_with(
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
fn rename_noreplace(parent: &File, from: &CStr, to: &CStr) -> Result<bool, Errno> {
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
fn rename_noreplace(parent: &File, from: &CStr, to: &CStr) -> Result<bool, Errno> {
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
fn rename_noreplace(_parent: &File, _from: &CStr, _to: &CStr) -> Result<bool, Errno> {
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
    match put_back(parent, name, hidden, shown) {
        Ok(()) => io::Error::new(err.kind(), format!("{err}, the file is kept")),
        Err(left) => io::Error::new(
            err.kind(),
            format!("{err}; the entry is left as {}", crate::ui::shown(&left)),
        ),
    }
}

/// true when `name` in `dir` is a directory, without following links.
#[cfg(unix)]
pub(super) fn is_directory_at(dir: &File, name: &CStr) -> bool {
    matches!(
        fstatat(dir, name, AtFlags::AT_SYMLINK_NOFOLLOW),
        Ok(st) if file_kind(&st) == SFlag::S_IFDIR
    )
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

/// a test hook that runs once between a check and the act it guards, so a test can swap the entry
/// there. hooks are per thread, so tests running in parallel do not see each other's.
#[cfg(test)]
pub(super) mod seam {
    use std::cell::RefCell;
    use std::ffi::{CStr, CString};

    #[derive(Clone, Copy, PartialEq, Eq)]
    pub(in crate::erase) enum Stage {
        /// in `hide_entry` and `remove_checked`, before the rename to the hidden name.
        Hide,
        /// after a free hidden name was picked, before the rename to it; the hook gets the hidden name.
        HiddenName,
        /// in `open_checked`, before the open.
        Open,
        /// in `put_back`, before the rename back.
        PutBack,
        /// after the last pass, before the read-back.
        BeforeVerify,
        /// after the last pass and the read-back, before the size check that precedes the delete.
        Written,
    }

    type Hook = Box<dyn FnOnce(&CStr)>;

    thread_local! {
        static HOOKS: RefCell<Vec<(Stage, Option<CString>, Hook)>> = const { RefCell::new(Vec::new()) };
    }

    /// runs `hook` the first time `stage` is reached for `name`, or for any name when `name` is `None`.
    pub(in crate::erase) fn set(
        stage: Stage,
        name: Option<&str>,
        hook: impl FnOnce(&CStr) + 'static,
    ) {
        let name = name.map(|name| CString::new(name).unwrap());
        HOOKS.with(|hooks| hooks.borrow_mut().push((stage, name, Box::new(hook))));
    }

    thread_local! {
        static OVERLAY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// runs `action` as if every parent directory were on overlay. the exdev to pair it with comes
    /// from the linux `renameat2` fault seam.
    #[cfg(target_os = "linux")]
    pub(in crate::erase) fn as_overlay<T>(action: impl FnOnce() -> T) -> T {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                OVERLAY.set(false);
            }
        }
        OVERLAY.set(true);
        let _reset = Reset;
        action()
    }

    pub(super) fn overlay() -> bool {
        OVERLAY.get()
    }

    pub(in crate::erase) fn fire(stage: Stage, name: &CStr) {
        let hook = HOOKS.with(|hooks| {
            let mut hooks = hooks.borrow_mut();
            let index = hooks.iter().position(|(at, only, _)| {
                *at == stage && only.as_deref().is_none_or(|only| only == name)
            })?;
            Some(hooks.remove(index).2)
        });
        if let Some(hook) = hook {
            hook(name);
        }
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
#[path = "at_tests.rs"]
mod tests;
