//! windows erase of one file: the name is changed through the open handle, the contents are
//! overwritten in place, and the file is deleted through the same handle with posix semantics.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use crate::platform::windows::{self, FileId};
use crate::prompt;
use crate::verify::{self, Expected};

use crate::erase::hard_link::check_hard_links;
use crate::erase::interrupt::check_interrupted;
use crate::erase::overwrite::overwrite;
use crate::erase::{Options, changed, context, left_as, streams};

struct Selected {
    id: FileId,
    /// directory timestamps change as their children are removed.
    file: Option<(u64, std::time::SystemTime)>,
}

impl Selected {
    fn check(&self, file: &File) -> io::Result<fs::Metadata> {
        let meta = file.metadata()?;
        let matches = match self.file {
            Some((len, modified)) => {
                meta.is_file() && meta.len() == len && meta.modified()? == modified
            }
            None => meta.is_dir(),
        };
        if !matches || windows::is_reparse_point(file)? || windows::file_id_of(file)? != self.id {
            return Err(changed(Path::new("")));
        }
        Ok(meta)
    }
}

/// the read-only flag cleared before an erase. normal exits report restoration failures through
/// `restore_after`; drop handles early exits.
pub(super) struct ReadOnly {
    cleared: Option<File>,
    expected: Option<Selected>,
}

impl ReadOnly {
    #[cfg(test)]
    pub(super) fn clear(path: &Path) -> io::Result<Self> {
        Self::prepare(path, None)
    }

    pub(super) fn clear_for(path: &Path, id: Option<FileId>) -> io::Result<Self> {
        Self::prepare(path, id.map(|id| Selected { id, file: None }))
    }

    fn for_file(
        path: &Path,
        expected: Option<(FileId, u64, std::time::SystemTime)>,
    ) -> io::Result<Self> {
        Self::prepare(
            path,
            expected.map(|(id, len, modified)| Selected {
                id,
                file: Some((len, modified)),
            }),
        )
    }

    fn prepare(path: &Path, expected: Option<Selected>) -> io::Result<Self> {
        let meta = fs::symlink_metadata(path)?;
        if meta.file_type().is_symlink() {
            return Err(io::Error::other(
                "refusing to change permissions of a symbolic link",
            ));
        }
        if crate::entry::is_unsupported_reparse(&meta) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "unsupported reparse point, refusing to change permissions",
            ));
        }
        if !meta.permissions().readonly() {
            return Ok(Self {
                cleared: None,
                expected,
            });
        }
        let entry = windows::open_entry(path)?;
        let writable_attrs = windows::open_for_attribute_update(path)?;
        if windows::file_id_of(&entry)? != windows::file_id_of(&writable_attrs)?
            || windows::is_reparse_point(&writable_attrs)?
        {
            return Err(io::Error::other("entry changed while it was being erased"));
        }
        if let Some(selected) = &expected {
            selected.check(&writable_attrs)?;
        }
        let cleared = windows::set_readonly(&writable_attrs, false)?;
        Ok(Self {
            cleared: cleared.then_some(writable_attrs),
            expected,
        })
    }

    pub(super) fn check_before_close(&self, path: &Path) -> io::Result<()> {
        if let Some(selected) = &self.expected {
            selected.check(&windows::open_entry(path)?)?;
        }
        Ok(())
    }

    /// the entry was deleted or marked for deletion.
    pub(super) fn done(&mut self) {
        self.cleared = None;
    }

    pub(super) fn restore_after<T>(mut self, result: io::Result<T>) -> io::Result<T> {
        let Some(file) = self.cleared.take() else {
            return result;
        };
        let Err(restore) = windows::set_readonly(&file, true) else {
            return result;
        };
        // the flag stays cleared: the entry is not as it was.
        crate::erase::note_changed();
        let detail = format!("could not restore the read-only flag: {restore}");
        match result {
            Ok(_) => Err(context(restore, detail)),
            Err(err) => {
                let message = format!("{err}; {detail}");
                Err(context(err, message))
            }
        }
    }
}

impl Drop for ReadOnly {
    fn drop(&mut self) {
        if let Some(file) = self.cleared.as_ref()
            && windows::set_readonly(file, true).is_err()
        {
            crate::erase::note_changed();
        }
    }
}

/// overwrites the file's contents, then deletes it. if the delete fails, the contents are already
/// gone and the file remains.
pub(super) fn erase_file(
    path: &Path,
    opts: &Options,
    expected: Option<(FileId, u64, std::time::SystemTime)>,
) -> io::Result<()> {
    streams::check_base_path(path)?;
    crate::progress::file(path);
    let mut keep = ReadOnly::for_file(path, expected)?;
    let result = match open_for_overwrite(path) {
        Ok(file) => erase_open(path, file, opts, &mut keep),
        Err(err) if is_locked(&err) => super::locked::erase_locked(path, opts, err, &mut keep),
        Err(err) => Err(err),
    };
    keep.restore_after(result)
}

/// the new name of a renamed file, and the name to give back.
struct Hidden {
    original: PathBuf,
    hidden: PathBuf,
}

/// renames the open file to a random hidden name in its directory, so the original name does not
/// stay while the contents are overwritten. `None` when that fails: the erase then goes on under
/// the original name, as best effort.
fn hide(file: &File) -> Option<Hidden> {
    // the directory and the name come from the open handle, not from the path, so a link swapped in
    // for the name or a directory meanwhile cannot change where the name is restored.
    let original = windows::final_path_of(file).ok()?;
    let dir = original.parent()?.to_path_buf();
    let hidden = dir.join(format!(".{:016x}", rand::random::<u64>()));
    windows::rename_by_handle(file, &hidden).ok()?;
    Some(Hidden { original, hidden })
}

/// gives a kept file its name back through the handle. the error says where the entry is left when
/// that fails.
fn keep_under_name(hidden: Option<&Hidden>, file: &File, err: io::Error) -> io::Error {
    let Some(hidden) = hidden else {
        return err;
    };
    match windows::rename_by_handle(file, &hidden.original) {
        Ok(()) => err,
        Err(_) => left_as(err, &hidden.hidden),
    }
}

/// deletes through the erase handle: posix semantics first, then the classic delete-on-close for
/// filesystems that have no posix delete. true when the name is gone or goes when the handle closes.
fn delete_through_handle(file: &File) -> bool {
    delete_through_with(file, windows::posix_delete, windows::delete_on_close)
}

fn delete_through_with(
    file: &File,
    posix: impl FnOnce(&File) -> io::Result<()>,
    classic: impl FnOnce(&File) -> io::Result<()>,
) -> bool {
    posix(file).is_ok() || classic(file).is_ok()
}

/// erases an open file: renames it, overwrites it and its named streams, then deletes it through the
/// handle. the path-based delete runs only when that fails.
pub(super) fn erase_open(
    path: &Path,
    mut file: File,
    opts: &Options,
    keep: &mut ReadOnly,
) -> io::Result<()> {
    if let Some(selected) = &keep.expected {
        selected.check(&file)?;
    }
    let linked = windows::link_count_of(&file)? > 1;
    check_hard_links(path, linked, opts)?;
    let (names, mut streams) = streams::open_named(path, &file)?;
    // what the path-based delete must find at the name before it removes anything.
    let id = windows::file_id_of(&file)?;
    if let Some(entry) = keep.cleared.as_ref()
        && windows::file_id_of(entry)? != id
    {
        return Err(io::Error::other("entry changed while it was being erased"));
    }
    // a holder may have saved a new version while closing, even at the same length.
    let len = match &keep.expected {
        Some(selected) => selected.check(&file)?.len(),
        None => file.metadata()?.len(),
    };
    // the rename, the overwrite and the delete below all change the file.
    crate::erase::note_changed();
    let hidden = hide(&file);
    if let Err(err) =
        overwrite_all(&mut file, len, &names, &mut streams, opts).and_then(|()| check_interrupted())
    {
        return Err(keep_under_name(hidden.as_ref(), &file, err));
    }
    // the stream handles are not needed any more; the delete should not depend on them.
    drop(streams);
    // still under the hidden name. release both internal handles for classic delete-on-close.
    if delete_through_handle(&file) {
        drop(file);
        // the attribute belongs to the file, so a surviving hard link still needs it restored.
        if !linked {
            keep.done();
        }
        return Ok(());
    }

    // the handle could not delete: give the name back and use the path-based fallbacks.
    let (name, stuck_hidden) = match &hidden {
        Some(hidden) if windows::rename_by_handle(&file, &hidden.original).is_ok() => {
            (hidden.original.clone(), None)
        }
        Some(hidden) => (hidden.hidden.clone(), Some(hidden.hidden.as_path())),
        None => (path.to_path_buf(), None),
    };
    // a rename can change the file index on fat; read it again from the same handle.
    let id = windows::file_id_of(&file).map_err(|err| match stuck_hidden {
        Some(hidden) => left_as(err, hidden),
        None => err,
    })?;
    drop(file);
    remove_entry(&name, id, opts).map_err(|err| match stuck_hidden {
        Some(hidden) => left_as(err, hidden),
        None => err,
    })?;
    if !linked {
        keep.done();
    }
    Ok(())
}

/// overwrites the named streams and then the main stream.
fn overwrite_all(
    file: &mut File,
    len: u64,
    names: &[OsString],
    streams: &mut [File],
    opts: &Options,
) -> io::Result<()> {
    let sizes = names
        .iter()
        .zip(streams.iter())
        .map(|(name, stream)| {
            stream
                .metadata()
                .map(|meta| meta.len())
                .map_err(|err| streams::named_error(name, err))
        })
        .collect::<io::Result<Vec<_>>>()?;
    for ((name, stream), &size) in names.iter().zip(streams.iter_mut()).zip(&sizes) {
        overwrite_in_place(stream, size, opts)
            .and_then(|()| unchanged_len(stream, size))
            .map_err(|err| streams::named_error(name, err))?;
    }
    overwrite_in_place(file, len, opts)?;
    unchanged_len(file, len)?;
    if streams::names(file)? != names {
        return Err(io::Error::other(
            "data streams changed during overwrite; the file is kept",
        ));
    }
    for ((name, stream), size) in names.iter().zip(streams.iter()).zip(sizes) {
        unchanged_len(stream, size).map_err(|err| streams::named_error(name, err))?;
    }
    Ok(())
}

/// another writer may have appended meanwhile: its tail was never overwritten, so the file stays.
fn unchanged_len(file: &File, len: u64) -> io::Result<()> {
    if file.metadata()?.len() != len {
        return Err(io::Error::other(
            "the file changed size during the overwrite, the file is kept",
        ));
    }
    Ok(())
}

/// overwrites a file in place; an interrupted overwrite leaves the contents partly written.
fn overwrite_in_place(file: &mut File, len: u64, opts: &Options) -> io::Result<()> {
    let whole = 0..len;
    let expected = opts.read_back.then(Expected::random);
    overwrite(file, std::slice::from_ref(&whole), opts, expected.as_ref()).map_err(|err| {
        let message = format!("{err}; the contents may be partly overwritten, the file is kept");
        context(err, message)
    })?;
    match &expected {
        Some(expected) => verify::check(file, expected, len).map_err(|err| {
            let message = format!("{err}, the file is kept");
            context(err, message)
        }),
        None => Ok(()),
    }
}

pub(super) fn open_for_overwrite(path: &Path) -> io::Result<File> {
    windows::open_for_erase(path)
}

/// access denied (5) alone does not establish a sharing or lock violation.
pub(super) fn is_locked(err: &io::Error) -> bool {
    matches!(err.raw_os_error(), Some(32 | 33))
}

/// deletes the entry by path, when the open handle could not: posix delete first (removes the name
/// when the handle closes, even while other handles are open), then rename and delete, then deletion
/// at the next reboot (asked first; never with `-f`). the entry at the path, not a link's target, must
/// be the erased file, `expected`. the path-based unlink and reboot request still depend on the name
/// remaining stable after the last check.
fn remove_entry(path: &Path, expected: FileId, opts: &Options) -> io::Result<()> {
    let opened = windows::open_entry(path).and_then(|file| {
        let id = windows::file_id_of(&file)?;
        Ok((file, id))
    });
    let selected = match opened {
        Ok((file, id)) if id == expected => file,
        Ok(_) => return Err(not_the_erased_file()),
        Err(err) => {
            let message = format!(
                "{err}; could not check that the entry at this name is the erased file, it is kept"
            );
            return Err(context(err, message));
        }
    };
    if let Ok(handle) = windows::open_for_delete(path) {
        if windows::file_id_of(&handle).ok() != Some(expected) {
            return Err(not_the_erased_file());
        }
        if delete_through_handle(&handle) {
            return Ok(());
        }
    }
    let delete_err = match unlink_with_random_name(path, &selected) {
        Ok(()) => return Ok(()),
        Err(err) if err.kind() == io::ErrorKind::Interrupted => return Err(err),
        Err(err) => err,
    };
    let expected = match check_selected_name(path, &selected) {
        Ok(id) => id,
        Err(err) if err.kind() == io::ErrorKind::Interrupted => return Err(err),
        Err(_) => return Err(delete_err),
    };
    drop(selected);

    if !prompt::confirmed_action(
        || {
            if opts.force {
                Ok(false)
            } else {
                prompt::ask_interruptible(&format!(
                    "{}: file is still in use and cannot be deleted now (contents are already erased). schedule deletion at next reboot?",
                    crate::ui::shown(path)
                ))
            }
        },
        check_interrupted,
        || windows::delete_on_reboot(path, expected),
    )? {
        // with -f nothing is asked and the run goes on; a declined question stops it like an
        // interrupt, so nothing after this file is touched.
        let message = format!(
            "contents are erased, the file remains ({delete_err}) and is not scheduled for deletion at reboot"
        );
        return Err(if opts.force {
            context(delete_err, message)
        } else {
            io::Error::new(io::ErrorKind::Interrupted, message)
        });
    }
    super::super::report::count_name_at_reboot();
    Ok(())
}

/// another file took the name: it is not touched, and it keeps its own read-only flag.
fn not_the_erased_file() -> io::Error {
    io::Error::other("the entry at this name is not the file that was erased, it is kept")
}

pub(super) fn check_selected_name(path: &Path, selected: &File) -> io::Result<FileId> {
    // the index reported by some filesystems changes when the name changes.
    let id = windows::file_id_of(selected)?;
    if windows::file_id(path, false)? != id {
        return Err(io::Error::other("entry changed while it was being erased"));
    }
    check_interrupted()?;
    Ok(id)
}

/// renames the entry to a random hidden name, checking the name against the opened entry
/// before and after the rename. the final path check and removal are separate operations.
pub(super) fn unlink_with_random_name(path: &Path, selected: &File) -> io::Result<()> {
    let is_dir = selected.metadata()?.is_dir();
    let dir = path.parent().unwrap_or(Path::new(""));
    let hidden = loop {
        let candidate = dir.join(format!(".{:016x}", rand::random::<u64>()));
        if !candidate.exists() {
            break candidate;
        }
    };

    check_selected_name(path, selected)?;
    crate::erase::note_changed();
    windows::rename_no_replace(path, &hidden)?;
    let removed = check_selected_name(&hidden, selected).and_then(|_| {
        if is_dir {
            fs::remove_dir(&hidden)
        } else {
            fs::remove_file(&hidden)
        }
    });
    match removed {
        Ok(()) => Ok(()),
        Err(remove_err) => {
            // put the name back, never over an entry that took it meanwhile; if that fails, report
            // where the entry is.
            match windows::rename_no_replace(&hidden, path) {
                Ok(()) => Err(remove_err),
                Err(_) => Err(left_as(remove_err, &hidden)),
            }
        }
    }
}

#[cfg(test)]
#[path = "file_tests.rs"]
mod tests;
