//! openat primitives of the unix erase: opens and mode changes with an identity check (dev, ino, type).
//! the rename to a hidden name before every delete is in `hidden`.

use std::ffi::CStr;
use std::fs::File;
use std::io;
#[cfg(target_os = "linux")]
use std::os::fd::AsRawFd;

#[cfg(target_os = "linux")]
use nix::errno::Errno;
use nix::fcntl::{AtFlags, OFlag, openat};
use nix::sys::stat::{FchmodatFlags, FileStat, Mode, SFlag, fchmod, fchmodat, fstat, fstatat};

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
pub(super) fn same_entry(now: &FileStat, st: &FileStat) -> bool {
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

/// true when `name` in `dir` is a directory, without following links.
#[cfg(unix)]
pub(super) fn is_directory_at(dir: &File, name: &CStr) -> bool {
    matches!(
        fstatat(dir, name, AtFlags::AT_SYMLINK_NOFOLLOW),
        Ok(st) if file_kind(&st) == SFlag::S_IFDIR
    )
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

    pub(in crate::erase) fn overlay() -> bool {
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
