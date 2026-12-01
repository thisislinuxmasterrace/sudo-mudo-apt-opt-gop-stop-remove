//! inventory for hard links whose names are all selected inside one unix tree.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::CStr;
use std::fs::File;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use nix::fcntl::{AtFlags, OFlag};
use nix::sys::stat::{FileStat, SFlag, fstatat};

use super::at::{file_kind, open_checked};
use super::mount::{MountTable, is_boundary};
use super::walk::is_excluded;

type Identity = (u64, u64);

#[derive(Default)]
pub(super) struct TreeLinks(RefCell<HashMap<Identity, u64>>);

#[allow(clippy::unnecessary_cast)]
fn identity(st: &FileStat) -> Identity {
    (st.st_dev as u64, st.st_ino as u64)
}

impl TreeLinks {
    /// `shown` names the tree in errors, `real` is its opened path for mount lookups.
    pub(super) fn collect(
        parent: &File,
        name: &CStr,
        st: &FileStat,
        shown: &Path,
        real: &Path,
        excludes: &[String],
        mounts: &MountTable,
    ) -> io::Result<Self> {
        let mut counts = HashMap::new();
        let mut seen = HashSet::new();
        let tree = Tree {
            shown,
            excludes,
            mounts,
        };
        // stop before erasing when the inventory cannot prove which entries were selected.
        collect(
            parent,
            name,
            st,
            real,
            Path::new(""),
            &tree,
            &mut seen,
            &mut counts,
        )?;
        Ok(Self(RefCell::new(counts)))
    }

    #[allow(clippy::unnecessary_cast)]
    pub(super) fn contains_all(&self, st: &FileStat) -> bool {
        self.0.borrow().get(&identity(st)).copied() == Some(st.st_nlink as u64)
    }

    pub(super) fn removed(&self, st: &FileStat) {
        if let Some(count) = self.0.borrow_mut().get_mut(&identity(st)) {
            *count = count.saturating_sub(1);
        }
    }
}

/// what stays the same for every entry of one inventory.
struct Tree<'a> {
    /// the tree as the command line names it.
    shown: &'a Path,
    excludes: &'a [String],
    mounts: &'a MountTable,
}

impl Tree<'_> {
    /// an inventory error that names the entry `rel` inside the tree.
    fn failed(&self, rel: &Path, err: io::Error) -> io::Error {
        // joining an empty path would add a trailing slash.
        let entry = if rel.as_os_str().is_empty() {
            self.shown.to_path_buf()
        } else {
            self.shown.join(rel)
        };
        io::Error::new(
            err.kind(),
            format!("{}: hard-link inventory: {err}", crate::ui::shown(&entry)),
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn collect(
    parent: &File,
    name: &CStr,
    st: &FileStat,
    real: &Path,
    rel: &Path,
    tree: &Tree<'_>,
    seen: &mut HashSet<Identity>,
    counts: &mut HashMap<Identity, u64>,
) -> io::Result<()> {
    super::interrupt::check_interrupted()?;
    // the walk keeps and reports entries past the depth limit; here they are left out. a name that
    // is not counted only makes more hard links refused.
    if super::check_depth(rel).is_err() {
        return Ok(());
    }
    if file_kind(st) == SFlag::S_IFREG {
        if st.st_nlink > 1 {
            *counts.entry(identity(st)).or_default() += 1;
        }
    } else if file_kind(st) == SFlag::S_IFDIR && seen.insert(identity(st)) {
        let dir = open_checked(
            parent,
            name,
            OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
            st,
        )
        .map_err(|err| tree.failed(rel, err))?;
        let names = super::unix::list_names(&dir).map_err(|err| tree.failed(rel, err))?;
        for name in names {
            let entry = std::ffi::OsStr::from_bytes(name.to_bytes());
            let rel = rel.join(entry);
            if is_excluded(tree.excludes, &rel) {
                continue;
            }
            let real = real.join(entry);
            let child = fault_errno!(
                "fstatat",
                fstatat(&dir, name.as_c_str(), AtFlags::AT_SYMLINK_NOFOLLOW)
            )
            .map_err(|err| tree.failed(&rel, err.into()))?;
            // the walk refuses protected directories and keeps them, so their names are not
            // selected. the inventory runs only without the protected-path override.
            if crate::safety::unix::check_walk_entry(&child, false).is_err() {
                continue;
            }
            if !is_boundary(&child, st, &real, tree.mounts).map_err(|err| tree.failed(&rel, err))? {
                collect(&dir, &name, &child, &real, &rel, tree, seen, counts)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// runs the inventory of `tree` inside `parent`, named `shown` in errors.
    fn inventory(parent: &Path, shown: &Path) -> io::Result<TreeLinks> {
        let dir = File::open(parent).unwrap();
        let st = fstatat(&dir, c"tree", AtFlags::AT_SYMLINK_NOFOLLOW).unwrap();
        TreeLinks::collect(
            &dir,
            c"tree",
            &st,
            shown,
            &parent.join("tree"),
            &[],
            &MountTable::read(),
        )
    }

    #[test]
    fn a_failed_stat_names_the_entry_inside_the_tree() {
        let parent = tempfile::tempdir().unwrap();
        std::fs::create_dir(parent.path().join("tree")).unwrap();
        std::fs::write(parent.path().join("tree/file"), b"data").unwrap();

        let err = crate::fault::with_failure("fstatat", 1, libc::EACCES, || {
            inventory(parent.path(), Path::new("shown/tree"))
        })
        .err()
        .unwrap();

        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert!(
            err.to_string()
                .starts_with("shown/tree/file: hard-link inventory: "),
            "{err}"
        );
    }

    #[test]
    fn entries_past_the_depth_limit_are_left_out_of_the_counts() {
        let parent = tempfile::tempdir().unwrap();
        let tree = parent.path().join("tree");
        let mut deep = tree.clone();
        for _ in 0..=crate::erase::MAX_DEPTH {
            deep.push("d");
        }
        std::fs::create_dir_all(&deep).unwrap();
        let shallow = tree.join("shallow");
        let twin = tree.join("twin");
        let linked_deep = tree.join("linked-deep");
        std::fs::write(&shallow, b"data").unwrap();
        std::fs::hard_link(&shallow, &twin).unwrap();
        std::fs::write(&linked_deep, b"data").unwrap();
        std::fs::hard_link(&linked_deep, deep.join("f")).unwrap();

        let links = inventory(parent.path(), Path::new("tree")).unwrap();

        let stat = |path: &Path| nix::sys::stat::lstat(path).unwrap();
        assert!(links.contains_all(&stat(&shallow)));
        assert!(!links.contains_all(&stat(&linked_deep)));
    }
}
