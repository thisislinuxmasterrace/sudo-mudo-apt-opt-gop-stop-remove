//! a repeated name can reach the same file through a separate bind mount.
//! check its thumbnail address and its own mount's trash without reading the data.

use std::ffi::OsStr;
use std::fs::File;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use nix::fcntl::{OFlag, open};
use nix::sys::stat::Mode;

/// the user may have opened a file through a link in its parents. never
/// simplify link/../file into an unrelated cache key. gio gives // and /
/// different uris even though linux treats them as the same root.
pub(super) fn add_name<'a>(
    real: &Path,
    given: &'a Path,
    names: &mut Vec<&'a Path>,
    second_uris: &mut Vec<&'a Path>,
) {
    use std::os::unix::ffi::OsStrExt;
    if has_parent_step(given) {
        return;
    }
    let raw = given.as_os_str().as_bytes();
    let single = if raw.starts_with(b"//") && !raw.starts_with(b"///") {
        second_uris.push(given);
        Path::new(OsStr::from_bytes(&raw[1..]))
    } else {
        given
    };
    if single != real {
        names.push(single);
    }
}

fn has_parent_step(path: &Path) -> bool {
    path.components().any(|c| c == Component::ParentDir)
}

/// a directory may have been replaced by a link since the walk. compare the
/// final entries without following either of them before using their names.
pub(super) fn identity(path: &Path, given: &Path, directory: bool) -> Option<(u64, u64)> {
    if !path.is_absolute() || !given.is_absolute() || has_parent_step(path) {
        return None;
    }
    let meta = std::fs::symlink_metadata(path).ok()?;
    if (directory && !meta.is_dir()) || (!directory && !meta.is_file()) {
        return None;
    }
    if given != path {
        let other = std::fs::symlink_metadata(given).ok()?;
        if other.dev() != meta.dev()
            || other.ino() != meta.ino()
            || other.file_type() != meta.file_type()
        {
            return None;
        }
    }
    Some((meta.dev(), meta.ino()))
}

pub(super) struct Repeat {
    pub(super) real: PathBuf,
    pub(super) point: Option<PathBuf>,
}

pub(super) fn repeat(path: &Path, identity: (u64, u64), first: &Path) -> Option<Repeat> {
    let fd = open(
        path,
        OFlag::O_PATH | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let file = File::from(fd);
    let meta = file.metadata().ok()?;
    if (meta.dev(), meta.ino()) != identity || meta.file_type().is_symlink() {
        return None;
    }
    let real = std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).ok()?;
    if !real.is_absolute() || has_parent_step(&real) {
        return None;
    }
    let point = if real == first {
        None
    } else {
        crate::storage::mountinfo::for_report(&file).map(|report| report.mount.point)
    };
    Some(Repeat { real, point })
}
