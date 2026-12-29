//! match trash records to existing entries without opening the trashed data.

use super::{Usage, access::Directory, trashinfo};
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Item {
    pub(super) path: PathBuf,
    pub(super) date: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Index {
    pub(super) incomplete: bool,
    pub(super) files: (u64, u64),
    pub(super) unverified: HashSet<PathBuf>,
    pub(super) entries: HashMap<PathBuf, Vec<Item>>,
}

const RECORD_BYTES: usize = 64 * 1024;

#[derive(Debug)]
pub(super) struct Budget {
    entries: usize,
    bytes: usize,
    pub(super) deadline: Instant,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            entries: 4096,
            bytes: 8 * 1024 * 1024,
            deadline: Instant::now() + Duration::from_secs(2),
        }
    }
}

impl Budget {
    pub(super) fn expired(&self) -> bool {
        Instant::now() >= self.deadline || crate::erase::interrupted()
    }

    /// count every name, even unrelated files and failed lookups. preserve
    /// verified matches when we cannot inspect the whole directory.
    fn scan(
        &mut self,
        dir: &Directory,
        mut inspect: impl FnMut(&OsStr, &mut Self) -> io::Result<()>,
    ) -> io::Result<()> {
        if self.expired() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let mut result = Ok(());
        for entry in dir.entries()? {
            if self.expired() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            if self.entries == 0 {
                return Err(io::ErrorKind::FileTooLarge.into());
            }
            self.entries -= 1;
            if let Err(error) = entry.and_then(|entry| inspect(&entry.file_name(), self)) {
                result = Err(error);
            }
        }
        result
    }

    fn read(&mut self, info: &Directory, name: &OsStr, dev: u64) -> io::Result<Vec<u8>> {
        let meta = info.metadata(name)?;
        if !meta.is_file() || meta.dev() != dev {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if meta.len() > self.bytes.min(RECORD_BYTES) as u64 {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        // charge before reading, even if the record changes during the read.
        let size = meta.len() as usize;
        self.bytes -= size;
        info.read(name, size)
    }
}

fn child(root: &Directory, name: &str, dev: u64) -> io::Result<Directory> {
    let dir = root.child(OsStr::new(name))?;
    if dir.identity()?.0 != dev {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(dir)
}

pub(super) fn index(
    root: &Directory,
    location: &Path,
    base: &Path,
    topdir: bool,
    uid: u32,
    budget: &mut Budget,
) -> Index {
    let mut result = Index {
        incomplete: true,
        ..Index::default()
    };
    // a single long prefix would otherwise be copied into every entry.
    if [location, base]
        .iter()
        .any(|path| path.as_os_str().len() >= libc::PATH_MAX as usize)
    {
        return result;
    }
    let Ok((dev, _)) = root.identity() else {
        return result;
    };
    let (Ok(info), Ok(files)) = (child(root, "info", dev), child(root, "files", dev)) else {
        return result;
    };
    let Ok(parent) = files.identity() else {
        return result;
    };
    result.files = parent;
    let paths = location.join("files");
    let scan = budget.scan(&info, |name, budget| {
        let Some(stem) = name.as_bytes().strip_suffix(b".trashinfo") else {
            return Ok(());
        };
        let stem = OsStr::from_bytes(stem);
        let bytes = budget.read(&info, name, dev)?;
        let record = trashinfo::parse(&bytes, base).map_err(|_| io::ErrorKind::InvalidData)?;
        if topdir && (!record.path.starts_with(base) || record.path == base) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // once the original is known, a stale or unsafe payload only affects that path.
        if !files.metadata(stem).is_ok_and(|meta| {
            meta.uid() == uid && meta.dev() == dev && (meta.is_file() || meta.is_dir())
        }) {
            result.unverified.insert(record.path);
            return Ok(());
        }
        result.entries.entry(record.path).or_default().push(Item {
            path: paths.join(stem),
            date: record.date,
        });
        Ok(())
    });
    result.incomplete = scan.is_err();
    for matches in result.entries.values_mut() {
        matches.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    }
    result
}

/// count direct regular file names and their logical lengths, including each hard link.
pub(super) fn usage(root: &Directory, dev: u64, uid: u32, budget: &mut Budget) -> Usage {
    let mut result = Usage {
        incomplete: true,
        ..Usage::default()
    };
    let Ok((root_dev, _)) = root.identity() else {
        return result;
    };
    if root_dev != dev {
        return Usage::default();
    }
    let Ok(files) = child(root, "files", dev) else {
        return result;
    };
    let scan = budget.scan(&files, |name, _| {
        let meta = files.metadata(name)?;
        if !meta.is_file() {
            return Ok(());
        }
        if meta.uid() != uid || meta.dev() != dev {
            return Err(io::ErrorKind::InvalidData.into());
        }
        result.bytes = result
            .bytes
            .checked_add(meta.len())
            .ok_or(io::ErrorKind::InvalidData)?;
        result.files += 1;
        Ok(())
    });
    result.incomplete = scan.is_err();
    result
}
