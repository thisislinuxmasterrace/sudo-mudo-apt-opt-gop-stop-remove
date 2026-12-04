//! where a probe that runs as root finds its tool. a bare name would be looked up in `PATH`, which
//! sudo may keep from the caller, so a probe would run whatever the caller put first there. only
//! fixed system directories are searched, and a tool is used only when nobody but root can change
//! it or the directory that holds it.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// the system directories, `/run/current-system/sw/bin` for nixos last.
const DIRECTORIES: &[&str] = &[
    "/usr/sbin",
    "/usr/bin",
    "/sbin",
    "/bin",
    "/usr/local/sbin",
    "/usr/local/bin",
    "/run/current-system/sw/bin",
];

/// the path of the tool `name` in the system directories, or `None` when there is no such tool
/// that only root can change. a probe without its tool supplies nothing, as when it is missing.
pub(crate) fn system_tool(name: &str) -> Option<PathBuf> {
    // a test puts its fake tool in a directory of its own, owned by whoever runs the tests.
    #[cfg(test)]
    if let Some(directory) = std::env::var_os("MUDO_TEST_TOOL_DIR") {
        let owner = nix::unistd::geteuid().as_raw();
        return find_in(std::iter::once(Path::new(&directory)), name, owner);
    }
    find_in(DIRECTORIES.iter().map(Path::new), name, 0)
}

/// the first `name` in `directories` that `owner` owns, with no write bit for group or others on
/// the file it resolves to and on that file's directory.
fn find_in<'a>(
    directories: impl Iterator<Item = &'a Path>,
    name: &str,
    owner: u32,
) -> Option<PathBuf> {
    directories
        .map(|directory| directory.join(name))
        .find(|path| trusted(path, owner))
}

fn trusted(path: &Path, owner: u32) -> bool {
    let locked = |meta: &fs::Metadata| meta.uid() == owner && meta.mode() & 0o022 == 0;
    // links are followed: /sbin is often a link to /usr/sbin, and nixos links every tool into the
    // store. what counts is the file that runs and the directory that holds it.
    let Ok(real) = fs::canonicalize(path) else {
        return false;
    };
    let file = fs::metadata(&real);
    let directory = real.parent().map(fs::metadata);
    matches!(file, Ok(meta) if meta.is_file() && locked(&meta))
        && matches!(directory, Some(Ok(meta)) if locked(&meta))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn tool(directory: &Path, name: &str, mode: u32) -> PathBuf {
        let path = directory.join(name);
        fs::write(&path, b"#!/bin/sh\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        path
    }

    #[test]
    fn only_a_tool_that_nobody_else_can_change_is_found() {
        let owner = nix::unistd::geteuid().as_raw();
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        fs::set_permissions(first.path(), fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(second.path(), fs::Permissions::from_mode(0o755)).unwrap();
        let dirs = [first.path(), second.path()];
        // a group-writable copy comes first and is passed over.
        tool(first.path(), "zfs", 0o775);
        let good = tool(second.path(), "zfs", 0o755);
        assert_eq!(find_in(dirs.into_iter(), "zfs", owner), Some(good));
        // another owner, a missing tool and a directory others can write to find nothing.
        assert_eq!(find_in(dirs.into_iter(), "zfs", owner + 1), None);
        assert_eq!(find_in(dirs.into_iter(), "btrfs", owner), None);
        fs::set_permissions(second.path(), fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(find_in(dirs.into_iter(), "zfs", owner), None);
    }

    #[test]
    fn a_link_is_judged_by_the_file_it_resolves_to() {
        let owner = nix::unistd::geteuid().as_raw();
        let store = tempfile::tempdir().unwrap();
        let bin = tempfile::tempdir().unwrap();
        fs::set_permissions(store.path(), fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(bin.path(), fs::Permissions::from_mode(0o755)).unwrap();
        let real = tool(store.path(), "zpool", 0o555);
        std::os::unix::fs::symlink(&real, bin.path().join("zpool")).unwrap();
        let found = find_in([bin.path()].into_iter(), "zpool", owner);
        assert_eq!(found, Some(bin.path().join("zpool")));
        fs::set_permissions(&real, fs::Permissions::from_mode(0o757)).unwrap();
        assert_eq!(find_in([bin.path()].into_iter(), "zpool", owner), None);
    }
}
