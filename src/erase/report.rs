//! log lines for the objects an erase handles, the stop of an erase once the log cannot be written,
//! and the count of what happened to the entries, for the json result of each target.

use std::cell::Cell;
use std::io;
use std::path::Path;

use crate::assessment::Assessment;
use crate::log::{Kind, Log, Outcome};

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
}

thread_local! {
    static TALLY: Cell<Tally> = const {
        Cell::new(Tally {
            erased: 0,
            removed: 0,
            kept: 0,
            failed: 0,
            names_at_reboot: 0,
        })
    };
}

fn add(change: impl FnOnce(&mut Tally)) {
    let mut tally = TALLY.get();
    change(&mut tally);
    TALLY.set(tally);
}

fn count(kind: Kind, outcome: Outcome) {
    add(|tally| match (outcome, kind) {
        (Outcome::Ok, Kind::File) => tally.erased += 1,
        (Outcome::Ok, _) => tally.removed += 1,
        (Outcome::Kept | Outcome::Skipped, _) => tally.kept += 1,
        (Outcome::Error | Outcome::Refused, _) => tally.failed += 1,
    });
}

/// an entry whose name went without an overwrite, outside `log_object`.
#[cfg(unix)]
pub(super) fn count_removed() {
    add(|tally| tally.removed += 1);
}

/// a file whose name removal was queued for the next reboot.
#[cfg(windows)]
pub(super) fn count_name_at_reboot() {
    add(|tally| tally.names_at_reboot += 1);
}

/// the entries handled on this thread since the last call.
pub(crate) fn take_tally() -> Tally {
    TALLY.replace(Tally::default())
}

/// writes one line to the log, when there is one. `passes` is recorded for regular files only.
pub(super) fn log_object(
    log: Option<&Log>,
    shown: &Path,
    kind: Kind,
    size: u64,
    outcome: Outcome,
    detail: &str,
    assessment: &Assessment,
) {
    count(kind, outcome);
    let assessment = if matches!(outcome, Outcome::Skipped | Outcome::Refused) {
        assessment.unattempted()
    } else {
        assessment.clone()
    };
    if let Some(log) = log {
        log.record_assessed(shown, kind, size, outcome, detail, Some(&assessment));
    }
}

/// writes the line of an object whose erase returned `result`. `refused` marks an object the erase
/// refused before touching it; `warning` is the note for an erase that went ahead anyway.
#[allow(clippy::too_many_arguments)]
pub(super) fn log_done(
    log: Option<&Log>,
    shown: &Path,
    kind: Kind,
    size: u64,
    result: &io::Result<bool>,
    refused: bool,
    warning: &str,
    assessment: &Assessment,
) {
    match result {
        Ok(false) => log_object(log, shown, kind, size, Outcome::Ok, warning, assessment),
        Ok(true) => log_object(
            log,
            shown,
            kind,
            size,
            Outcome::Kept,
            "kept: an entry inside is excluded by --exclude",
            assessment,
        ),
        Err(err) if err.kind() == io::ErrorKind::Interrupted => {
            // the entry the interrupt stopped may be partly overwritten; the directories above it
            // are only stopped and keep their entries.
            if kind == Kind::File {
                count(kind, Outcome::Error);
            }
            if let Some(log) = log {
                log.record_interrupted_assessed(shown, kind, size, Some(assessment));
            }
        }
        Err(err) => {
            let outcome = if refused {
                Outcome::Refused
            } else {
                Outcome::Error
            };
            log_object(
                log,
                shown,
                kind,
                size,
                outcome,
                &err.to_string(),
                assessment,
            );
        }
    }
}

/// writes the line of an entry that could not be inspected, so its kind is not known.
pub(super) fn unseen(log: Option<&Log>, shown: &Path, err: io::Error) -> io::Error {
    log_object(
        log,
        shown,
        Kind::Other,
        0,
        Outcome::Error,
        &err.to_string(),
        &Assessment::unknown(),
    );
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
    fn object_log_keeps_assessment_fields() {
        let memory = Memory::default();
        let log = Log::new(Path::new("erase.log"), 1, Box::new(memory.clone()));
        log_object(
            Some(&log),
            Path::new("file"),
            Kind::File,
            1,
            Outcome::Ok,
            "",
            &Assessment::unknown(),
        );
        assert!(memory.text().contains("\"result\":\"ok\""));
        assert!(memory.text().contains("\"verdict\":\"weak\""));
    }

    #[test]
    fn interrupted_object_is_logged_once_however_many_parents_stop() {
        let memory = Memory::default();
        let log = Log::new(Path::new("erase.log"), 1, Box::new(memory.clone()));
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
            false,
            "",
            &Assessment::unknown(),
        );
        log_done(
            Some(&log),
            Path::new("dir"),
            Kind::Dir,
            0,
            &interrupted(),
            false,
            "",
            &Assessment::unknown(),
        );

        let text = memory.text();
        assert_eq!(text.lines().count(), 1, "{text}");
        assert!(text.contains("\"path\":\"dir/a.txt\""));
        assert!(text.contains("\"result\":\"error\",\"detail\":\"interrupted\""));
    }
}
