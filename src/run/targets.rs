//! the erase of the confirmed targets, one after another, and how that ended: the counts for the
//! summary, the json result of each target and the log records.

use std::path::{Path, PathBuf};

use super::refusal;
use crate::cli::Cli;
use crate::document::{self, Code};
use crate::erase::{self, Tally};
use crate::log;
use crate::ui::shown;
use std::process::ExitCode;

pub(super) fn selections<'a>(
    paths: &[PathBuf],
    parts: &'a [crate::preview::Summary],
    recursive: bool,
) -> Result<Vec<&'a erase::Selection>, ExitCode> {
    paths
        .iter()
        .zip(parts)
        .map(|(path, part)| {
            part.selection
                .as_ref()
                .filter(|s| part.refused == 0 && s.complete(part.unreadable, recursive))
                .ok_or_else(|| {
                    let text = format!(
                        "{}: could not count every selected entry; check the paths with -n before erasing",
                        shown(path)
                    );
                    super::refuse(Code::Io, Some(path), &refusal::plain(text));
                    super::stopped()
                })
        })
        .collect()
}

/// after confirmation, compare all targets before opening a log or changing any entry.
pub(super) fn verify(
    paths: &[PathBuf],
    selections: &[&erase::Selection],
    excludes: &[String],
    #[cfg(unix)] selected: &[erase::Selected],
    #[cfg(unix)] guards: &[erase::Selected],
) -> Result<(), ExitCode> {
    let stopped = |path: &Path, err: std::io::Error| {
        if err.kind() == std::io::ErrorKind::Interrupted {
            return super::NotConfirmed::Interrupted.stop();
        }
        let text = format!("{}: {}", shown(path), crate::ui::error_reason(&err));
        let code = Code::of_io(&err, Code::Io);
        document::error(code, Some(path), &text);
        crate::ui::print_error(&refusal::during(text));
        crate::ui::message!(plain, "nothing was erased");
        ExitCode::from(crate::EXIT_INCOMPLETE)
    };
    #[cfg(unix)]
    for guard in guards {
        guard
            .retained_path()
            .map_err(|err| stopped(guard.real(), err))?;
    }
    for (index, path) in paths.iter().enumerate() {
        #[cfg(unix)]
        let root = selected[index]
            .retained_path()
            .map_err(|err| stopped(path, err))?;
        #[cfg(windows)]
        let root = path;
        selections[index]
            .verify(root.as_path(), excludes)
            .map_err(|err| stopped(path, err))?;
    }
    Ok(())
}

/// what the erase of the targets needs besides the arguments.
pub(super) struct Targets<'a> {
    pub(super) paths: &'a [PathBuf],
    pub(super) selections: &'a [&'a erase::Selection],
    pub(super) cli: &'a Cli,
    pub(super) opts: &'a erase::Options,
    /// the log's target records, one per path.
    pub(super) planned: &'a [document::Target],
    pub(super) log: Option<&'a log::Log>,
    #[cfg(unix)]
    pub(super) selected: &'a [erase::Selected],
    #[cfg(unix)]
    pub(super) removals: &'a erase::Removals,
}

/// how the erase of the targets ended.
pub(super) enum End {
    /// every target was handled; `failed` when an entry, a target or the log failed.
    Finished { failed: bool },
    /// a signal before anything was changed: nothing was erased.
    NothingChanged,
    /// a signal while a target was being erased; `file` was being written.
    Interrupted { file: Option<String> },
    /// a signal between two targets: `path` and the later ones were not started.
    NotStarted { path: PathBuf },
    /// the first target record could not be written to the log: nothing was changed.
    LogBeforeStart,
}

pub(super) struct Outcome {
    pub(super) end: End,
    /// what happened to the entries of every target handled.
    pub(super) tally: Tally,
}

impl Targets<'_> {
    /// erases each target in turn, stopping at a signal or a log that cannot be written.
    pub(super) fn erase(&self) -> Outcome {
        let mut outcome = Outcome {
            end: End::Finished { failed: false },
            tally: Tally::default(),
        };
        let mut failed = false;
        for (index, path) in self.paths.iter().enumerate() {
            if self.log.is_some_and(|log| log.failed()) {
                log_stopped_run();
                break;
            }
            if erase::interrupted() {
                outcome.end = interrupted_before(failed, path);
                return outcome;
            }
            // the target's record goes before its entries.
            if let Some(log) = self.log
                && let Some(target) = self.planned.get(index)
            {
                log.target(target);
                if log.failed() {
                    // before the first target nothing has changed yet, so the run stops like a
                    // log that could not be created (exit code 1).
                    if !failed && !erase::changed_any() {
                        outcome.end = End::LogBeforeStart;
                        return outcome;
                    }
                    log_stopped_run();
                    break;
                }
            }
            crate::progress::target(path);
            erase::take_changed();
            erase::take_tally();
            let errors_before = document::error_count();
            let entry_errors_before = erase::entry_errors();
            #[cfg(unix)]
            let result = erase::erase_selected(
                path,
                &self.selected[index],
                self.opts,
                &self.cli.exclude,
                self.log,
                self.removals,
                Some(self.selections[index]),
            );
            #[cfg(not(unix))]
            let result = erase::erase_planned(
                path,
                self.opts,
                &self.cli.exclude,
                self.log,
                self.selections[index],
            );
            let changed = erase::take_changed();
            let interrupt = result
                .as_ref()
                .is_err_and(|err| err.kind() == std::io::ErrorKind::Interrupted);
            // the error is recorded before the result, so a named file whose read-back differed is
            // counted as a mismatch like an entry of a tree.
            let failure = match &result {
                Err(err) if !interrupt => {
                    erase::note_error(err);
                    let text = format!("{}: {}", shown(path), crate::ui::error_reason(err));
                    // a kept directory repeats the children's errors. a different failure,
                    // such as a log error after a refused child, still needs its own report.
                    let repeated = erase::is_held_failures(err);
                    if !repeated || document::error_count() == errors_before {
                        document::error(Code::of_io(err, Code::Io), Some(path), &text);
                    }
                    (!repeated || erase::entry_errors() == entry_errors_before).then_some(text)
                }
                Err(_) | Ok(_) => None,
            };
            failed |= result.as_ref().is_err() && !interrupt;
            let tally = record_result(index, self.cli.read_back, errors_before);
            outcome.tally = outcome.tally.plus(tally);
            if interrupt {
                // an interrupt in the hard-link inventory or before the first entry left this path
                // as it was.
                if !changed {
                    outcome.end = interrupted_before(failed || tally.failed > 1, path);
                    return outcome;
                }
                let err = result.as_ref().err();
                let recovery = err.and_then(|err| erase::recovery(err));
                record_interrupt(path, err);
                crate::progress::stopping();
                outcome.end = End::Interrupted {
                    file: recovery.map(shown).or_else(crate::progress::current_file),
                };
                return outcome;
            }
            if let Some(text) = failure {
                crate::ui::print_error(&refusal::during(text));
            }
            if result.as_ref().is_err_and(erase::selection_changed) {
                break;
            }
        }
        // a line that could not be written leaves its object erased without a line: that is not a
        // success.
        let failed = failed || self.log.is_some_and(|log| log.failed());
        outcome.end = End::Finished { failed };
        outcome
    }
}

/// the json error of an interrupted target; the human summary comes after the bar is gone.
fn record_interrupt(path: &Path, err: Option<&std::io::Error>) {
    let reason = err.map(crate::ui::error_reason).unwrap_or_default();
    let text = format!("interrupted: {}: {reason}", shown(path));
    document::error(Code::Interrupted, Some(path), text);
    document::interrupted();
}

/// a log record failed after an earlier target was erased.
fn log_stopped_run() {
    crate::ui::print_error(&refusal::during(
        "the log could not be written: the remaining paths were not erased",
    ));
}

/// the json result of the target at `index`, from what its erase counted, and that count. with
/// read-back, a file kept because its bytes differed is one of the errors this target recorded.
fn record_result(index: usize, read_back: bool, errors_before: usize) -> Tally {
    let tally = erase::take_tally();
    let mismatched = document::errors_since(errors_before, Code::ReadBackMismatch);
    document::set_result(
        index,
        document::TargetResult::Erase(document::RunResult {
            erased: tally.erased,
            removed: tally.removed,
            kept: tally.kept,
            failed: tally.failed,
            names_at_reboot: tally.names_at_reboot,
            read_back: read_back.then_some((tally.erased, mismatched)),
        }),
    );
    tally
}

/// an interrupt that came before anything in `paths[index]` was changed: with nothing erased yet
/// it ends like a question that was not confirmed (exit code 3), otherwise this and the later paths
/// are not erased (exit code 4).
fn interrupted_before(failed: bool, path: &Path) -> End {
    if !failed && !erase::changed_any() {
        return End::NothingChanged;
    }
    let text = format!(
        "interrupted: {}: not erased, the remaining paths were skipped",
        shown(path)
    );
    document::error(Code::Interrupted, Some(path), text);
    document::interrupted();
    crate::progress::stopping();
    End::NotStarted {
        path: path.to_path_buf(),
    }
}
