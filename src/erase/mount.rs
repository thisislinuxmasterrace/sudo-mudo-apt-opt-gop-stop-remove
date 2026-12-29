//! device ids and mount points. a bind mount has the device id of its parent, so the mount table is
//! read as well.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[cfg(unix)]
use nix::sys::stat::{FileStat, SFlag};

#[cfg(unix)]
use super::at::file_kind;

/// filesystem id of an entry.
#[cfg(unix)]
pub(crate) fn device(meta: &fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;

    meta.dev()
}

// windows mount points and junctions are reparse points, which std reports as symlinks:
// they are removed as links and never descended into.
#[cfg(not(unix))]
pub(crate) fn device(_meta: &fs::Metadata) -> u64 {
    0
}

/// number of hard links to the entry's data.
#[cfg(unix)]
pub(crate) fn link_count(_path: &Path, meta: &fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;

    meta.nlink()
}

/// std does not expose the link count on windows yet, so it is read from the entry at `path`
/// without following links; 1 when that fails. only reports and facts use it there: the root
/// hard-link rule is unix-only.
#[cfg(not(unix))]
pub(crate) fn link_count(path: &Path, _meta: &fs::Metadata) -> u64 {
    crate::platform::windows::link_count_at(path).unwrap_or(1)
}

/// true when `entry` lives on another filesystem than its parent, or is a mount point itself.
/// symlinks are never followed here, so they are never reported.
pub(crate) fn is_mount_boundary_in(
    entry: &Path,
    parent_dev: u64,
    mounts: &MountTable,
) -> io::Result<bool> {
    is_mount_boundary_under(entry, parent_dev, None, mounts)
}

/// `is_mount_boundary_in` for an entry of a directory whose resolved path is `real_parent`: an
/// entry that is not a link resolves to that path and its own name, so a walk resolves each
/// directory once instead of every entry in it.
pub(crate) fn is_mount_boundary_under(
    entry: &Path,
    parent_dev: u64,
    real_parent: Option<&Path>,
    mounts: &MountTable,
) -> io::Result<bool> {
    let meta = fs::symlink_metadata(entry)?;
    if meta.file_type().is_symlink() || crate::entry::is_unsupported_reparse(&meta) {
        return Ok(false);
    }
    if device(&meta) != parent_dev {
        return Ok(true);
    }
    // the table is always empty on windows: do not resolve the path for nothing.
    if cfg!(windows) {
        return Ok(false);
    }
    // bind mounts share the device id of their parent, so the mount table is needed as well.
    let real = match (real_parent, entry.file_name()) {
        (Some(parent), Some(name)) => parent.join(name),
        _ => fs::canonicalize(entry)?,
    };
    mounts.contains(&real)
}

/// `is_mount_boundary_in` with a table read for this entry. windows has no table, so it is empty.
#[cfg(windows)]
pub(crate) fn is_mount_boundary(entry: &Path, parent_dev: u64) -> io::Result<bool> {
    is_mount_boundary_in(entry, parent_dev, &MountTable::read())
}

/// validation and preview each get a snapshot. the erase reads a fresh table before each
/// top-level target to catch mounts made during an earlier erase. every lookup repeats a read
/// error so a failed read cannot turn a mount into a regular directory.
pub(crate) struct MountTable(Result<HashSet<PathBuf>, String>);

/// only a read-only pass can reuse a table. a rename above a bind mount can
/// move its path without notifying a watcher on the mount namespace.
#[derive(Default)]
pub(crate) struct MountScan {
    table: Option<MountTable>,
}

impl MountScan {
    pub(crate) fn current(&mut self, _path: &Path) -> &MountTable {
        #[cfg(target_os = "linux")]
        if !self.can_reuse(_path) {
            self.table = None;
        }
        #[cfg(target_os = "macos")]
        {
            self.table = None;
        }
        self.table.get_or_insert_with(MountTable::read)
    }

    // a directory may contain a moved mount, so always refresh before a walk.
    // for a file the kernel can rule out a bind mount at the name itself.
    #[cfg(target_os = "linux")]
    fn can_reuse(&self, path: &Path) -> bool {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;

        let Some(MountTable(Ok(points))) = &self.table else {
            return false;
        };
        let Ok(name) = CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        let mut stat = std::mem::MaybeUninit::<libc::statx>::uninit();
        // safety: name is nul terminated and stat points to writable storage.
        let rc = unsafe {
            libc::statx(
                libc::AT_FDCWD,
                name.as_ptr(),
                libc::AT_SYMLINK_NOFOLLOW | libc::AT_NO_AUTOMOUNT | libc::AT_STATX_DONT_SYNC,
                libc::STATX_TYPE,
                stat.as_mut_ptr(),
            )
        };
        if rc != 0 {
            return false;
        }
        // safety: statx initialized the output on success.
        let stat = unsafe { stat.assume_init() };
        let mount = libc::STATX_ATTR_MOUNT_ROOT as u64;
        stat.stx_mask & libc::STATX_TYPE != 0
            && u32::from(stat.stx_mode) & libc::S_IFMT == libc::S_IFREG
            && stat.stx_attributes_mask & mount != 0
            && stat.stx_attributes & mount == 0
            && fs::canonicalize(path).is_ok_and(|real| !points.contains(&real))
    }
}

impl MountTable {
    pub(crate) fn read() -> Self {
        Self(
            mount_points()
                .map(|points| points.into_iter().collect())
                .map_err(|err| err.to_string()),
        )
    }

    fn contains(&self, path: &Path) -> io::Result<bool> {
        self.0
            .as_ref()
            .map(|points| points.contains(path))
            .map_err(|err| io::Error::other(format!("could not read the mount table: {err}")))
    }
}

/// mount points from `/proc/self/mountinfo`, read as bytes: a mount point that is not utf-8 is kept
/// as it is and does not make the whole table unreadable.
#[cfg(target_os = "linux")]
fn mount_points() -> io::Result<Vec<PathBuf>> {
    use crate::storage::mountinfo;

    mountinfo::read_table().map(|table| mountinfo::mount_points(&table))
}

/// decodes the `\ooo` octal escapes of mountinfo and `/proc/swaps`, as bytes. the kernel escapes every
/// backslash too, so a backslash followed by three octal digits is always an escape. only the shared
/// parser in `storage::mountinfo` calls this.
#[cfg(target_os = "linux")]
pub(crate) fn unescape_mountinfo(escaped: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(escaped.len());
    let mut index = 0;
    while index < escaped.len() {
        if let [b'\\', a @ b'0'..=b'3', b @ b'0'..=b'7', c @ b'0'..=b'7', ..] = escaped[index..] {
            out.push((a - b'0') * 64 + (b - b'0') * 8 + (c - b'0'));
            index += 4;
        } else {
            out.push(escaped[index]);
            index += 1;
        }
    }
    out
}

#[cfg(target_os = "macos")]
fn mount_points() -> io::Result<Vec<PathBuf>> {
    macos_mount_points()
}

/// mount points from `getmntinfo(3)`. the array lives in libc's memory and is only read here.
#[cfg(target_os = "macos")]
fn macos_mount_points() -> io::Result<Vec<PathBuf>> {
    use std::ffi::{CStr, OsStr};
    use std::os::unix::ffi::OsStrExt;
    use std::ptr;
    use std::sync::Mutex;

    // getmntinfo reuses libc-owned storage; keep it valid until the paths have been copied.
    static MOUNTS: Mutex<()> = Mutex::new(());
    let _guard = MOUNTS
        .lock()
        .map_err(|_| io::Error::other("mount table lock is poisoned"))?;

    let mut buf: *mut libc::statfs = ptr::null_mut();
    // safety: buf is a valid out pointer. mnt_nowait keeps the call from contacting network
    // filesystems.
    let count = unsafe { libc::getmntinfo(&mut buf, libc::MNT_NOWAIT) };
    if count <= 0 || buf.is_null() {
        return Err(io::Error::other("getmntinfo failed"));
    }
    // safety: getmntinfo returned `count` entries at `buf`, valid until the next call. the lock
    // serializes every call in this process until this slice is copied into owned paths.
    let entries = unsafe { std::slice::from_raw_parts(buf, count as usize) };
    Ok(entries
        .iter()
        .map(|entry| {
            // safety: f_mntonname is a NUL-terminated array inside the entry.
            let name = unsafe { CStr::from_ptr(entry.f_mntonname.as_ptr()) };
            PathBuf::from(OsStr::from_bytes(name.to_bytes()))
        })
        .collect())
}

/// elsewhere only the device check applies.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn mount_points() -> io::Result<Vec<PathBuf>> {
    Ok(Vec::new())
}

/// same test as `is_mount_boundary`, for an entry already stat'ed through its directory.
#[cfg(unix)]
pub(super) fn is_boundary(
    st: &FileStat,
    dir_st: &FileStat,
    real: &Path,
    mounts: &MountTable,
) -> io::Result<bool> {
    if file_kind(st) == SFlag::S_IFLNK {
        return Ok(false);
    }
    Ok(st.st_dev != dir_st.st_dev || mounts.contains(real)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn reports_the_actual_filesystem_and_link_count() {
        use std::os::unix::fs::MetadataExt;

        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first");
        let second = dir.path().join("second");
        fs::write(&first, b"data").unwrap();
        let original = fs::metadata(&first).unwrap();
        assert_eq!(device(&original), fs::metadata(dir.path()).unwrap().dev());
        assert_eq!(link_count(&first, &original), 1);
        fs::hard_link(&first, &second).unwrap();
        assert_eq!(link_count(&second, &fs::metadata(&second).unwrap()), 2);
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn mount_table_lists_the_root_filesystem() {
        assert!(MountTable::read().contains(Path::new("/")).unwrap());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn mountinfo_escapes_are_decoded() {
        assert_eq!(
            unescape_mountinfo(br"/mnt/a\040b\134c\011"),
            b"/mnt/a b\\c\t"
        );
        assert_eq!(unescape_mountinfo(br"\12"), br"\12");
    }

    #[test]
    fn unreadable_table_refuses_every_lookup() {
        let table = MountTable(Err("denied".to_owned()));

        let err = table.contains(Path::new("/")).unwrap_err().to_string();

        assert_eq!(err, "could not read the mount table: denied");
    }

    #[cfg(unix)]
    #[test]
    fn mount_boundary_uses_the_metadata_id_and_explicit_mount_points() {
        use std::os::unix::fs::{MetadataExt, symlink};

        let parent = tempfile::tempdir().unwrap();
        let entry = parent.path().join("entry");
        let link = parent.path().join("link");
        fs::create_dir(&entry).unwrap();
        symlink("entry", &link).unwrap();
        let parent_dev = fs::metadata(parent.path()).unwrap().dev();
        let empty = MountTable(Ok(HashSet::new()));
        let listed = MountTable(Ok([fs::canonicalize(&entry).unwrap()].into()));

        assert!(!is_mount_boundary_in(&entry, parent_dev, &empty).unwrap());
        assert!(is_mount_boundary_in(&entry, parent_dev, &listed).unwrap());
        // the resolved parent and the entry's name give the same answer without resolving it.
        let real_parent = fs::canonicalize(parent.path()).unwrap();
        assert!(is_mount_boundary_under(&entry, parent_dev, Some(&real_parent), &listed).unwrap());
        assert!(!is_mount_boundary_under(&entry, parent_dev, Some(&real_parent), &empty).unwrap());
        assert!(
            !is_mount_boundary_under(&link, parent_dev ^ 1, Some(&real_parent), &listed).unwrap()
        );
        assert!(is_mount_boundary_in(&entry, parent_dev ^ 1, &empty).unwrap());
        assert!(!is_mount_boundary_in(&link, parent_dev ^ 1, &listed).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn descriptor_boundary_refuses_each_mount_signal_independently() {
        use nix::sys::stat::fstat;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("child");
        fs::create_dir(&path).unwrap();
        let child = fstat(fs::File::open(&path).unwrap()).unwrap();
        let mut parent = fstat(fs::File::open(dir.path()).unwrap()).unwrap();
        let empty = MountTable(Ok(HashSet::new()));
        let listed = MountTable(Ok([path.clone()].into()));

        assert!(!is_boundary(&child, &parent, &path, &empty).unwrap());
        assert!(is_boundary(&child, &parent, &path, &listed).unwrap());
        parent.st_dev ^= 1;
        assert!(is_boundary(&child, &parent, &path, &empty).unwrap());
    }

    #[test]
    fn link_count_reports_both_names_of_one_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        fs::write(&path, b"data").unwrap();
        fs::hard_link(&path, dir.path().join("other-name")).unwrap();

        assert_eq!(link_count(&path, &fs::metadata(&path).unwrap()), 2);
    }

    #[cfg(windows)]
    #[test]
    fn mount_probe_accepts_a_regular_entry_and_propagates_a_missing_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        fs::write(&path, b"data").unwrap();

        assert_eq!(device(&fs::metadata(&path).unwrap()), 0);
        assert!(!is_mount_boundary(&path, 0).unwrap());
        assert!(is_mount_boundary(&dir.path().join("absent"), 0).is_err());
    }
}
