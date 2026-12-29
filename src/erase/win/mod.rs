//! windows erase: compares each entry to the preview and each directory to the protected
//! identities. lookups by path still leave a race between a check and a path-based operation.
//! exercised on windows ci and a windows vm, not on real windows hardware.

use std::fs;
use std::fs::File;
use std::io;
use std::path::Path;

use crate::log::{Done, Kind, Log};
use crate::platform::windows::{FileId, file_id_of};
use crate::safety::windows::{Protected, protected};

use super::Options;
use super::mount::{device, is_mount_boundary};
use super::report::{
    CLOUD_PLACEHOLDER, EXCLUDED, MOUNT_BOUNDARY, SPECIAL_FILE, held_failures, log_done, log_object,
    log_stopped, unseen,
};
use super::walk::{Walk, is_excluded};

mod file;
mod locked;

use file::{ReadOnly, check_selected_name, erase_file, unlink_with_random_name};

/// erases a file, a directory tree, or a symbolic link.
///
/// symbolic links are removed without being followed, so their targets are never touched.
/// directories are erased depth-first. a failing entry is reported and skipped; its directory
/// is kept, so the error for the whole tree is returned.
#[cfg(test)]
pub fn erase_path(
    path: &Path,
    opts: &Options,
    excludes: &[String],
    log: Option<&Log>,
) -> io::Result<bool> {
    erase_path_with(path, opts, excludes, log, protected())
}

/// `erase_path` with the directories the walk must not enter given by the caller.
#[cfg(test)]
fn erase_path_with(
    path: &Path,
    opts: &Options,
    excludes: &[String],
    log: Option<&Log>,
    protected: &Protected,
) -> io::Result<bool> {
    erase_tree(path, opts, excludes, log, protected, None)
}

pub(crate) fn erase_planned(
    path: &Path,
    opts: &Options,
    excludes: &[String],
    log: Option<&Log>,
    selection: &super::Selection,
) -> io::Result<bool> {
    erase_tree(path, opts, excludes, log, protected(), Some(selection))
}

fn erase_tree(
    path: &Path,
    opts: &Options,
    excludes: &[String],
    log: Option<&Log>,
    protected: &Protected,
    selection: Option<&super::Selection>,
) -> io::Result<bool> {
    erase_within(
        path,
        Walk {
            selection,
            rel: Path::new(""),
            excludes,
            log,
        },
        opts,
        protected,
    )
}

fn erase_within(
    path: &Path,
    walk: Walk<'_>,
    opts: &Options,
    protected: &Protected,
) -> io::Result<bool> {
    log_stopped(walk.log)?;
    super::check_depth(walk.rel).map_err(|err| unseen(walk.log, path, err))?;
    // the target's assessment is in its log record; an entry needs only its own metadata, read
    // through a handle as the preview counted it.
    let meta = crate::entry::counted_metadata(path).map_err(|err| {
        unseen(
            walk.log,
            path,
            super::selection::lookup_error(walk.selection, walk.rel, err),
        )
    })?;
    let (kind, size) = meta_kind(&meta);
    let result =
        super::check_interrupted().and_then(|()| erase_kind(path, &meta, walk, opts, protected));
    // an overwritten offline or cloud-backed file, for the warning after a `-f` run.
    if kind == Kind::File
        && matches!(result, Ok(false))
        && !crate::storage::placeholder_of(&meta).is_empty()
    {
        super::note_placeholder();
    }
    // a refused reparse point that reports a placeholder flag is a cloud or offline placeholder.
    let refused = (kind == Kind::Other).then(|| {
        if crate::storage::placeholder_of(&meta).is_empty() {
            SPECIAL_FILE
        } else {
            CLOUD_PLACEHOLDER
        }
    });
    log_done(walk.log, path, kind, size, &result, refused, None);
    result
}

fn erase_kind(
    path: &Path,
    meta: &fs::Metadata,
    walk: Walk<'_>,
    opts: &Options,
    protected: &Protected,
) -> io::Result<bool> {
    let file_type = meta.file_type();
    let expected = walk
        .selection
        .map(|s| s.check_windows(walk.rel, path, meta))
        .transpose()?;

    if file_type.is_symlink() {
        super::note_changed();
        return fs::remove_file(path)
            .or_else(|file_err| fs::remove_dir(path).map_err(|_| file_err))
            .map(|()| false);
    }
    if crate::entry::is_unsupported_reparse(meta) {
        let detail = if crate::storage::placeholder_of(meta).is_empty() {
            "unsupported reparse point, refusing to erase it"
        } else {
            crate::platform::windows::PLACEHOLDER_REFUSAL
        };
        return Err(io::Error::new(io::ErrorKind::Unsupported, detail));
    }
    if file_type.is_dir() {
        return erase_dir(path, walk, opts, protected, expected);
    }
    if file_type.is_file() {
        let approved = match expected {
            Some(id) => Some((id, meta.len(), meta.modified()?)),
            None => None,
        };
        return erase_file(path, opts, approved).map(|()| false);
    }
    Err(super::special_file())
}

/// kind of an entry from its metadata, and its size: only regular files have one.
fn meta_kind(meta: &fs::Metadata) -> (Kind, u64) {
    let file_type = meta.file_type();
    if file_type.is_symlink() {
        (Kind::Link, 0)
    } else if crate::entry::is_unsupported_reparse(meta) {
        (Kind::Other, 0)
    } else if file_type.is_dir() {
        (Kind::Dir, 0)
    } else if file_type.is_file() {
        (Kind::File, meta.len())
    } else {
        (Kind::Other, 0)
    }
}

/// writes the entry of an entry that is not walked. it is only inspected for the log.
fn log_skipped_path(log: Option<&Log>, path: &Path, detail: &'static str) {
    let (kind, size) =
        crate::entry::counted_metadata(path).map_or((Kind::Other, 0), |meta| meta_kind(&meta));
    log_object(log, path, kind, size, Done::Skipped, Some(detail));
}

fn erase_dir(
    path: &Path,
    walk: Walk<'_>,
    opts: &Options,
    protected: &Protected,
    expected: Option<FileId>,
) -> io::Result<bool> {
    // the identity of every directory the walk enters, so a protected one is kept however it is reached.
    super::streams::check_base_path(path)?;
    let selected = protected.check_dir(path, opts.allow_protected)?;
    let id = file_id_of(&selected)?;
    if expected.is_some_and(|expected| id != expected) {
        return Err(super::changed(walk.rel));
    }
    if !super::streams::names(&selected)?.is_empty() {
        return Err(io::Error::other(
            "directory has named data streams; refusing to erase it without full stream coverage",
        ));
    }
    let mut keep = ReadOnly::clear_for(path, Some(id))?;
    let result = erase_dir_contents(path, &selected, walk, opts, protected);
    if matches!(result, Ok(false)) {
        keep.done();
    }
    keep.restore_after(result)
}

fn erase_dir_contents(
    path: &Path,
    selected: &File,
    walk: Walk<'_>,
    opts: &Options,
    protected: &Protected,
) -> io::Result<bool> {
    // list first, so the directory is not changed while it is iterated.
    let entries: Vec<fs::DirEntry> = fs::read_dir(path)?.collect::<io::Result<_>>()?;
    check_selected_name(path, selected)?;
    if let Some(selection) = walk.selection {
        selection.check_names(
            walk.rel,
            walk.excludes,
            entries.iter().map(fs::DirEntry::file_name),
        )?;
    }
    // entries on another device (a mount) are skipped.
    let parent_dev = device(&selected.metadata()?);
    let mut failed = 0usize;
    let mut excluded = 0usize;
    let mut kept_inside = false;
    for entry in &entries {
        log_stopped(walk.log)?;
        let entry_path = entry.path();
        let entry_rel = walk.rel.join(entry.file_name());
        // an excluded directory is not entered either.
        if is_excluded(walk.excludes, &entry_rel) {
            excluded += 1;
            log_skipped_path(walk.log, &entry_path, EXCLUDED);
            continue;
        }
        let child = Walk {
            rel: &entry_rel,
            ..walk
        };
        let result = match is_mount_boundary(&entry_path, parent_dev) {
            Ok(true) if walk.selection.is_some_and(|s| s.selected(&entry_rel)) => {
                Err(unseen(walk.log, &entry_path, super::changed(&entry_rel)))
            }
            Ok(true) => {
                log_skipped_path(walk.log, &entry_path, MOUNT_BOUNDARY);
                Err(io::Error::other(
                    "is a mount point or on another filesystem, skipped",
                ))
            }
            Ok(false) => erase_within(&entry_path, child, opts, protected),
            Err(err) => Err(unseen(
                walk.log,
                &entry_path,
                super::selection::lookup_error(walk.selection, &entry_rel, err),
            )),
        };
        match result {
            Ok(inside_kept) => kept_inside |= inside_kept,
            Err(err) => {
                if super::selection_changed(&err) {
                    return Err(super::report::changed_child(&entry_path, err));
                }
                if err.kind() == io::ErrorKind::Interrupted {
                    if !entry_path.is_dir() {
                        super::entry_failed(&entry_path, &err);
                    }
                    return Err(err);
                }
                super::entry_failed(&entry_path, &err);
                failed += 1;
            }
        }
    }
    // a failed tree also names its excluded entries, before the failure line of the caller.
    if excluded > 0 {
        crate::ui::message!(
            warning,
            "kept {}: {} excluded by --exclude",
            crate::ui::shown(path),
            crate::ui::count(excluded as u64, "entry", "entries")
        );
    }
    if failed > 0 {
        return Err(held_failures(failed, path));
    }
    if excluded > 0 || kept_inside {
        return Ok(true);
    }

    if !super::streams::names(selected)?.is_empty() {
        return Err(io::Error::other(
            "directory acquired named data streams; the directory is kept",
        ));
    }
    log_stopped(walk.log)?;
    crate::erase::check_interrupted()?;
    unlink_with_random_name(path, selected)?;
    Ok(false)
}

#[cfg(test)]
#[path = "../win_tests.rs"]
mod tests;
