//! erases files, directories and symbolic links: the contents are overwritten, the entry is renamed to
//! a random hidden name and deleted. unix walks a tree through open directory descriptors (`unix`),
//! windows works by path (`win`).

#[cfg(unix)]
mod at;
#[cfg(all(test, unix))]
mod document_tests;
mod hard_link;
mod interrupt;
#[cfg(all(test, target_os = "linux"))]
#[path = "../../tests/interrupts/seams.rs"]
mod interrupt_seam_tests;
mod mount;
#[cfg(all(test, target_os = "linux"))]
mod overlay_tests;
mod overwrite;
mod pattern;
mod report;
#[cfg(unix)]
mod selected;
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
mod walk;
#[cfg(windows)]
mod win;

#[cfg(target_os = "linux")]
pub(crate) use at::mount_id;
pub(crate) use hard_link::{running_as_root, validate_hard_link};
pub use interrupt::InterruptGuard;
#[cfg(windows)]
pub(crate) use interrupt::raise_interrupt;
pub(crate) use interrupt::{check_interrupted, interrupted};
#[cfg(target_os = "linux")]
pub(crate) use mount::unescape_mountinfo;
pub(crate) use mount::{MountTable, device, is_mount_boundary_in, link_count};
pub(crate) use pattern::{Pattern, fill, pattern_for_pass};
pub(crate) use report::take_tally;
#[cfg(unix)]
pub use selected::Selected;
#[cfg(all(unix, test))]
pub use unix::erase_path;
#[cfg(unix)]
pub use unix::erase_selected;
pub(crate) use walk::is_excluded;
pub(crate) use walk::{MAX_DEPTH, check_depth};
#[cfg(windows)]
pub use win::erase_path;

/// the refusal of a fifo, socket or device node inside a tree: it is kept, and so is its directory.
fn special_file() -> std::io::Error {
    crate::document::Refusal::new(
        crate::document::Code::SpecialFile,
        "not a regular file, directory or symbolic link",
    )
    .into_io_kind(std::io::ErrorKind::Unsupported)
}

/// prints the error of one entry inside a tree and records it for the json document.
fn entry_failed(path: &std::path::Path, err: &std::io::Error) {
    let text = format!(
        "{}: {}",
        crate::ui::shown(path),
        crate::ui::error_reason(err)
    );
    crate::ui::failure!("{text}");
    let code = crate::document::Code::of_io(err, crate::document::Code::Io);
    crate::document::error(code, Some(path), text);
}

thread_local! {
    static PLACEHOLDERS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// counts a flagged file the erase handled: removed by name only (macos) or overwritten (windows).
/// the run and its erase share one thread, so `-f` can warn without walking the tree twice.
pub(crate) fn note_placeholder() {
    PLACEHOLDERS.set(PLACEHOLDERS.get() + 1);
}

/// the flagged files handled on this thread since the last call.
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
}

/// false only when the erase on this thread is known to have changed nothing since the last call, so
/// an interrupt or a declined windows question there left everything as it was.
pub(crate) fn take_changed() -> bool {
    CHANGED.replace(false)
}

/// settings for one erase run.
pub struct Options {
    pub passes: u32,
    /// the total includes an additional zero pass when requested.
    pub zero: bool,
    pub verbose: bool,
    #[cfg_attr(not(windows), allow(dead_code))]
    pub force: bool,
    #[cfg_attr(not(windows), allow(dead_code))]
    pub kill_holders: bool,
    /// lifts the refusal of hard-linked files under root, the same flag that lifts the protected-path refusal.
    pub allow_protected: bool,
    /// no progress line on stderr. warnings and errors are printed anyway.
    pub quiet: bool,
    /// reads the file back after the last pass and compares it with what was written; a mismatch keeps the file.
    pub verify: bool,
}

impl Options {
    pub(crate) fn pattern(&self, pass: u32) -> Pattern {
        if self.zero && pass + 1 == self.passes {
            Pattern::Zeros
        } else {
            pattern_for_pass(pass, self.passes - u32::from(self.zero))
        }
    }
}
