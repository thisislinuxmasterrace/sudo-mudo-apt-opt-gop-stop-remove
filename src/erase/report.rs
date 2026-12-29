//! log entries for the objects an erase handles, the stop of an erase once the log cannot be
//! written, and the count of what happened to the entries, for the json result of each target.

use std::cell::Cell;
use std::io;
use std::path::Path;

use crate::document::Code;
use crate::log::{Done, Entry, Kind, Log, ReadBack};

// the `detail` codes of the log entries that are not error codes of the json document.
/// matched by `--exclude`, so not walked.
pub(super) const EXCLUDED: &str = "excluded";
/// a mount point or another filesystem: refused as a target, skipped inside a tree.
pub(super) const MOUNT_BOUNDARY: &str = "mount_boundary";
/// a fifo, socket, device node or unsupported reparse point, refused.
pub(super) const SPECIAL_FILE: &str = "special_file";
/// another name of a file inside the tree, removed while the last name is overwritten.
#[cfg(unix)]
pub(super) const INTERNAL_HARD_LINK: &str = "internal_hard_link";
/// a file with no local data: its name was removed and nothing was written. on windows a refused
/// placeholder.
pub(super) const CLOUD_PLACEHOLDER: &str = "cloud_placeholder";
/// a hard-linked file erased under root because `--i-know-what-i-am-doing` allowed it: its other
/// names now hold the new bytes.
#[cfg(unix)]
pub(super) const HARD_LINK_ALLOWED: &str = "hard_link_allowed";
/// a directory kept because entries inside it failed or were refused. those entries carry their
/// own codes; the directory itself had no error.
const HOLDS_FAILED: &str = "holds_failed";
/// a directory kept because an entry inside it, at any depth, matched `--exclude`.
const HOLDS_EXCLUDED: &str = "holds_excluded";

/// the error of a directory kept because entries inside it failed. it prints as its text alone,
/// so the human message stays the same, and its log entry is `kept` instead of an i/o failure.
#[derive(Debug)]
struct HeldFailures {
    message: String,
    selection_changed: bool,
}

impl std::fmt::Display for HeldFailures {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for HeldFailures {}

/// the error of the directory `shown`, kept because `failed` entries inside it were not erased.
pub(super) fn held_failures(failed: usize, shown: &Path) -> io::Error {
    io::Error::other(HeldFailures {
        selection_changed: false,
        message: format!(
            "{} could not be erased, {} was kept",
            crate::ui::count(failed as u64, "entry", "entries"),
            crate::ui::shown(shown)
        ),
    })
}

/// report the changed entry once. each parent is kept because of this child, and the
/// stop must reach the run even though ordinary kept directories allow other targets.
pub(super) fn changed_child(path: &Path, err: io::Error) -> io::Error {
    if is_held_failures(&err) {
        return err;
    }
    super::entry_failed(path, &err);
    io::Error::other(HeldFailures {
        selection_changed: true,
        message: err.to_string(),
    })
}

pub(super) fn holds_changed(err: &io::Error) -> bool {
    err.get_ref()
        .and_then(|inner| inner.downcast_ref::<HeldFailures>())
        .is_some_and(|held| held.selection_changed)
}

pub(crate) fn is_held_failures(err: &io::Error) -> bool {
    err.get_ref()
        .is_some_and(|inner| inner.is::<HeldFailures>())
}

/// what the erase did with the entries it handled on this thread since the last `take_tally`. the
/// run and its erase share one thread, as for the placeholder count.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tally {
    /// regular files overwritten and removed.
    pub(crate) erased: u64,
    /// entries removed by name only: directories, links, other names of an erased file, and files
    /// with no local data.
    pub(crate) removed: u64,
    /// entries left in place without an error.
    pub(crate) kept: u64,
    pub(crate) failed: u64,
    /// windows files whose name is removed at the next reboot; they are counted as erased too.
    pub(crate) names_at_reboot: u64,
    /// of the failed entries, the regular files; the summary names them as files.
    pub(crate) failed_files: u64,
    /// of the kept entries, the directories kept because entries inside them failed.
    pub(crate) holding: u64,
    /// of the kept entries, the directories kept because they hold entries `--exclude` kept.
    pub(crate) holding_excluded: u64,
}

impl Tally {
    /// the counts of both tallies together.
    pub(crate) fn plus(self, other: Self) -> Self {
        Self {
            erased: self.erased + other.erased,
            removed: self.removed + other.removed,
            kept: self.kept + other.kept,
            failed: self.failed + other.failed,
            names_at_reboot: self.names_at_reboot + other.names_at_reboot,
            failed_files: self.failed_files + other.failed_files,
            holding: self.holding + other.holding,
            holding_excluded: self.holding_excluded + other.holding_excluded,
        }
    }
}

thread_local! {
    static TALLY: Cell<Tally> = const {
        Cell::new(Tally {
            erased: 0,
            removed: 0,
            kept: 0,
            failed: 0,
            names_at_reboot: 0,
            failed_files: 0,
            holding: 0,
            holding_excluded: 0,
        })
    };
    /// set when the file being erased had its name removal queued for the next reboot, and taken
    /// by its log entry.
    static AT_REBOOT: Cell<bool> = const { Cell::new(false) };
    static INTERRUPT_COUNTED: Cell<bool> = const { Cell::new(false) };
}

fn add(change: impl FnOnce(&mut Tally)) {
    let mut tally = TALLY.get();
    change(&mut tally);
    TALLY.set(tally);
}

fn count(done: Done, kind: Kind) {
    add(|tally| match done {
        Done::Erased => tally.erased += 1,
        Done::Removed => tally.removed += 1,
        Done::Kept | Done::Skipped => tally.kept += 1,
        Done::Refused | Done::Failed => {
            tally.failed += 1;
            if kind == Kind::File {
                tally.failed_files += 1;
            }
        }
    });
}

/// a file whose name removal was queued for the next reboot.
#[cfg(windows)]
pub(super) fn count_name_at_reboot() {
    add(|tally| tally.names_at_reboot += 1);
    AT_REBOOT.set(true);
}

/// the entries handled on this thread since the last call.
pub(crate) fn take_tally() -> Tally {
    INTERRUPT_COUNTED.set(false);
    TALLY.replace(Tally::default())
}

/// counts one object and writes its entry, when there is a log. only an erased regular file was
/// overwritten; every other result wrote nothing.
pub(super) fn log_object(
    log: Option<&Log>,
    shown: &Path,
    kind: Kind,
    size: u64,
    done: Done,
    detail: Option<&'static str>,
) {
    count(done, kind);
    match detail {
        Some(HOLDS_FAILED) => add(|tally| tally.holding += 1),
        Some(HOLDS_EXCLUDED) => add(|tally| tally.holding_excluded += 1),
        _ => {}
    }
    crate::progress::entry(shown, size, done);
    let erased = done == Done::Erased;
    let name_at_reboot = AT_REBOOT.replace(false) && erased;
    if let Some(log) = log {
        log.entry(&Entry {
            path: shown,
            kind,
            size,
            done,
            overwritten: Some(erased),
            read_back: (erased && log.read_back()).then_some(ReadBack::Match),
            name_at_reboot,
            detail,
        });
    }
}

/// writes the entry of an object whose erase returned `result`. `refused` is the detail of an
/// object the erase refuses before touching it, `None` for one it handles; `detail` is the code for
/// an erase that went ahead with a warning.
pub(super) fn log_done(
    log: Option<&Log>,
    shown: &Path,
    kind: Kind,
    size: u64,
    result: &io::Result<bool>,
    refused: Option<&'static str>,
    detail: Option<&'static str>,
) {
    match result {
        Ok(false) => {
            let done = if kind == Kind::File {
                Done::Erased
            } else {
                Done::Removed
            };
            log_object(log, shown, kind, size, done, detail);
        }
        Ok(true) => log_object(log, shown, kind, size, Done::Kept, Some(HOLDS_EXCLUDED)),
        Err(err) if err.kind() == io::ErrorKind::Interrupted => {
            // the entry the interrupt stopped may be partly overwritten; the directories above it
            // are only stopped and keep their entries.
            if !INTERRUPT_COUNTED.replace(true) {
                count(Done::Failed, kind);
            }
            if let Some(log) = log {
                log.interrupted_entry(&Entry {
                    path: shown,
                    kind,
                    size,
                    done: Done::Failed,
                    overwritten: if kind == Kind::File {
                        None
                    } else {
                        Some(false)
                    },
                    read_back: None,
                    name_at_reboot: false,
                    detail: Some(Code::Interrupted.as_str()),
                });
            }
        }
        Err(err) if is_held_failures(err) => {
            log_object(log, shown, kind, size, Done::Kept, Some(HOLDS_FAILED));
        }
        Err(_) if refused.is_some() => {
            log_object(log, shown, kind, size, Done::Refused, refused);
        }
        Err(err) => failed(log, shown, kind, size, err),
    }
}

/// a regular file that failed may have been written part way, unless the read-back found the
/// written bytes changed: then every byte was written.
fn failed(log: Option<&Log>, shown: &Path, kind: Kind, size: u64, err: &io::Error) {
    count(Done::Failed, kind);
    crate::progress::entry(shown, size, Done::Failed);
    let code = Code::of_io(err, Code::Io);
    let mismatch = code == Code::ReadBackMismatch;
    if let Some(log) = log {
        log.entry(&Entry {
            path: shown,
            kind,
            size,
            done: Done::Failed,
            overwritten: match kind {
                Kind::File if mismatch && !super::cause(err).2 => Some(true),
                Kind::File => None,
                _ => Some(false),
            },
            read_back: mismatch.then_some(ReadBack::Mismatch),
            name_at_reboot: false,
            detail: Some(code.as_str()),
        });
    }
}

/// writes the entry of an entry that could not be inspected, so its kind is not known.
pub(super) fn unseen(log: Option<&Log>, shown: &Path, err: io::Error) -> io::Error {
    failed(log, shown, Kind::Other, 0, &err);
    err
}

/// refuses to erase anything once a log line could not be written: nothing is erased without its log.
pub(super) fn log_stopped(log: Option<&Log>) -> io::Result<()> {
    match log {
        Some(log) if log.failed() => Err(io::Error::other(
            "the log could not be written, erasing stopped",
        )),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::log::test_support::Memory;

    #[test]
    fn an_erased_file_is_overwritten_and_other_objects_are_removed() {
        let memory = Memory::default();
        let log = Log::new(Path::new("erase.log"), Box::new(memory.clone()));
        take_tally();
        for (path, kind) in [
            ("file", Kind::File),
            ("dir", Kind::Dir),
            ("link", Kind::Link),
        ] {
            log_done(Some(&log), Path::new(path), kind, 1, &Ok(false), None, None);
        }

        let entries = memory.records("entry");
        assert_eq!(entries[0]["result"], "erased");
        assert_eq!(entries[0]["overwritten"], true);
        assert_eq!(entries[0]["read_back"], serde_json::Value::Null);
        assert_eq!(entries[0]["detail"], serde_json::Value::Null);
        for entry in &entries[1..] {
            assert_eq!(entry["result"], "removed");
            assert_eq!(entry["overwritten"], false);
        }
        let tally = take_tally();
        assert_eq!((tally.erased, tally.removed), (1, 2));
    }

    #[test]
    fn a_refusal_a_failure_and_a_mismatch_have_their_codes() {
        let memory = Memory::default();
        let log = Log::new(Path::new("erase.log"), Box::new(memory.clone()));
        take_tally();
        let refused = Err(io::Error::other("not a regular file"));
        log_done(
            Some(&log),
            Path::new("pipe"),
            Kind::Other,
            0,
            &refused,
            Some("special_file"),
            None,
        );
        let denied = Err(io::Error::from(io::ErrorKind::PermissionDenied));
        log_done(
            Some(&log),
            Path::new("a"),
            Kind::File,
            3,
            &denied,
            None,
            None,
        );
        let mismatch = Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "read-back found different bytes",
        ));
        log_done(
            Some(&log),
            Path::new("b"),
            Kind::File,
            3,
            &mismatch,
            None,
            None,
        );

        let entries = memory.records("entry");
        assert_eq!(entries[0]["result"], "refused");
        assert_eq!(entries[0]["detail"], "special_file");
        assert_eq!(entries[0]["overwritten"], false);
        assert_eq!(entries[1]["result"], "failed");
        assert_eq!(entries[1]["detail"], "io");
        assert_eq!(entries[1]["overwritten"], serde_json::Value::Null);
        assert_eq!(entries[2]["detail"], "read_back_mismatch");
        assert_eq!(entries[2]["overwritten"], true);
        assert_eq!(entries[2]["read_back"], "mismatch");
        assert_eq!(take_tally().failed, 3);
    }

    #[test]
    fn mismatch_in_a_named_stream_keeps_whole_file_coverage_unknown() {
        let memory = Memory::default();
        let log = Log::new(Path::new("erase.log"), Box::new(memory.clone()));
        let err = crate::erase::stream_error(
            io::Error::from(io::ErrorKind::InvalidData),
            "stream mismatch".into(),
        );
        let err = crate::erase::context(err, "the file is kept".into());
        failed(Some(&log), Path::new("a"), Kind::File, 7, &err);
        let entries = memory.records("entry");
        assert_eq!(entries[0]["detail"], "read_back_mismatch");
        assert_eq!(entries[0]["read_back"], "mismatch");
        assert!(entries[0]["overwritten"].is_null());
    }

    #[test]
    fn a_directory_kept_for_failed_entries_is_kept_not_failed() {
        let memory = Memory::default();
        let log = Log::new(Path::new("erase.log"), Box::new(memory.clone()));
        take_tally();
        let held = Err(held_failures(2, Path::new("dir")));
        assert_eq!(
            held.as_ref().unwrap_err().to_string(),
            "2 entries could not be erased, dir was kept"
        );
        log_done(
            Some(&log),
            Path::new("dir"),
            Kind::Dir,
            0,
            &held,
            None,
            None,
        );
        // the same text from any other error is still a failure.
        let other = Err(io::Error::other(
            "2 entries could not be erased, dir was kept",
        ));
        log_done(
            Some(&log),
            Path::new("other"),
            Kind::Dir,
            0,
            &other,
            None,
            None,
        );

        let entries = memory.records("entry");
        assert_eq!(entries[0]["result"], "kept");
        assert_eq!(entries[0]["detail"], "holds_failed");
        assert_eq!(entries[0]["overwritten"], false);
        assert_eq!(entries[1]["result"], "failed");
        assert_eq!(entries[1]["detail"], "io");
        let tally = take_tally();
        assert_eq!((tally.kept, tally.failed), (1, 1));
    }

    #[test]
    fn interrupted_object_is_logged_once_however_many_parents_stop() {
        let memory = Memory::default();
        let log = Log::new(Path::new("erase.log"), Box::new(memory.clone()));
        let interrupted = || -> io::Result<bool> {
            Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "interrupted by signal",
            ))
        };

        log_done(
            Some(&log),
            Path::new("dir/a.txt"),
            Kind::File,
            5,
            &interrupted(),
            None,
            None,
        );
        log_done(
            Some(&log),
            Path::new("dir"),
            Kind::Dir,
            0,
            &interrupted(),
            None,
            None,
        );

        let entries = memory.records("entry");
        assert_eq!(entries.len(), 1, "{entries:?}");
        assert_eq!(entries[0]["path"], "dir/a.txt");
        assert_eq!(entries[0]["result"], "failed");
        assert_eq!(entries[0]["detail"], "interrupted");
        assert_eq!(entries[0]["overwritten"], serde_json::Value::Null);
    }
}
