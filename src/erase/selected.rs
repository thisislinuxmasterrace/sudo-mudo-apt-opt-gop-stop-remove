//! retains command-line selections across confirmation without following their parents again.

use std::ffi::CString;
use std::fs::{self, File};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use nix::fcntl::AtFlags;
use nix::sys::stat::{FileStat, fstat, fstatat, stat};

/// an entry's inode, the inode of the directory that holds it, and its name there.
pub(crate) type EntryKey = ((u64, u64), (u64, u64), CString);

pub struct Selected {
    pub(super) dir: File,
    pub(super) entry: CString,
    pub(super) st: FileStat,
    pub(super) real: PathBuf,
    #[cfg(target_os = "linux")]
    _entry_handle: File,
}

impl Selected {
    #[allow(clippy::unnecessary_cast)]
    pub(crate) fn directory_identity(&self) -> Option<(u64, u64)> {
        (super::at::file_kind(&self.st) == nix::sys::stat::SFlag::S_IFDIR)
            .then_some((self.st.st_dev as u64, self.st.st_ino as u64))
    }

    /// the absolute path of the entry, without links, as it was when it was opened.
    pub(crate) fn real(&self) -> &Path {
        &self.real
    }

    /// the identity of the directory that holds the entry.
    #[allow(clippy::unnecessary_cast)]
    pub(crate) fn parent_identity(&self) -> io::Result<(u64, u64)> {
        let st = fstat(&self.dir)?;
        Ok((st.st_dev as u64, st.st_ino as u64))
    }

    /// what tells this entry apart from every other one: its inode, the directory that holds it and
    /// its name there. another spelling of it, such as `a/../a.txt`, gives the same key; a second
    /// name of the same file (a hard link) does not.
    #[allow(clippy::unnecessary_cast)]
    pub(crate) fn entry_key(&self) -> io::Result<EntryKey> {
        Ok((
            (self.st.st_dev as u64, self.st.st_ino as u64),
            self.parent_identity()?,
            self.entry.clone(),
        ))
    }

    /// the directory that holds the entry and the directories above it, as far as a recursive walk
    /// from one of them comes down to the entry: within the depth limit and never across a mount.
    /// an error ends the list early, which only means that fewer directories are known to hold it.
    #[allow(clippy::unnecessary_cast)]
    pub(crate) fn directories_above(&self) -> Vec<(u64, u64)> {
        let mut found = Vec::new();
        let Ok(start) = fstat(&self.dir) else {
            return found;
        };
        #[cfg(target_os = "linux")]
        let mount = super::at::mount_id(&self.dir).ok().flatten();
        let mut identity = (start.st_dev as u64, start.st_ino as u64);
        let mut owned: Option<File> = None;
        // the entry is one level below the first directory, so the last one listed is still within
        // the depth limit of a walk from it.
        for _ in 1..=super::MAX_DEPTH {
            found.push(identity);
            let dir = owned.as_ref().unwrap_or(&self.dir);
            let Ok(parent) = crate::platform::unix::open_parent(dir) else {
                break;
            };
            let Ok(st) = fstat(&parent) else {
                break;
            };
            let next = (st.st_dev as u64, st.st_ino as u64);
            // the root is its own parent; another device is another filesystem.
            if next == identity || st.st_dev != start.st_dev {
                break;
            }
            // a bind mount keeps the device, so its mount id tells it apart.
            #[cfg(target_os = "linux")]
            if super::at::mount_id(&parent).ok().flatten() != mount {
                break;
            }
            identity = next;
            owned = Some(parent);
        }
        found
    }

    pub fn check(&self, recursive: bool, allow_protected: bool) -> io::Result<()> {
        if super::at::file_kind(&self.st) == nix::sys::stat::SFlag::S_IFDIR && !recursive {
            return Err(io::Error::other(
                "is a directory (use -r to erase directories)",
            ));
        }
        crate::safety::unix::check_entry(&self.dir, &self.st, allow_protected)
    }

    pub fn open(path: &Path) -> io::Result<Self> {
        let Some(name) = path.file_name() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "refusing to erase '.', '..' or a filesystem root",
            ));
        };
        let parent = match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        };
        // the parent comes from the user, so links in it are followed; everything below it goes through
        // the open descriptor.
        let dir = fault_io!("open", crate::platform::unix::open_directory(parent))?;
        let entry = CString::new(name.as_bytes()).map_err(io::Error::other)?;
        let st = fault_errno!(
            "fstatat",
            fstatat(&dir, entry.as_c_str(), AtFlags::AT_SYMLINK_NOFOLLOW)
        )?;
        #[cfg(target_os = "linux")]
        let entry_handle = {
            use nix::fcntl::{OFlag, openat};
            use nix::sys::stat::Mode;
            let file = File::from(openat(
                &dir,
                entry.as_c_str(),
                OFlag::O_PATH | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
                Mode::empty(),
            )?);
            let opened = fstat(&file)?;
            if opened.st_dev != st.st_dev || opened.st_ino != st.st_ino {
                return Err(io::Error::other("selected entry changed while opening it"));
            }
            file
        };
        let real = real_path(&dir, &fstat(&dir)?, parent)?.join(name);
        Ok(Self {
            dir,
            entry,
            st,
            real,
            #[cfg(target_os = "linux")]
            _entry_handle: entry_handle,
        })
    }

    /// folded arguments still name the same entries as when the caller selected them.
    pub(crate) fn retained_path(&self) -> io::Result<PathBuf> {
        let now = fstatat(
            &self.dir,
            self.entry.as_c_str(),
            AtFlags::AT_SYMLINK_NOFOLLOW,
        )
        .map_err(|_| super::changed(Path::new("")))?;
        if !super::at::same_entry(&now, &self.st) {
            return Err(super::changed(Path::new("")));
        }
        self.current_real()
    }

    pub(super) fn current_real(&self) -> io::Result<PathBuf> {
        let parent = self
            .real
            .parent()
            .ok_or_else(|| io::Error::other("selected parent is missing"))?;
        Ok(real_path(&self.dir, &fstat(&self.dir)?, parent)?
            .join(std::ffi::OsStr::from_bytes(self.entry.as_bytes())))
    }
}

/// the absolute path of the open directory `dir`, for mount lookups. linux reads it from the
/// descriptor; elsewhere `parent` is canonicalized. either way the result must still be `dir`
/// (`dir_st`), or the lookup would be made for another directory.
fn real_path(dir: &File, dir_st: &FileStat, parent: &Path) -> io::Result<PathBuf> {
    let real = opened_path(dir, parent)?;
    let now = stat(&real)?;
    if now.st_dev != dir_st.st_dev || now.st_ino != dir_st.st_ino {
        return Err(io::Error::other(format!(
            "{} is not the directory that was opened",
            crate::ui::shown(&real)
        )));
    }
    Ok(real)
}

/// without /proc the parent is canonicalized as on other systems; `real_path` checks both alike.
#[cfg(target_os = "linux")]
fn opened_path(dir: &File, parent: &Path) -> io::Result<PathBuf> {
    use std::os::fd::AsRawFd;
    fs::read_link(format!("/proc/self/fd/{}", dir.as_raw_fd()))
        .or_else(|_| fs::canonicalize(parent))
}

#[cfg(not(target_os = "linux"))]
fn opened_path(_dir: &File, parent: &Path) -> io::Result<PathBuf> {
    fs::canonicalize(parent)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_rejects_dot() {
        let err = Selected::open(Path::new(".")).err().unwrap();

        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(
            err.to_string(),
            "refusing to erase '.', '..' or a filesystem root"
        );
    }

    #[test]
    fn check_requires_recursion_for_a_directory() {
        let dir = tempfile::tempdir().unwrap();
        let selected = Selected::open(dir.path()).unwrap();

        let err = selected.check(false, false).unwrap_err();
        assert_eq!(
            err.to_string(),
            "is a directory (use -r to erase directories)"
        );
        selected.check(true, false).unwrap();
    }
}
