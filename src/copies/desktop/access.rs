//! restrict desktop metadata reads to files owned by the invoking user.

use std::ffi::OsStr;
use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path};

use nix::fcntl::{OFlag, open, openat};
use nix::sys::stat::Mode;

#[cfg(test)]
mod tests;

#[derive(Debug)]
pub(super) struct Directory {
    file: File,
    uid: u32,
}

impl Directory {
    /// walk from the root with a pinned parent at every step. a sticky ancestor
    /// such as /tmp protects the next entry once its owner has been checked.
    pub(super) fn open(path: &Path, uid: u32) -> io::Result<Self> {
        let mut parts = path.components();
        if parts.next() != Some(Component::RootDir) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut file = crate::platform::unix::open_directory("/")?;
        loop {
            let meta = file.metadata().map_err(inspection_error)?;
            if !trusted_dir(&meta, uid) || (meta.mode() & 0o022 != 0 && !sticky(&meta)) {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            match parts.next() {
                Some(Component::Normal(name)) => file = pin(&file, name)?,
                None => return Ok(Self { file, uid }),
                _ => return Err(io::ErrorKind::InvalidInput.into()),
            }
        }
    }

    pub(super) fn child(&self, name: &OsStr) -> io::Result<Self> {
        let file = pin(&self.file, name)?;
        let meta = file.metadata().map_err(inspection_error)?;
        if !meta.is_dir() || !owner_controlled(&meta, self.uid) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(Self {
            file,
            uid: self.uid,
        })
    }

    /// some systems create group-writable .local and share directories even
    /// when the user has no trash. an absent child needs no inspection. never
    /// read data below an unsafe ancestor when the child does exist.
    pub(super) fn private_tree(&self, path: &[&str]) -> io::Result<Self> {
        let mut file = self.file.try_clone()?;
        let mut safe = true;
        for name in path {
            file = pin(&file, OsStr::new(name))?;
            let meta = file.metadata().map_err(inspection_error)?;
            if !meta.is_dir() || meta.uid() != self.uid {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            safe &= owner_controlled(&meta, self.uid);
        }
        if !safe {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(Self {
            file,
            uid: self.uid,
        })
    }

    pub(super) fn shared_trash(&self) -> io::Result<Self> {
        let file = pin(&self.file, OsStr::new(".Trash"))?;
        let meta = file.metadata().map_err(inspection_error)?;
        if !trusted_dir(&meta, self.uid) || !sticky(&meta) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(Self {
            file,
            uid: self.uid,
        })
    }

    pub(super) fn identity(&self) -> io::Result<(u64, u64)> {
        let meta = self.file.metadata().map_err(inspection_error)?;
        Ok((meta.dev(), meta.ino()))
    }

    pub(super) fn metadata(&self, name: &OsStr) -> io::Result<Metadata> {
        pin(&self.file, name)?.metadata().map_err(inspection_error)
    }

    /// use only the names in the listing. the paths refer to a procfs descriptor.
    pub(super) fn entries(&self) -> io::Result<fs::ReadDir> {
        fs::read_dir(descriptor(&self.file)).map_err(inspection_error)
    }

    pub(super) fn read(&self, name: &OsStr, max_bytes: usize) -> io::Result<Vec<u8>> {
        let handle = pin(&self.file, name)?;
        self.read_pinned(name, &handle, max_bytes)
            .map_err(inspection_error)
    }

    fn read_pinned(&self, name: &OsStr, handle: &File, max_bytes: usize) -> io::Result<Vec<u8>> {
        let before = handle.metadata()?;
        if !before.is_file()
            || !owner_controlled(&before, self.uid)
            || before.nlink() != 1
            || before.dev() != self.identity()?.0
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        if before.len() > max_bytes as u64 {
            return Err(io::ErrorKind::InvalidData.into());
        }

        // reopen only the checked inode, even if the name now refers to a pipe.
        let flags = OFlag::O_RDONLY | OFlag::O_CLOEXEC | OFlag::O_NOATIME | OFlag::O_NONBLOCK;
        let file = File::from(open(descriptor(handle).as_str(), flags, Mode::empty())?);
        let unchanged = |now: &Metadata| {
            now.is_file()
                && now.dev() == before.dev()
                && now.ino() == before.ino()
                && now.ctime() == before.ctime()
                && now.ctime_nsec() == before.ctime_nsec()
                && now.len() == before.len()
                && now.nlink() == 1
                && owner_controlled(now, self.uid)
        };
        if !unchanged(&file.metadata()?) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut bytes = Vec::new();
        file.take(before.len()).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != before.len() || !unchanged(&self.metadata(name)?) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(bytes)
    }
}

// after the lookup succeeds, a missing procfs entry or a vanished file means
// the inspection failed. only the initial lookup can establish absence.
fn inspection_error(error: io::Error) -> io::Error {
    if error.kind() == io::ErrorKind::NotFound {
        io::Error::other(error)
    } else {
        error
    }
}

fn trusted_dir(meta: &Metadata, uid: u32) -> bool {
    meta.is_dir() && (meta.uid() == 0 || meta.uid() == uid)
}

fn sticky(meta: &Metadata) -> bool {
    meta.mode() & 0o1000 != 0
}

fn owner_controlled(meta: &Metadata, uid: u32) -> bool {
    meta.uid() == uid && meta.mode() & 0o022 == 0
}

fn descriptor(file: &File) -> String {
    format!("/proc/self/fd/{}", file.as_raw_fd())
}

/// o_nofollow protects only the final component. o_path lets us inspect even
/// a device or fifo without opening it for input.
fn pin(parent: &File, name: &OsStr) -> io::Result<File> {
    if Path::new(name).file_name() != Some(name) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let flags = OFlag::O_PATH | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    Ok(File::from(openat(parent, name, flags, Mode::empty())?))
}
