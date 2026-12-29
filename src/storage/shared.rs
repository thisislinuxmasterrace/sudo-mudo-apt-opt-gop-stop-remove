//! blocks a file shares with another file on xfs and ocfs2, read with the fiemap ioctl. a reflink
//! copy (`cp --reflink`, the default of coreutils 9) shares its blocks with the original: an
//! overwrite of one writes new blocks, and the other keeps the old bytes. it is a copy as visible
//! as any other file, not a leftover. this is the one place that opens a file for an advisory
//! fact: read-only, only after the walk counted it, and only when it is still that file.

use std::fs::{File, Metadata};
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use nix::fcntl::{OFlag, open};
use nix::sys::stat::Mode;

fn handle(path: &Path) -> Option<File> {
    let flags = OFlag::O_PATH | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    open(path, flags, Mode::empty()).ok().map(File::from)
}

/// statfs by name would follow the final link, even when the walk only counts the link.
fn target_filesystem(path: &Path) -> Option<String> {
    let file = handle(path)?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() && !meta.is_dir() {
        return None;
    }
    super::opened_filesystem_name(&file)
}

pub(crate) fn checked_at(path: &Path) -> bool {
    checked_on(target_filesystem(path).as_deref())
}

/// the filesystems whose reflinks fiemap reports as shared extents.
fn checked_on(filesystem: Option<&str>) -> bool {
    matches!(filesystem, Some("xfs" | "ocfs2"))
}

/// whether the regular file at `path`, counted as `meta`, shares any of its blocks; `None` when
/// that could not be read.
pub(crate) fn shares_blocks(path: &Path, meta: &Metadata) -> Option<bool> {
    let file = open_counted(path, meta)?;
    any_shared(&file)
}

/// opens the file the walk counted, read-only. a path handle is checked first, so a name swapped
/// for a device or a pipe after the count is never opened as one; the reopened descriptor is
/// checked again.
fn open_counted(path: &Path, meta: &Metadata) -> Option<File> {
    let same = |file: &File| {
        file.metadata()
            .is_ok_and(|now| now.is_file() && now.dev() == meta.dev() && now.ino() == meta.ino())
    };
    let handle = handle(path)?;
    if !same(&handle) {
        return None;
    }
    let through = format!("/proc/self/fd/{}", handle.as_raw_fd());
    let flags = OFlag::O_RDONLY | OFlag::O_CLOEXEC | OFlag::O_NOCTTY | OFlag::O_NONBLOCK;
    // reading the extent map does not read the data; o_noatime keeps the access time too where
    // the caller owns the file or is root.
    let fd = open(through.as_str(), flags | OFlag::O_NOATIME, Mode::empty())
        .or_else(|_| open(through.as_str(), flags, Mode::empty()))
        .ok()?;
    let file = File::from(fd);
    same(&file).then_some(file)
}

/// `_IOWR('f', 11, struct fiemap)`; the request type of `ioctl` differs between glibc and musl.
const FS_IOC_FIEMAP: u32 = 0xC020_660B;
const FIEMAP_EXTENT_LAST: u32 = 0x0000_0001;
const FIEMAP_EXTENT_SHARED: u32 = 0x0000_2000;
/// extents asked for per call.
const BATCH: usize = 64;
/// calls per file before the answer is unknown: a file this fragmented is rare.
const MAX_CALLS: usize = 1024;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Extent {
    logical: u64,
    physical: u64,
    length: u64,
    reserved64: [u64; 2],
    flags: u32,
    reserved: [u32; 3],
}

#[repr(C)]
struct Request {
    start: u64,
    length: u64,
    flags: u32,
    mapped: u32,
    count: u32,
    reserved: u32,
    extents: [Extent; BATCH],
}

/// walks the extent map from the start until a shared extent or the last one.
fn any_shared(file: &File) -> Option<bool> {
    let mut start = 0_u64;
    for _ in 0..MAX_CALLS {
        let mut request = Request {
            start,
            length: u64::MAX - start,
            flags: 0,
            mapped: 0,
            count: BATCH as u32,
            reserved: 0,
            extents: [Extent::default(); BATCH],
        };
        // safety: the request is a `struct fiemap` followed by room for `count` extents, which is
        // all the kernel writes; the descriptor is open for the whole call.
        let result = unsafe {
            libc::ioctl(
                file.as_raw_fd(),
                FS_IOC_FIEMAP as libc::Ioctl,
                &raw mut request,
            )
        };
        if result != 0 {
            return None;
        }
        let mapped = (request.mapped as usize).min(BATCH);
        let extents = &request.extents[..mapped];
        if extents
            .iter()
            .any(|extent| extent.flags & FIEMAP_EXTENT_SHARED != 0)
        {
            return Some(true);
        }
        let Some(last) = extents.last() else {
            // no extent from here on: a hole to the end, or an empty file.
            return Some(false);
        };
        if last.flags & FIEMAP_EXTENT_LAST != 0 {
            return Some(false);
        }
        start = last.logical.checked_add(last.length)?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_never_supplies_the_filesystem_of_its_destination() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(dir.path(), &link).unwrap();
        assert!(target_filesystem(dir.path()).is_some());
        assert_eq!(target_filesystem(&link), None);
    }

    #[test]
    fn only_xfs_and_ocfs2_are_checked() {
        assert!(checked_on(Some("xfs")));
        assert!(checked_on(Some("ocfs2")));
        for other in [None, Some("ext4"), Some("btrfs"), Some("ecryptfs")] {
            assert!(!checked_on(other), "{other:?}");
        }
    }

    #[test]
    fn a_plain_file_shares_nothing_and_a_swapped_name_is_not_opened() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        std::fs::write(&path, vec![7_u8; 64 * 1024]).unwrap();
        let meta = std::fs::symlink_metadata(&path).unwrap();
        // ext4 and tmpfs never report shared extents; a filesystem without fiemap is unknown.
        assert_ne!(shares_blocks(&path, &meta), Some(true));
        let other = dir.path().join("other");
        std::fs::write(&other, b"x").unwrap();
        std::fs::rename(&other, &path).unwrap();
        assert_eq!(shares_blocks(&path, &meta), None);
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert_eq!(shares_blocks(&link, &meta), None);
    }

    #[test]
    fn the_request_is_the_kernel_layout() {
        assert_eq!(std::mem::size_of::<Extent>(), 56);
        assert_eq!(std::mem::offset_of!(Request, extents), 32);
    }
}
