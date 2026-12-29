//! erases files, directories and symbolic links: the contents are overwritten, the entry is renamed to
//! a random hidden name and deleted. unix walks a tree through open directory descriptors (`unix`),
//! windows works by path (`win`).

#[cfg(unix)]
mod at;
#[cfg(all(test, unix))]
mod document_tests;
mod errors;
#[cfg(all(test, unix))]
mod failure_tests;
mod hard_link;
#[cfg(unix)]
mod hidden;
mod interrupt;
#[cfg(all(test, target_os = "linux"))]
#[path = "../../tests/interrupts/seams.rs"]
mod interrupt_seam_tests;
mod mount;
#[cfg(all(test, target_os = "linux"))]
mod overlay_tests;
mod overwrite;
mod pattern;
#[cfg(all(test, unix))]
mod placeholder_tests;
mod report;
#[cfg(unix)]
mod selected;
mod selection;
#[cfg(unix)]
mod sparse;
#[cfg(windows)]
mod streams;
#[cfg(all(test, unix))]
mod swap_tests;
#[cfg(test)]
mod tests;
#[cfg(unix)]
mod tree_links;
#[cfg(unix)]
mod unix;
#[cfg(unix)]
mod unix_file;
mod walk;
#[cfg(windows)]
mod win;

#[cfg(target_os = "linux")]
pub(crate) use at::mount_id;
#[cfg(any(windows, test))]
pub(crate) use errors::stream_error;
pub(crate) use errors::{cause, context, left_as, read_back_failed, recovery};
pub(crate) use hard_link::{running_as_root, validate_hard_link};
pub use interrupt::InterruptGuard;
#[cfg(unix)]
pub(crate) use interrupt::ignores;
#[cfg(windows)]
pub(crate) use interrupt::raise_interrupt;
pub(crate) use interrupt::{check_interrupted, interrupted};
#[cfg(unix)]
pub(crate) use mount::is_mount_boundary_in;
#[cfg(target_os = "linux")]
pub(crate) use mount::unescape_mountinfo;
pub(crate) use mount::{MountScan, MountTable, device, is_mount_boundary_under, link_count};
pub(crate) use pattern::{PASS_LINE, fill};
pub(crate) use report::{Tally, is_held_failures, take_tally};
#[cfg(unix)]
pub use selected::Selected;
pub(crate) use selection::{Selection, changed};
#[cfg(all(unix, test))]
pub use unix::erase_path;
#[cfg(unix)]
pub use unix::erase_selected;
#[cfg(unix)]
pub(crate) use walk::Removals;
pub(crate) use walk::is_excluded;
pub(crate) use walk::{MAX_DEPTH, check_depth};
#[cfg(all(windows, test))]
pub use win::erase_path;
#[cfg(windows)]
pub(crate) use win::erase_planned;

pub(crate) fn selection_changed(err: &std::io::Error) -> bool {
    use crate::document::Code;
    Code::of_io(err, Code::Io) == Code::SelectionChanged || report::holds_changed(err)
}

/// the refusal of a fifo, socket or device node inside a tree: it is kept, and so is its directory.
fn special_file() -> std::io::Error {
    crate::document::Refusal::new(
        crate::document::Code::SpecialFile,
        "not a regular file, directory or symbolic link",
    )
    .into_io_kind(std::io::ErrorKind::Unsupported)
}

/// prints the error of one entry inside a tree and records it for the json document. an interrupt
/// is recorded only: the run's `interrupted:` summary tells it once.
fn entry_failed(path: &std::path::Path, err: &std::io::Error) {
    let reason = crate::ui::error_reason(err);
    let text = format!("{}: {reason}", crate::ui::shown(path));
    let code = crate::document::Code::of_io(err, crate::document::Code::Io);
    crate::document::error(code, Some(path), text);
    note_error(err);
    ENTRY_ERRORS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if err.kind() != std::io::ErrorKind::Interrupted {
        crate::ui::print_error(&crate::ui::error::Error::new(
            crate::EXIT_INCOMPLETE,
            crate::ui::error::Message::path(path).and_text(format!(": {reason}")),
        ));
    }
}

/// errors of entries inside trees so far: a target whose entries named their own errors needs no
/// error line of its own.
static ENTRY_ERRORS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub(crate) fn entry_errors() -> usize {
    ENTRY_ERRORS.load(std::sync::atomic::Ordering::Relaxed)
}

/// set once the disk itself reported an error, so the summary can say to check its health.
static DISK_ERROR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// records what the summary needs to know about a failed entry or target.
pub(crate) fn note_error(err: &std::io::Error) {
    let (err, _, _) = cause(err);
    #[cfg(unix)]
    let disk = err.raw_os_error() == Some(libc::EIO);
    // error_crc and error_io_device.
    #[cfg(windows)]
    let disk = matches!(err.raw_os_error(), Some(23 | 1117));
    if disk {
        DISK_ERROR.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// true when an entry failed with an i/o error of the disk itself.
pub(crate) fn disk_error_seen() -> bool {
    DISK_ERROR.load(std::sync::atomic::Ordering::Relaxed)
}

thread_local! {
    static PLACEHOLDERS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// counts a flagged file the erase handled: removed by name only (macos) or overwritten (windows).
/// every run now counts them before the erase for its card, so only the tests read this count,
/// to see which branch the erase took.
pub(crate) fn note_placeholder() {
    PLACEHOLDERS.set(PLACEHOLDERS.get() + 1);
}

/// the flagged files handled on this thread since the last call.
#[cfg(test)]
pub(crate) fn take_placeholders() -> u64 {
    PLACEHOLDERS.replace(0)
}

thread_local! {
    static CHANGED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// notes that the erase may have changed an entry: a rename, a removal, or a permission change it
/// could not undo. an entry is always renamed before it is opened for writing. each call comes before
/// the change it announces, so a change is never missed.
pub(crate) fn note_changed() {
    CHANGED.set(true);
    CHANGED_ANY.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// set by the first change of the process, for the progress thread, which cannot read the
/// erase thread's own flag.
static CHANGED_ANY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// true once the erase has changed anything: a signal after that stops a run with partial
/// results, before it the run ends with nothing erased.
pub(crate) fn changed_any() -> bool {
    CHANGED_ANY.load(std::sync::atomic::Ordering::Relaxed)
}

/// false only when the erase on this thread is known to have changed nothing since the last call, so
/// an interrupt or a declined windows question there left everything as it was.
pub(crate) fn take_changed() -> bool {
    CHANGED.replace(false)
}

/// settings for one erase run.
pub struct Options {
    pub verbose: bool,
    #[cfg_attr(not(windows), allow(dead_code))]
    pub force: bool,
    #[cfg_attr(not(windows), allow(dead_code))]
    pub kill_holders: bool,
    /// lifts the refusal of hard-linked files under root, the same flag that lifts the protected-path refusal.
    pub allow_protected: bool,
    /// no progress line on stderr. warnings and errors are printed anyway.
    pub quiet: bool,
    /// reads the file back after the overwrite and compares it with what was written; a mismatch keeps the file.
    pub read_back: bool,
}
