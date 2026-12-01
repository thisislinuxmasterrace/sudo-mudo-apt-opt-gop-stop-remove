//! unix erase: walks a tree through open directory descriptors and erases each entry.
//! entries are stat'ed, opened and renamed relative to a descriptor, never by a full path. files and
//! directories are opened with an identity check, and every entry is renamed to a hidden name and
//! checked again before it is deleted. `real` (the path of the opened parent plus names) is used only
//! for mount lookups.

use std::ffi::{CStr, CString, OsStr};
use std::fs::{self, File};
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use nix::dir::Dir;
use nix::fcntl::{AtFlags, OFlag};
use nix::sys::stat::{FileStat, Mode, SFlag, fstat, fstatat};

use crate::log::{Kind, Log, Outcome};
use crate::verify::{self, Expected};

use super::at::{
    file_kind, hide_entry, is_directory_at, keep_partly_overwritten, remove_checked, remove_hidden,
    with_owner_access,
};
use super::hard_link::{HardLinkRule, check_hard_links, hard_link_rule, running_as_root};
use super::interrupt::check_interrupted;
use super::mount::{MountTable, is_boundary};
use super::overwrite::overwrite;
use super::report::{log_done, log_object, log_stopped, unseen};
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
    erase_selected(path, &selected, opts, excludes, log)
}

pub fn erase_selected(
    path: &Path,
    selected: &Selected,
    opts: &Options,
    excludes: &[String],
    log: Option<&Log>,
) -> io::Result<bool> {
    let Selected { dir, entry, st, .. } = selected;
    let current_real = selected
        .current_real()
        .map_err(|err| unseen(log, path, err))?;
    let real = &current_real;
    let now = fstatat(dir, entry.as_c_str(), AtFlags::AT_SYMLINK_NOFOLLOW)
        .map_err(|err| unseen(log, path, io::Error::from(err)))?;
    if now.st_dev != st.st_dev || now.st_ino != st.st_ino || file_kind(&now) != file_kind(st) {
        return Err(unseen(
            log,
            path,
            io::Error::other("selected entry changed after validation"),
        ));
    }
    let st = &now;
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
        log_object(
            log,
            path,
            kind,
            size,
            Outcome::Refused,
            &err.to_string(),
            &assess_selected(log, real, st),
        );
        return Err(err);
    }
    let tree_links =
        if running_as_root() && !opts.allow_protected && file_kind(st) == SFlag::S_IFDIR {
            super::tree_links::TreeLinks::collect(dir, entry, st, path, real, excludes, &mounts)
                .map_err(|err| inventory_stopped(log, path, real, st, err))?
        } else {
            super::tree_links::TreeLinks::default()
        };
    let walk = Walk {
        rel: Path::new(""),
        excludes,
        log,
        mounts: &mounts,
        tree_links: &tree_links,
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
    let assessment = assess_selected(walk.log, real, st);
    let rule = hard_link_rule(running_as_root(), st.st_nlink > 1, opts.allow_protected);
    let refused = kind == Kind::Other
        || (kind == Kind::File
            && rule == HardLinkRule::Refuse
            && !walk.tree_links.contains_all(st));
    let unlink_only =
        kind == Kind::File && rule == HardLinkRule::Refuse && walk.tree_links.contains_all(st);
    let warning = if kind == Kind::File && rule == HardLinkRule::EraseWithWarning {
        "hard-linked file under root, erased because --i-know-what-i-am-doing was given"
    } else {
        ""
    };
    // checked before each object, so nothing new is started after a signal.
    let handled =
        check_interrupted().and_then(|()| erase_entry(parent, name, st, shown, real, walk, opts));
    if matches!(handled, Ok(Handled::NameOnly)) {
        if let Some(log) = walk.log {
            log.record_name_only(shown, size, warning, &assessment);
        }
        return Ok(false);
    }
    let result = handled.map(|handled| handled == Handled::Kept);
    if result.as_ref().is_ok_and(|kept| !kept) && unlink_only {
        if let Some(log) = walk.log {
            log.record_unlinked(shown, size, &assessment);
        }
        return result;
    }
    log_done(
        walk.log,
        shown,
        kind,
        size,
        &result,
        refused,
        warning,
        &assessment,
    );
    result
}

/// writes the line of a selected directory whose hard-link inventory stopped. the directory was
/// already inspected, so the line keeps its kind; an interrupt is recorded like any other interrupt.
fn inventory_stopped(
    log: Option<&Log>,
    shown: &Path,
    real: &Path,
    st: &FileStat,
    err: io::Error,
) -> io::Error {
    let (kind, size) = stat_kind(st);
    let result: io::Result<bool> = Err(err);
    log_done(
        log,
        shown,
        kind,
        size,
        &result,
        false,
        "",
        &assess_selected(log, real, st),
    );
    let Err(err) = result else {
        unreachable!("the result is the inventory error")
    };
    err
}

/// what happened to an entry the erase handled without an error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Handled {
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

/// the assessment only feeds the `--log` line, and costs many lookups per entry, so it is skipped
/// when no log is open.
#[allow(clippy::unnecessary_cast)]
fn assess_selected(log: Option<&Log>, path: &Path, st: &FileStat) -> crate::assessment::Assessment {
    if log.is_none() {
        return crate::assessment::Assessment::unknown();
    }
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.dev() == st.st_dev as u64 && meta.ino() == st.st_ino as u64 => {
            crate::assessment::Assessment::for_path(path, &meta)
        }
        _ => crate::assessment::Assessment::unknown(),
    }
}

/// writes a skipped line for an entry that is not erased. the entry is only stat'ed for the log.
fn log_skipped_at(
    log: Option<&Log>,
    dir: &File,
    name: &CStr,
    shown: &Path,
    real: &Path,
    detail: &str,
) {
    let stat = fstatat(dir, name, AtFlags::AT_SYMLINK_NOFOLLOW).ok();
    let (kind, size) = stat.as_ref().map_or((Kind::Other, 0), stat_kind);
    let assessment = stat
        .as_ref()
        .map_or_else(crate::assessment::Assessment::unknown, |st| {
            assess_selected(log, real, st)
        });
    log_object(
        log,
        shown,
        kind,
        size,
        Outcome::Skipped,
        detail,
        &assessment,
    );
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
    if walk.rel.as_os_str().is_empty() {
        // the command-line target: the full check, ancestors included.
        crate::safety::unix::check_entry(parent, st, opts.allow_protected)?;
    } else {
        // inside the walk the identity is enough; see `check_walk_entry`.
        crate::safety::unix::check_walk_entry(st, opts.allow_protected)?;
    }
    if kind == SFlag::S_IFLNK {
        remove_checked(parent, name, st, shown).map(|()| Handled::Erased)
    } else if kind == SFlag::S_IFDIR {
        erase_dir_at(parent, name, st, shown, real, walk, opts).map(Handled::kept)
    } else if kind == SFlag::S_IFREG {
        if running_as_root()
            && !opts.allow_protected
            && st.st_nlink > 1
            && walk.tree_links.contains_all(st)
        {
            // remove redundant names without writing shared data; overwrite only the last name.
            remove_checked(parent, name, st, shown)?;
            walk.tree_links.removed(st);
            return Ok(Handled::Erased);
        }
        erase_file_at(parent, name, st, shown, opts)
    } else {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "not a regular file, directory or symbolic link",
        ))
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
    if opts.verbose {
        crate::ui::message!(plain, "  removing directory {}", crate::ui::shown(shown));
    }
    check_interrupted()?;
    remove_checked(parent, name, st, shown).map(|()| false)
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
    let mut failed = 0usize;
    let mut excluded = 0usize;
    let mut kept_inside = false;
    for name in &names {
        let entry = OsStr::from_bytes(name.to_bytes());
        let entry_shown = shown.join(entry);
        let entry_real = real.join(entry);
        let entry_rel = walk.rel.join(entry);
        // an excluded directory is not entered either.
        if is_excluded(walk.excludes, &entry_rel) {
            excluded += 1;
            log_skipped_at(
                walk.log,
                dir,
                name,
                &entry_shown,
                &entry_real,
                "excluded by --exclude",
            );
            continue;
        }
        let child = Walk {
            rel: &entry_rel,
            excludes: walk.excludes,
            log: walk.log,
            mounts: walk.mounts,
            tree_links: walk.tree_links,
        };
        let result = match fstatat(dir, name.as_c_str(), AtFlags::AT_SYMLINK_NOFOLLOW) {
            Ok(st) => match is_boundary(&st, dir_st, &entry_real, walk.mounts) {
                Ok(true) => {
                    let (kind, size) = stat_kind(&st);
                    log_object(
                        walk.log,
                        &entry_shown,
                        kind,
                        size,
                        Outcome::Skipped,
                        "mount point or other filesystem, skipped",
                        &assess_selected(walk.log, &entry_real, &st),
                    );
                    Err(io::Error::other(
                        "is a mount point or on another filesystem, skipped",
                    ))
                }
                Ok(false) => erase_object(dir, name, &st, &entry_shown, &entry_real, child, opts),
                Err(err) => Err(unseen(walk.log, &entry_shown, err)),
            },
            Err(err) => Err(unseen(walk.log, &entry_shown, io::Error::from(err))),
        };
        match result {
            Ok(inside_kept) => kept_inside |= inside_kept,
            Err(err) => {
                // an interrupt ends the walk. only the innermost entry is reported; directories above
                // it just pass the error up.
                if err.kind() == io::ErrorKind::Interrupted {
                    if !is_directory_at(dir, name) {
                        crate::ui::failure!(
                            "{}: {err}",
                            crate::ui::shown(&entry_shown),
                            err = crate::ui::error_reason(&err)
                        );
                    }
                    return Err(err);
                }
                crate::ui::failure!(
                    "{}: {err}",
                    crate::ui::shown(&entry_shown),
                    err = crate::ui::error_reason(&err)
                );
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
        return Err(io::Error::other(format!(
            "{} could not be erased, {} was kept",
            crate::ui::count(failed as u64, "entry", "entries"),
            crate::ui::shown(shown)
        )));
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

/// overwrites the file's contents, then deletes it. the name is moved away first, so a file that
/// cannot be deleted is refused before anything is overwritten. a file with no local data (a macos
/// dataless file) has nothing to overwrite: only its name is removed, and nothing is downloaded.
fn erase_file_at(
    parent: &File,
    name: &CStr,
    st: &FileStat,
    shown: &Path,
    opts: &Options,
) -> io::Result<Handled> {
    check_hard_links(shown, st.st_nlink > 1, opts)?;
    // --verify reads the file back, so it needs the read bit too.
    let owner_bits = if opts.verify {
        Mode::S_IRUSR | Mode::S_IWUSR
    } else {
        Mode::S_IWUSR
    };
    let hidden = hide_entry(parent, name, st, shown)?;
    let access = if opts.verify {
        OFlag::O_RDWR
    } else {
        OFlag::O_WRONLY
    };
    let mut opened = false;
    // nonblock: a fifo swapped in must not block the open. noctty: a tty swapped in must not become
    // the controlling terminal.
    let handled = without_materializing(parent, &hidden, st, || {
        with_owner_access(
            parent,
            &hidden,
            st,
            access | OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK | OFlag::O_NOCTTY | OFlag::O_CLOEXEC,
            owner_bits,
            |file| {
                opened = true;
                overwrite_hidden(file, &hidden, opts)
            },
        )
    });
    let handled = match handled {
        // with materialization off, the open of a dataless file fails instead of downloading it. the
        // error alone proves nothing: the entry must also still report the dataless flag.
        Err(err)
            if !opened
                && err.raw_os_error() == Some(libc::EDEADLK)
                && is_dataless_at(parent, &hidden, st) =>
        {
            Ok(Handled::NameOnly)
        }
        handled => handled,
    }
    .map_err(|err| keep_partly_overwritten(parent, name, &hidden, shown, err))?;
    remove_hidden(parent, name, &hidden, st, shown)?;
    if handled == Handled::NameOnly {
        super::note_placeholder();
    }
    Ok(handled)
}

/// runs `action` with this thread's materialization of dataless files turned off. if that cannot be
/// done, a dataless file is kept with an error instead of being downloaded and overwritten after the
/// preview said only its name goes; any other file has its data locally and runs as before.
fn without_materializing<T>(
    parent: &File,
    hidden: &CStr,
    st: &FileStat,
    action: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    let mut action = Some(action);
    if let Some(ran) = materialization_off(|| action.take().map(|action| action())) {
        return ran.expect("the action runs once the policy is set");
    }
    if is_dataless_at(parent, hidden, st) {
        return Err(io::Error::other(
            "cloud placeholder with no local data, and its download could not be turned off",
        ));
    }
    (action.take().expect("not run when the policy was not set"))()
}

/// runs `f` with materialization off. `None` when the policy could not be set; `f` has not run then.
#[cfg(target_os = "macos")]
fn materialization_off<T>(f: impl FnOnce() -> T) -> Option<T> {
    #[cfg(test)]
    if crate::fault::take("setiopolicy_np").is_some() {
        return None;
    }
    crate::storage::facts::without_materializing(f).ok()
}

/// other systems have no dataless files, so there is nothing to turn off.
#[cfg(not(target_os = "macos"))]
fn materialization_off<T>(f: impl FnOnce() -> T) -> Option<T> {
    #[cfg(test)]
    if crate::fault::take("setiopolicy_np").is_some() {
        return None;
    }
    Some(f())
}

#[cfg(test)]
thread_local! {
    /// only the kernel sets the dataless flag, so tests make every renamed entry report it.
    pub(super) static FLAGGED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// whether the renamed entry is still the walked one and reports the macos dataless flag, read again
/// by name.
fn is_dataless_at(parent: &File, hidden: &CStr, st: &FileStat) -> bool {
    #[cfg(test)]
    if FLAGGED.get() {
        return true;
    }
    dataless_flag_at(parent, hidden, st)
}

#[cfg(target_os = "macos")]
fn dataless_flag_at(parent: &File, hidden: &CStr, st: &FileStat) -> bool {
    matches!(
        fstatat(parent, hidden, AtFlags::AT_SYMLINK_NOFOLLOW),
        Ok(now) if now.st_dev == st.st_dev
            && now.st_ino == st.st_ino
            && crate::storage::facts::is_dataless(now.st_flags)
    )
}

#[cfg(not(target_os = "macos"))]
fn dataless_flag_at(_parent: &File, _hidden: &CStr, _st: &FileStat) -> bool {
    false
}

/// whether the open file reports no local data: the macos dataless flag, read from the descriptor.
/// a file that is local when it is opened stays local while it is written, so the check cannot
/// make the log claim an overwrite that did not happen.
fn reports_no_local_data(file: &File) -> io::Result<bool> {
    #[cfg(test)]
    if crate::fault::take("dataless").is_some() {
        return Ok(true);
    }
    #[cfg(target_os = "macos")]
    let dataless = crate::storage::facts::is_dataless(fstat(file)?.st_flags);
    #[cfg(not(target_os = "macos"))]
    let dataless = {
        let _ = file;
        false
    };
    Ok(dataless)
}

/// overwrites the contents of the renamed entry through its checked descriptor. a file with no local
/// data is left unwritten.
fn overwrite_hidden(file: &mut File, _hidden: &CStr, opts: &Options) -> io::Result<Handled> {
    if !opts.allow_protected {
        check_hard_links(Path::new("opened file"), fstat(&*file)?.st_nlink > 1, opts)?;
    }
    if reports_no_local_data(file)? {
        return Ok(Handled::NameOnly);
    }
    // length from the open handle, not from a second lookup.
    let len = file.metadata()?.len();
    let ranges = super::sparse::data_ranges(file, len)?;
    let expected = opts.verify.then(|| Expected::new(opts.zero));
    overwrite(file, &ranges, opts, expected.as_ref()).map_err(|err| {
        io::Error::new(
            err.kind(),
            format!("{err}; the contents may be partly overwritten"),
        )
    })?;
    if let Some(expected) = &expected {
        #[cfg(test)]
        super::at::seam::fire(super::at::seam::Stage::BeforeVerify, _hidden);
        verify::check_ranges(file, expected, len, &ranges)?;
    }
    #[cfg(test)]
    super::at::seam::fire(super::at::seam::Stage::Written, _hidden);
    // another writer may have appended meanwhile: its tail was never overwritten, so the file stays.
    if file.metadata()?.len() != len {
        return Err(io::Error::other(
            "the file changed size during the overwrite",
        ));
    }
    Ok(Handled::Erased)
}
