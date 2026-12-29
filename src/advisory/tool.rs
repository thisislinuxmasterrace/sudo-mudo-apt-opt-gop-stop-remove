//! where a probe that runs as root finds its tool. a bare name would be looked up in `PATH`, which
//! sudo may keep from the caller, so a probe would run whatever the caller put first there. only
//! fixed system directories are searched, and a tool is used only when nobody but root can change
//! it or redirect any part of the path to it.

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

/// return the checked path itself. /sbin and the nixos store use symlinks, so check both
/// the directories containing the links and those containing the files they point at.
fn find_in<'a>(
    directories: impl Iterator<Item = &'a Path>,
    name: &str,
    owner: u32,
) -> Option<PathBuf> {
    directories
        .map(|directory| directory.join(name))
        .find_map(|path| trusted(&path, owner, 40))
}

fn trusted(path: &Path, owner: u32, links: u8) -> Option<PathBuf> {
    use std::path::Component;

    if !path.is_absolute() {
        return None;
    }
    let mut resolved = PathBuf::new();
    let mut parts = path.components();
    while let Some(part) = parts.next() {
        match part {
            Component::RootDir => resolved.push("/"),
            Component::Normal(name) => resolved.push(name),
            Component::ParentDir => {
                resolved.pop();
                continue;
            }
            Component::CurDir => continue,
            _ => return None,
        }
        let meta = fs::symlink_metadata(&resolved).ok()?;
        if meta.uid() != owner && !(meta.is_dir() && meta.uid() == 0) {
            return None;
        }
        if meta.is_symlink() {
            let target = fs::read_link(&resolved).ok()?;
            resolved.pop();
            return trusted(
                &resolved.join(target).join(parts.as_path()),
                owner,
                links.checked_sub(1)?,
            );
        }
        // a multi-user nix store has mode 1775. the sticky bit protects the next root-owned
        // directory entry. still reject a writable directory directly containing the tool.
        let sticky_parent = meta.is_dir() && meta.mode() & 0o1000 != 0;
        if meta.mode() & 0o022 != 0 && !sticky_parent {
            return None;
        }
        if parts.as_path().as_os_str().is_empty() {
            let parent = fs::symlink_metadata(resolved.parent()?).ok()?;
            return (meta.is_file() && parent.mode() & 0o022 == 0).then_some(resolved);
        }
        if !meta.is_dir() {
            return None;
        }
    }
    None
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
        assert_eq!(found.as_ref(), Some(&real));
        fs::set_permissions(bin.path(), fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(find_in([bin.path()].into_iter(), "zpool", owner), None);
        fs::set_permissions(bin.path(), fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o757)).unwrap();
        assert_eq!(find_in([bin.path()].into_iter(), "zpool", owner), None);
    }

    #[test]
    fn a_sticky_store_protects_the_package_but_not_a_writable_tool() {
        let owner = nix::unistd::geteuid().as_raw();
        let store = tempfile::tempdir().unwrap();
        let bin = store.path().join("package/bin");
        fs::create_dir_all(&bin).unwrap();
        for dir in [bin.as_path(), bin.parent().unwrap()] {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let real = tool(&bin, "zfs", 0o555);
        let find = || find_in(std::iter::once(bin.as_path()), "zfs", owner);
        fs::set_permissions(store.path(), fs::Permissions::from_mode(0o775)).unwrap();
        assert_eq!(find(), None);
        fs::set_permissions(store.path(), fs::Permissions::from_mode(0o1775)).unwrap();
        assert_eq!(find().as_ref(), Some(&real));
        tool(store.path(), "zpool", 0o555);
        std::os::unix::fs::symlink("../../package/../zpool", bin.join("zpool")).unwrap();
        assert_eq!(
            find_in(std::iter::once(bin.as_path()), "zpool", owner),
            None
        );
        fs::set_permissions(&real, fs::Permissions::from_mode(0o775)).unwrap();
        assert_eq!(find(), None);
    }

    #[test]
    fn relative_links_need_trusted_ancestors_and_a_finite_chain() {
        let owner = nix::unistd::geteuid().as_raw();
        let root = tempfile::tempdir().unwrap();
        fs::set_permissions(root.path(), fs::Permissions::from_mode(0o755)).unwrap();
        let bin = root.path().join("bin");
        let store = root.path().join("store");
        for dir in [&bin, &store] {
            fs::create_dir(dir).unwrap();
            fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let real = tool(&store, "zfs", 0o555);
        std::os::unix::fs::symlink("../store/zfs", bin.join("zfs")).unwrap();
        std::os::unix::fs::symlink("btrfs", bin.join("btrfs")).unwrap();
        let find = |name| find_in(std::iter::once(bin.as_path()), name, owner);
        assert_eq!(find("zfs"), Some(real));
        assert_eq!(find("btrfs"), None);
        fs::set_permissions(root.path(), fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(find("zfs"), None);
    }
}
