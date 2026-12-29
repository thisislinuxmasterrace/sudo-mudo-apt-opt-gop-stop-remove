//! unix erase: walks a tree through open directory descriptors and erases each entry.
//! entries are stat'ed, opened and renamed relative to a descriptor, never by a full path. files and
//! directories are opened with an identity check, and every entry is renamed to a hidden name and
//! checked again before it is deleted. `real` (the path of the opened parent plus names) is used only
//! for mount lookups.

use std::ffi::{CStr, CString, OsStr};
use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use nix::dir::Dir;
use nix::fcntl::{AtFlags, OFlag};
use nix::sys::stat::{FileStat, Mode, SFlag, fstat, fstatat};

use crate::log::{Done, Kind, Log};

use super::at::{file_kind, is_directory_at, with_owner_access};
use super::hard_link::{HardLinkRule, hard_link_rule, running_as_root};
use super::hidden::remove_checked;
use super::interrupt::check_interrupted;
use super::mount::{MountTable, is_boundary};
use super::report::{
    CLOUD_PLACEHOLDER, EXCLUDED, HARD_LINK_ALLOWED, INTERNAL_HARD_LINK, MOUNT_BOUNDARY,
    SPECIAL_FILE, held_failures, log_done, log_object, log_stopped, unseen,
};
#[cfg(test)]
pub(super) use super::unix_file::FLAGGED;
use super::unix_file::erase_file_at;
use super::walk::{Walk, is_excluded};
use super::{Options, Selected};

/// erases a file, a directory tree, or a symbolic link.
///
/// symbolic links are removed without being followed, so their targets are never touched.
/// directories are erased depth-first. a failing entry is reported and skipped; its directory
/// is kept, so the error for the whole tree is returned.
///
/// entries matching `excludes` are kept on purpose: their directories are kept too, and the result is
/// `Ok(true)` (something was kept because of `--exclude`), which is not a failure.
#[cfg(test)]
pub fn erase_path(
    path: &Path,
    opts: &Options,
    excludes: &[String],
    log: Option<&Log>,
) -> io::Result<bool> {
    let selected = Selected::open(path)?;
    erase_selected(
        path,
        &selected,
        opts,
        excludes,
        log,
        &super::Removals::default(),
        None,
    )
}

pub fn erase_selected(
    path: &Path,
    selected: &Selected,
    opts: &Options,
    excludes: &[String],
    log: Option<&Log>,
    removals: &super::Removals,
    selection: Option<&super::Selection>,
) -> io::Result<bool> {
    let Selected { dir, entry, st, .. } = selected;
    let current_real = selected
        .current_real()
        .map_err(|err| unseen(log, path, err))?;
    let real = &current_real;
    let now = fstatat(dir, entry.as_c_str(), AtFlags::AT_SYMLINK_NOFOLLOW).map_err(|err| {
        unseen(
            log,
            path,
            super::selection::lookup_error(selection, Path::new(""), err.into()),
        )
    })?;
    if now.st_dev != st.st_dev || now.st_ino != st.st_ino || file_kind(&now) != file_kind(st) {
        if selection.is_some() {
            return Err(unseen(log, path, super::changed(Path::new(""))));
        }
        return Err(unseen(
            log,
            path,
            io::Error::other("selected entry changed after validation"),
        ));
    }
    let st = &now;
    if let Some(selection) = selection {
        let (kind, size) = stat_kind(st);
        selection
            .check_stat(Path::new(""), st, kind, size)
            .map_err(|err| unseen(log, path, err))?;
    }
    crate::safety::unix::check_entry(dir, st, opts.allow_protected)
        .map_err(|err| unseen(log, path, err))?;
    let parent_st = fstat(dir).map_err(|err| unseen(log, path, io::Error::from(err)))?;
    // read for each argument, so a mount made while an earlier one was erased is seen.
    let mounts = MountTable::read();
    // a mount point cannot be renamed away: refuse before erasing anything inside it.
    let boundary =
        is_boundary(st, &parent_st, real, &mounts).map_err(|err| unseen(log, path, err))?;
    if boundary {
        let err =
            io::Error::other("is a mount point or on another filesystem, refusing to erase it");
        let (kind, size) = stat_kind(st);
        log_object(log, path, kind, size, Done::Refused, Some(MOUNT_BOUNDARY));
        return Err(err);
    }
    let tree_links =
        if running_as_root() && !opts.allow_protected && file_kind(st) == SFlag::S_IFDIR {
            super::tree_links::TreeLinks::collect(dir, entry, st, path, real, excludes, &mounts)
                .map_err(|err| inventory_stopped(log, path, st, err))?
        } else {
            super::tree_links::TreeLinks::default()
        };
    let walk = Walk {
        selection,
        rel: Path::new(""),
        excludes,
        log,
        mounts: &mounts,
        tree_links: &tree_links,
        removals,
        parent: &parent_st,
    };
    erase_object(dir, entry.as_c_str(), st, path, real, walk, opts)
}

/// erases one entry and writes its line to the log. `st` is its stat, taken without following links.
fn erase_object(
    parent: &File,
    name: &CStr,
    st: &FileStat,
    shown: &Path,
    real: &Path,
    walk: Walk<'_>,
    opts: &Options,
) -> io::Result<bool> {
    log_stopped(walk.log)?;
    let (kind, size) = stat_kind(st);
    let rule = hard_link_rule(running_as_root(), st.st_nlink > 1, opts.allow_protected);
    let refused = if kind == Kind::Other {
        Some(SPECIAL_FILE)
    } else if kind == Kind::File
        && rule == HardLinkRule::Refuse
        && !walk.tree_links.contains_all(st)
    {
        Some(crate::document::Code::HardLink.as_str())
    } else {
        None
    };
    let unlink_only =
        kind == Kind::File && rule == HardLinkRule::Refuse && walk.tree_links.contains_all(st);
    let detail =
        (kind == Kind::File && rule == HardLinkRule::EraseWithWarning).then_some(HARD_LINK_ALLOWED);
    // checked before each object, so nothing new is started after a signal.
    let handled =
        check_interrupted().and_then(|()| erase_entry(parent, name, st, shown, real, walk, opts));
    if matches!(handled, Ok(Handled::Erased | Handled::NameOnly)) {
        walk.removals
            .record(walk.parent, OsStr::from_bytes(name.to_bytes()));
    }
    if matches!(handled, Ok(Handled::NameOnly)) {
        log_object(
            walk.log,
            shown,
            kind,
            size,
            Done::Removed,
            Some(CLOUD_PLACEHOLDER),
        );
        return Ok(false);
    }
    let result = handled.map(|handled| handled == Handled::Kept);
    if result.as_ref().is_ok_and(|kept| !kept) && unlink_only {
        log_object(
            walk.log,
            shown,
            kind,
            size,
            Done::Removed,
            Some(INTERNAL_HARD_LINK),
        );
        return result;
    }
    log_done(walk.log, shown, kind, size, &result, refused, detail);
    result
}

/// writes the entry of a selected directory whose hard-link inventory stopped. the directory was
/// already inspected, so the entry keeps its kind; an interrupt is recorded like any other interrupt.
fn inventory_stopped(log: Option<&Log>, shown: &Path, st: &FileStat, err: io::Error) -> io::Error {
    let (kind, size) = stat_kind(st);
    let result: io::Result<bool> = Err(err);
    log_done(log, shown, kind, size, &result, None, None);
    let Err(err) = result else {
        unreachable!("the result is the inventory error")
    };
    err
}

/// what happened to an entry the erase handled without an error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Handled {
    /// overwritten as needed and removed.
    Erased,
    /// a file with no local data: its name was removed and nothing was written.
    NameOnly,
    /// kept because an entry inside is excluded by `--exclude`.
    Kept,
}

impl Handled {
    fn kept(kept: bool) -> Self {
        if kept { Self::Kept } else { Self::Erased }
    }
}

/// kind of an entry from its stat, and its size: only regular files have one.
fn stat_kind(st: &FileStat) -> (Kind, u64) {
    let kind = file_kind(st);
    if kind == SFlag::S_IFREG {
        (Kind::File, u64::try_from(st.st_size).unwrap_or(0))
    } else if kind == SFlag::S_IFDIR {
        (Kind::Dir, 0)
    } else if kind == SFlag::S_IFLNK {
        (Kind::Link, 0)
    } else {
        (Kind::Other, 0)
    }
}

/// writes the entry of an excluded entry, which is not erased. it is only stat'ed for the log.
fn log_excluded_at(log: Option<&Log>, dir: &File, name: &CStr, shown: &Path) {
    let (kind, size) = fstatat(dir, name, AtFlags::AT_SYMLINK_NOFOLLOW)
        .ok()
        .as_ref()
        .map_or((Kind::Other, 0), stat_kind);
    log_object(log, shown, kind, size, Done::Skipped, Some(EXCLUDED));
}

/// erases `name` inside the open directory `parent`. `st` is its stat, taken without following links.
/// a link is never opened: it is hidden, checked against `st` and deleted like the other entries.
fn erase_entry(
    parent: &File,
    name: &CStr,
    st: &FileStat,
    shown: &Path,
    real: &Path,
    walk: Walk<'_>,
    opts: &Options,
) -> io::Result<Handled> {
    let kind = file_kind(st);
    super::check_depth(walk.rel)?;
    if let Some(selection) = walk.selection {
        let (kind, size) = stat_kind(st);
        selection.check_stat(walk.rel, st, kind, size)?;
    }
    if walk.rel.as_os_str().is_empty() {
        // the command-line target: the full check, ancestors included.
        crate::safety::unix::check_entry(parent, st, opts.allow_protected)?;
    } else {
        // inside the walk the identity is enough; see `check_walk_entry`.
        crate::safety::unix::check_walk_entry(st, opts.allow_protected)?;
    }
    if kind == SFlag::S_IFLNK {
        remove_checked(parent, name, st, real).map(|()| Handled::Erased)
    } else if kind == SFlag::S_IFDIR {
        erase_dir_at(parent, name, st, shown, real, walk, opts).map(Handled::kept)
    } else if kind == SFlag::S_IFREG {
        if running_as_root()
            && !opts.allow_protected
            && st.st_nlink > 1
            && walk.tree_links.contains_all(st)
        {
            // remove redundant names without writing shared data; overwrite only the last name.
            remove_checked(parent, name, st, real)?;
            walk.tree_links.removed(st);
            return Ok(Handled::Erased);
        }
        erase_file_at(parent, name, st, shown, real, opts, walk.log)
    } else {
        Err(super::special_file())
    }
}

/// erases the contents of a directory, then removes it. the directory is opened with an identity
/// check, and hidden and checked again before it is removed; the removal fails on a non-empty directory.
fn erase_dir_at(
    parent: &File,
    name: &CStr,
    st: &FileStat,
    shown: &Path,
    real: &Path,
    walk: Walk<'_>,
    opts: &Options,
) -> io::Result<bool> {
    if with_owner_access(
        parent,
        name,
        st,
        OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
        Mode::S_IRWXU,
        |dir| erase_contents(dir, st, shown, real, walk, opts),
    )? {
        return Ok(true);
    }
    log_stopped(walk.log)?;
    check_interrupted()?;
    remove_checked(parent, name, st, real).map(|()| false)
}

/// erases every entry of the open directory `dir`, whose stat is `dir_st`. a failing entry is
/// reported and skipped, and the directory is kept. returns true when an entry was kept because of
/// `--exclude`, here or in a subdirectory; the caller then keeps this directory too.
fn erase_contents(
    dir: &File,
    dir_st: &FileStat,
    shown: &Path,
    real: &Path,
    walk: Walk<'_>,
    opts: &Options,
) -> io::Result<bool> {
    let names = list_names(dir)?;
    if let Some(selection) = walk.selection {
        selection.check_names(
            walk.rel,
            walk.excludes,
            names.iter().map(|name| OsStr::from_bytes(name.to_bytes())),
        )?;
    }
    let mut failed = 0usize;
    let mut excluded = 0usize;
    let mut kept_inside = false;
    for name in &names {
        log_stopped(walk.log)?;
        let entry = OsStr::from_bytes(name.to_bytes());
        let entry_shown = shown.join(entry);
        let entry_real = real.join(entry);
        let entry_rel = walk.rel.join(entry);
        // an excluded directory is not entered either.
        if is_excluded(walk.excludes, &entry_rel) {
            excluded += 1;
            log_excluded_at(walk.log, dir, name, &entry_shown);
            continue;
        }
        let child = Walk {
            rel: &entry_rel,
            parent: dir_st,
            ..walk
        };
        let result = match fstatat(dir, name.as_c_str(), AtFlags::AT_SYMLINK_NOFOLLOW) {
            Ok(st) => match is_boundary(&st, dir_st, &entry_real, walk.mounts) {
                Ok(true) if walk.selection.is_some_and(|s| s.selected(&entry_rel)) => {
                    Err(unseen(walk.log, &entry_shown, super::changed(&entry_rel)))
                }
                Ok(true) => {
                    let (kind, size) = stat_kind(&st);
                    log_object(
                        walk.log,
                        &entry_shown,
                        kind,
                        size,
                        Done::Skipped,
                        Some(MOUNT_BOUNDARY),
                    );
                    Err(io::Error::other(
                        "is a mount point or on another filesystem, skipped",
                    ))
                }
                Ok(false) => erase_object(dir, name, &st, &entry_shown, &entry_real, child, opts),
                Err(err) => Err(unseen(walk.log, &entry_shown, err)),
            },
            Err(err) => Err(unseen(
                walk.log,
                &entry_shown,
                super::selection::lookup_error(walk.selection, &entry_rel, err.into()),
            )),
        };
        match result {
            Ok(inside_kept) => kept_inside |= inside_kept,
            Err(err) => {
                if super::selection_changed(&err) {
                    return Err(super::report::changed_child(&entry_shown, err));
                }
                // an interrupt ends the walk. only the innermost entry is reported; directories above
                // it just pass the error up.
                if err.kind() == io::ErrorKind::Interrupted {
                    if !is_directory_at(dir, name) {
                        super::entry_failed(&entry_shown, &err);
                    }
                    return Err(err);
                }
                super::entry_failed(&entry_shown, &err);
                failed += 1;
            }
        }
    }
    // a failed tree also names its excluded entries, before the failure line of the caller.
    if excluded > 0 {
        crate::ui::message!(
            warning,
            "kept {}: {} excluded by --exclude",
            crate::ui::shown(shown),
            crate::ui::count(excluded as u64, "entry", "entries")
        );
    }
    if failed > 0 {
        return Err(held_failures(failed, shown));
    }
    Ok(excluded > 0 || kept_inside)
}

/// names in `dir` except `.` and `..`, read before anything is erased.
pub(super) fn list_names(dir: &File) -> io::Result<Vec<CString>> {
    // fdopendir takes ownership of the descriptor, so list a duplicate.
    let mut listing = Dir::from_fd(OwnedFd::from(dir.try_clone()?))?;
    let mut names = Vec::new();
    for entry in listing.iter() {
        let entry = entry?;
        let name = entry.file_name();
        if name != c"." && name != c".." {
            names.push(name.to_owned());
        }
    }
    Ok(names)
}
