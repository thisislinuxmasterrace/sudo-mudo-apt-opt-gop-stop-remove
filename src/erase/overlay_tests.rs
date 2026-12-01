//! an overlay without `redirect_dir=on` refuses to rename a directory from a lower layer (exdev).
//! the emptied directory is then removed by name after an identity check. the exdev comes from the
//! fault seam and the overlay parent from the at seam, so these run on any linux filesystem.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::log::Log;
use crate::log::test_support::Memory;

use super::Options;
use super::at::seam::{self, Stage};
use super::tests::write_file;

fn options() -> Options {
    Options {
        verbose: false,
        force: true,
        kill_holders: false,
        allow_protected: false,
        quiet: true,
        read_back: false,
    }
}

/// tree/sub/file.txt. one entry per directory, so the renames run in a fixed order: file.txt (1),
/// sub (2), tree (3).
fn tree() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("tree");
    let sub = tree.join("sub");
    fs::create_dir_all(&sub).unwrap();
    write_file(&sub, "file.txt", b"lower data");
    (dir, tree, sub)
}

const SUB_RENAME: usize = 2;

fn erase_with_exdev_at(nth: usize, tree: &Path, overlay: bool, log: &Log) -> io::Result<bool> {
    let erase = || {
        crate::fault::with_failure("renameat2", nth, libc::EXDEV, || {
            super::erase_path(tree, &options(), &[], Some(log))
        })
    };
    if overlay {
        seam::as_overlay(erase)
    } else {
        erase()
    }
}

fn record<'a>(text: &'a str, path: &Path) -> &'a str {
    let field = format!("\"path\":\"{}\"", path.display());
    text.lines()
        .find(|line| line.contains(&field))
        .unwrap_or_else(|| panic!("no record for {}: {text}", path.display()))
}

#[test]
fn an_emptied_lower_directory_is_removed_by_name() {
    let (dir, tree, sub) = tree();
    let memory = Memory::default();
    let log = Log::new(Path::new("erase.log"), Box::new(memory.clone()));

    let kept = erase_with_exdev_at(SUB_RENAME, &tree, true, &log).unwrap();

    assert!(!kept);
    assert!(!tree.exists());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    let text = memory.text();
    assert!(
        record(&text, &sub).contains("\"result\":\"removed\""),
        "{text}"
    );
    assert!(
        record(&text, &tree).contains("\"result\":\"removed\""),
        "{text}"
    );
}

#[test]
fn a_lower_top_directory_is_removed_by_name() {
    let (dir, tree, _) = tree();
    let memory = Memory::default();
    let log = Log::new(Path::new("erase.log"), Box::new(memory.clone()));

    let kept = erase_with_exdev_at(3, &tree, true, &log).unwrap();

    assert!(!kept);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn exdev_outside_an_overlay_keeps_the_directory_with_an_error() {
    let (dir, tree, sub) = tree();
    // a temporary directory that really is on overlay (some containers) takes the removal path.
    if nix::sys::statfs::statfs(dir.path())
        .is_ok_and(|fs| fs.filesystem_type() == nix::sys::statfs::OVERLAYFS_SUPER_MAGIC)
    {
        return;
    }
    let memory = Memory::default();
    let log = Log::new(Path::new("erase.log"), Box::new(memory.clone()));

    let error = erase_with_exdev_at(SUB_RENAME, &tree, false, &log).unwrap_err();

    assert!(
        error.to_string().contains("1 entry could not be erased"),
        "{error}"
    );
    assert!(sub.is_dir());
    assert_eq!(fs::read_dir(&sub).unwrap().count(), 0);
    let text = memory.text();
    assert!(
        record(&text, &sub).contains("\"result\":\"failed\""),
        "{text}"
    );
}

#[test]
fn a_directory_swapped_before_the_removal_is_kept() {
    let (dir, tree, sub) = tree();
    let moved = dir.path().join("moved");
    let memory = Memory::default();
    let log = Log::new(Path::new("erase.log"), Box::new(memory.clone()));
    let (from, to) = (sub.clone(), moved.clone());
    seam::set(Stage::Hide, Some("sub"), move |_| {
        fs::rename(&from, &to).unwrap();
        fs::create_dir(&from).unwrap();
        write_file(&from, "other.txt", b"someone else");
    });

    let error = erase_with_exdev_at(SUB_RENAME, &tree, true, &log).unwrap_err();

    assert!(
        error.to_string().contains("1 entry could not be erased"),
        "{error}"
    );
    assert_eq!(fs::read(sub.join("other.txt")).unwrap(), b"someone else");
    assert!(moved.is_dir());
    let text = memory.text();
    assert!(
        record(&text, &sub).contains("\"result\":\"failed\",\"overwritten\":false"),
        "{text}"
    );
}

#[test]
fn a_lower_directory_that_is_not_empty_is_kept() {
    let (_dir, tree, sub) = tree();
    let memory = Memory::default();
    let log = Log::new(Path::new("erase.log"), Box::new(memory.clone()));
    let late = sub.clone();
    seam::set(Stage::Hide, Some("sub"), move |_| {
        write_file(&late, "late.txt", b"written meanwhile");
    });

    let error = erase_with_exdev_at(SUB_RENAME, &tree, true, &log).unwrap_err();

    assert!(
        error.to_string().contains("1 entry could not be erased"),
        "{error}"
    );
    assert_eq!(
        fs::read(sub.join("late.txt")).unwrap(),
        b"written meanwhile"
    );
    assert!(!sub.join("file.txt").exists());
    let text = memory.text();
    let line = record(&text, &sub);
    assert!(line.contains("\"result\":\"failed\""), "{text}");
    assert!(line.contains("\"detail\":\"io\""), "{text}");
}
