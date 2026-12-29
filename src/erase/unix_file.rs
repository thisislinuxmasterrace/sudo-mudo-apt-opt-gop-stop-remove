//! the unix erase of one regular file in the walk: the name is hidden first, the contents are
//! overwritten through the checked descriptor and read back with `--read-back`, then the hidden name
//! is deleted. a macos dataless file loses only its name, and nothing is downloaded.

use std::ffi::{CStr, OsStr};
use std::fs::File;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

#[cfg(target_os = "macos")]
use nix::fcntl::AtFlags;
use nix::fcntl::OFlag;
#[cfg(target_os = "macos")]
use nix::sys::stat::fstatat;
use nix::sys::stat::{FileStat, Mode, fstat};

use crate::verify::{self, Expected};

use super::Options;
use super::at::with_owner_access;
use super::hard_link::check_hard_links;
use super::hidden::{hide_entry, keep_partly_overwritten, remove_hidden};
use super::overwrite::overwrite;
use super::report::log_stopped;
use super::unix::Handled;
use crate::log::Log;

/// overwrites the file's contents, then deletes it. the name is moved away first, so a file that
/// cannot be deleted is refused before anything is overwritten. a file with no local data (a macos
/// dataless file) has nothing to overwrite: only its name is removed, and nothing is downloaded.
pub(super) fn erase_file_at(
    parent: &File,
    name: &CStr,
    st: &FileStat,
    shown: &Path,
    real: &Path,
    opts: &Options,
    log: Option<&Log>,
) -> io::Result<Handled> {
    check_hard_links(shown, st.st_nlink > 1, opts)?;
    crate::progress::file(shown);
    // --read-back reads the file back, so it needs the read bit too.
    let owner_bits = if opts.read_back {
        Mode::S_IRUSR | Mode::S_IWUSR
    } else {
        Mode::S_IWUSR
    };
    let hidden = hide_entry(parent, name, st, real)?;
    // a second signal or a kill from here on leaves the file under this name, so the quit line and
    // the log name it, the line until the file has its name back or is gone.
    // an earlier target may have removed a symlink in the original spelling of the parent.
    let hidden_path = real.with_file_name(OsStr::from_bytes(hidden.to_bytes()));
    let _named = crate::progress::hidden_name(&crate::ui::shown(&hidden_path));
    if let Some(log) = log {
        log.started(shown, &hidden_path);
    }
    // nothing is overwritten without its record: a log that failed gets the file its name back.
    if let Err(err) = log_stopped(log) {
        return Err(keep_partly_overwritten(parent, name, &hidden, real, err));
    }
    let access = if opts.read_back {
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
                overwrite_hidden(file, &hidden, opts, st, shown)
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
    .map_err(|err| keep_partly_overwritten(parent, name, &hidden, real, err))?;
    remove_hidden(parent, name, &hidden, st, real)?;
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
    // `action` runs at most once: inside the policy when it was set, below otherwise.
    let not_run = || io::Error::other("the erase step of this file did not run");
    let mut action = Some(action);
    if let Some(ran) = materialization_off(|| action.take().map(|action| action())) {
        return ran.unwrap_or_else(|| Err(not_run()));
    }
    if is_dataless_at(parent, hidden, st) {
        return Err(io::Error::other(
            "cloud placeholder with no local data, and its download could not be turned off",
        ));
    }
    action
        .take()
        .map_or_else(|| Err(not_run()), |action| action())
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
fn overwrite_hidden(
    file: &mut File,
    _hidden: &CStr,
    opts: &Options,
    selected: &FileStat,
    shown: &Path,
) -> io::Result<Handled> {
    let current = fstat(&*file)?;
    if current.st_size != selected.st_size {
        return Err(super::changed(shown));
    }
    if !opts.allow_protected {
        check_hard_links(Path::new("opened file"), current.st_nlink > 1, opts)?;
    }
    if reports_no_local_data(file)? {
        return Ok(Handled::NameOnly);
    }
    // length from the open handle, not from a second lookup.
    let len = u64::try_from(current.st_size).map_err(|_| super::changed(shown))?;
    let ranges = super::sparse::data_ranges(file, len)?;
    let expected = opts.read_back.then(Expected::random);
    overwrite(file, &ranges, opts, expected.as_ref()).map_err(|err| {
        let message = format!("{err}; the contents may be partly overwritten");
        super::context(err, message)
    })?;
    // the bar counts a file by its length, holes included, as the card does.
    let written: u64 = ranges.iter().map(|range| range.end - range.start).sum();
    crate::progress::add(len.saturating_sub(written));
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
