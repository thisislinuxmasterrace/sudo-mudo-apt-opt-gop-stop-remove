//! the two runs: erase of paths and `--wipe-free` (`free_space`), from validation to the exit code.

mod free_space;
mod refusal;
mod screen;

pub use free_space::run_wipe_free;

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;

use crate::card::{Card, Mode, layout::Line};
use crate::cli::Cli;
use crate::confirm::{NotConfirmed, confirm_card};
use crate::document::{self, Code, Refusal};
use crate::ui::error::Error;
use crate::ui::shown;
use crate::ui::stream::Stream;
use crate::{EXIT_DONE, EXIT_INCOMPLETE, EXIT_STOPPED, NAME, device, erase, log, preview, safety};
use screen::{leftovers, print_dry_run, print_lines};

/// prints a refusal or a failure as `<name>: <text>` and records it for the json document. the
/// free-space and device runs still use this form; the erase of paths prints `error:`.
pub(crate) fn fail(code: Code, path: Option<&Path>, text: impl fmt::Display) {
    let text = crate::ui::error_reason(&text);
    crate::ui::failure!("{NAME}: {text}");
    document::error(code, path, text);
}

/// prints an error of the erase run in the `error:` shape and records it for the json document.
fn refuse(code: Code, path: Option<&Path>, error: &Error) {
    crate::ui::refusal(code, path, error);
}

/// ends a run that changed nothing: after its errors, one line says so.
fn stopped() -> ExitCode {
    crate::ui::message!(plain, "nothing was erased");
    ExitCode::from(EXIT_STOPPED)
}

/// a mount point given as a target is refused up front; inside a tree the erase skips it instead.
/// unix only: `is_target_boundary` opens the parent directory, which windows does not allow, so on
/// windows it would refuse every target.
#[cfg(unix)]
fn target_is_mount_point(path: &Path) -> bool {
    match preview::is_target_boundary(path) {
        Ok(false) => false,
        Ok(true) => {
            refuse(Code::MountPoint, Some(path), &refusal::mount_point(path));
            true
        }
        Err(err) => {
            let text = format!("{}: {}", shown(path), crate::ui::error_reason(&err));
            refuse(
                Code::of_io(&err, Code::Io),
                Some(path),
                &refusal::plain(text),
            );
            true
        }
    }
}

#[cfg(not(unix))]
fn target_is_mount_point(_path: &Path) -> bool {
    false
}

/// the document's targets, from the same reports and copies as the card.
fn document_targets(card: &Card<'_>) -> Vec<document::Target> {
    card.targets
        .iter()
        .map(|target| document::Target::erase(&target.report, target.summary, &target.copies))
        .collect()
}

/// checks every path before anything is touched: one bad path stops the whole run, and every
/// refusal is printed.
fn validate(paths: &[PathBuf], cli: &Cli) -> bool {
    let mut valid = true;
    for path in paths {
        match safety::validate_target(path, cli.recursive, cli.allow_protected) {
            Ok(protected) => {
                if protected {
                    crate::ui::warning(
                        &format!(
                            "{}: protected system path, erasing it because --i-know-what-i-am-doing was given",
                            shown(path)
                        ),
                        true,
                    );
                }
                if let Err(err) = erase::validate_hard_link(path, cli.allow_protected) {
                    refuse(Code::HardLink, Some(path), &refusal::hard_link(path, err));
                    valid = false;
                }
                if target_is_mount_point(path) {
                    valid = false;
                }
            }
            Err(err) => {
                refuse(err.code, Some(path), &refusal::of_target(path, &err));
                if err.code == Code::NotFound && cli.number_after_n.as_deref() == Some(path) {
                    crate::ui::error_note(crate::cli::N_NOTE);
                }
                valid = false;
            }
        }
    }
    valid
}

pub fn run_erase(paths: &[PathBuf], cli: &Cli, opts: &erase::Options) -> ExitCode {
    match device::is_device_run(paths) {
        Ok(true) => {
            return device::run(paths, cli, opts);
        }
        Ok(false) => {}
        Err(err) => {
            fail(err.code, None, &err);
            // `-n 3 /dev/sdb` meant three passes over the device before 0.4; now `3` is a path.
            if err.code == Code::DevicesMixed
                && let Some(number) = cli.number_after_n.as_deref()
                && paths.iter().any(|path| path == number)
                && std::fs::symlink_metadata(number)
                    .is_err_and(|err| err.kind() == std::io::ErrorKind::NotFound)
            {
                crate::ui::error_note(crate::cli::N_NOTE);
            }
            return ExitCode::from(EXIT_STOPPED);
        }
    }

    if !validate(paths, cli) {
        return stopped();
    }
    #[cfg(unix)]
    let selected = {
        let mut selected = Vec::with_capacity(paths.len());
        for path in paths {
            let retained = erase::Selected::open(path).and_then(|retained| {
                retained.check(cli.recursive, cli.allow_protected)?;
                Ok(retained)
            });
            match retained {
                Ok(retained) => selected.push(retained),
                Err(err) => {
                    let text = format!(
                        "could not retain selected paths: {}",
                        crate::ui::error_reason(&err)
                    );
                    refuse(
                        Code::of_io(&err, Code::Io),
                        Some(path),
                        &refusal::plain(text),
                    );
                    return stopped();
                }
            }
        }
        selected
    };
    if let Some(log_path) = &cli.log
        && !cli.dry_run
        && let Err(err) = log::check_path(log_path, paths)
    {
        refuse(err.code, Some(log_path), &refusal::plain(err.text));
        return stopped();
    }

    // the volume probes run while the tree is counted, and are joined before anything is printed
    // or written. every run counts: the card is printed for the question, a dry run and -y alike.
    let probes = crate::probes::start(paths);
    let parts = preview::summarize(
        paths,
        cli.recursive,
        &cli.exclude,
        cli.allow_protected,
        false,
    );
    probes.join();
    let card = Card::build(
        paths,
        &parts,
        &cli.exclude,
        cli.dry_run && cli.log.is_some(),
    );
    // the log's target records repeat the document's targets, from the same reports as the card.
    let planned = if cli.json || (cli.log.is_some() && !cli.dry_run) {
        document_targets(&card)
    } else {
        Vec::new()
    };
    if cli.json {
        document::set_targets(
            planned.clone(),
            Some(document::Totals::of(paths.len(), &preview::total(&parts))),
        );
    }

    if cli.dry_run {
        if !cli.json {
            print_dry_run(&card, cli.verbose);
        }
        return ExitCode::from(EXIT_DONE);
    }

    if !cli.yes && card.nothing_to_erase() {
        print_lines(Stream::Stderr, &card.nothing_to_erase_lines());
        return ExitCode::from(EXIT_DONE);
    }
    // from here a signal is recorded instead of killing the process: at the question and before the
    // first change it ends the run with nothing erased.
    let _interrupts = match start_interrupt_guard() {
        Ok(guard) => guard,
        Err(code) => return code,
    };
    if !cli.yes {
        if let Err(reason) = confirm_card(&card, cli.verbose) {
            return reason.stop();
        }
    } else if !cli.quiet {
        // -y skips the question, never the card: it records what the run was based on. the screen
        // is the dry run's; the erase still runs, so the document and the log keep what it kept.
        let lines = if card.nothing_to_erase() {
            card.nothing_to_erase_lines()
        } else {
            let mut lines = card.lines(Mode::NoQuestion);
            if cli.verbose {
                lines.push(Line::Blank);
                lines.extend(card.depth());
            }
            lines
        };
        print_lines(Stream::Stderr, &lines);
    }
    if erase::interrupted() {
        return NotConfirmed::Interrupted.stop();
    }

    let start = log::Start {
        mode: document::Mode::Erase.as_str(),
        read_back: cli.read_back,
        paths,
        volume: None,
    };
    let log_file = match &cli.log {
        Some(log_path) => match open_log(log_path, &start, |log| {
            log.check_open_location(
                paths,
                #[cfg(unix)]
                &selected,
            )
        }) {
            Ok(log) => Some(log),
            Err(code) => return code,
        },
        None => None,
    };
    let mut failed = false;
    let mut erased = 0;
    let mut kept = 0;
    for (index, path) in paths.iter().enumerate() {
        if log_file.as_ref().is_some_and(|log| log.failed()) {
            log_stopped_run();
            break;
        }
        if erase::interrupted() {
            return interrupted_before(index, path);
        }
        // the target's record goes before its entries.
        if let Some(log) = &log_file
            && let Some(target) = planned.get(index)
        {
            log.target(target);
            if log.failed() {
                // before the first target nothing has changed yet, so the run stops like a log
                // that could not be created (exit code 1).
                if index == 0 {
                    crate::ui::print_error(&refusal::during("the log could not be written"));
                    return stopped();
                }
                log_stopped_run();
                break;
            }
        }
        if cli.verbose {
            crate::ui::message!(info, "erasing {} (1 pass)", shown(path));
        }
        erase::take_changed();
        erase::take_tally();
        let errors_before = document::error_count();
        #[cfg(unix)]
        let result = erase::erase_selected(
            path,
            &selected[index],
            opts,
            &cli.exclude,
            log_file.as_deref(),
        );
        #[cfg(not(unix))]
        let result = erase::erase_path(path, opts, &cli.exclude, log_file.as_deref());
        let changed = erase::take_changed();
        // a target that an interrupt stopped before any change keeps a null result.
        let untouched = !changed
            && result
                .as_ref()
                .is_err_and(|err| err.kind() == std::io::ErrorKind::Interrupted);
        // the error is recorded before the result, so a named file whose read-back differed is
        // counted as a mismatch like an entry of a tree.
        let failure = match &result {
            Err(err) if err.kind() != std::io::ErrorKind::Interrupted => {
                let text = format!("{}: {}", shown(path), crate::ui::error_reason(err));
                // the entries of a tree name their own errors; a target without them gets this one.
                if document::error_count() == errors_before {
                    document::error(Code::of_io(err, Code::Io), Some(path), &text);
                }
                Some(text)
            }
            _ => None,
        };
        if !untouched {
            record_result(index, cli.read_back, errors_before);
        }
        match &result {
            Ok(false) => erased += 1,
            Ok(true) => kept += 1,
            Err(_) => {}
        }
        if let Err(err) = result
            && err.kind() == std::io::ErrorKind::Interrupted
        {
            // an interrupt in the hard-link inventory or before the first entry left this path as
            // it was.
            if !changed {
                return interrupted_before(index, path);
            }
            let text = if std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir()) {
                format!(
                    "interrupted: {}: an entry may be partly overwritten, the rest was kept",
                    shown(path)
                )
            } else {
                format!(
                    "interrupted: {}: {err}",
                    shown(path),
                    err = crate::ui::error_reason(&err)
                )
            };
            crate::ui::failure!("{text}");
            document::error(Code::Interrupted, Some(path), text);
            document::interrupted();
            return ExitCode::from(EXIT_INCOMPLETE);
        }
        if let Some(text) = failure {
            crate::ui::print_error(&refusal::during(text));
            failed = true;
        }
    }

    // a line that could not be written leaves its object erased without a line: that is not a success.
    let failed = failed || log_file.as_ref().is_some_and(|log| log.failed());
    crate::ui::result(paths, erased, kept, failed, cli.quiet, false);
    leftovers(&card, cli.quiet && cli.yes);
    if failed {
        ExitCode::from(EXIT_INCOMPLETE)
    } else {
        ExitCode::from(EXIT_DONE)
    }
}

/// a log record failed after an earlier target was erased.
fn log_stopped_run() {
    crate::ui::print_error(&refusal::during(
        "the log could not be written: the remaining paths were not erased",
    ));
}

/// the json result of the target at `index`, from what its erase counted. with read-back, a file
/// kept because its bytes differed is one of the errors this target recorded.
fn record_result(index: usize, read_back: bool, errors_before: usize) {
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
}

/// ends the run after an interrupt that came before anything in `paths[index]` was changed: with
/// nothing erased yet it ends like a question that was not confirmed (exit code 3), otherwise this
/// and the later paths are not erased (exit code 4).
fn interrupted_before(index: usize, path: &Path) -> ExitCode {
    if index == 0 {
        return NotConfirmed::Interrupted.stop();
    }
    let text = format!(
        "interrupted: {}: not erased, the remaining paths were skipped",
        shown(path)
    );
    crate::ui::failure!("{text}");
    document::error(Code::Interrupted, Some(path), text);
    document::interrupted();
    ExitCode::from(EXIT_INCOMPLETE)
}

/// routes ctrl+c, sigterm and sighup to the interrupt flag from the question to the end of the erase.
pub fn start_interrupt_guard() -> Result<erase::InterruptGuard, ExitCode> {
    erase::InterruptGuard::install().map_err(|err| {
        fail(
            Code::Io,
            None,
            format!("could not install the interrupt handler: {err}"),
        );
        ExitCode::from(EXIT_STOPPED)
    })
}

/// creates the `--log` file once the erase is confirmed. the note comes first: the log holds names.
/// the location is checked again once the file exists, then the `start` record is written; if
/// either fails, the new file is removed and nothing was changed (exit code 1). the log stays open
/// for the `end` record that `log::finish` writes.
pub fn open_log(
    path: &Path,
    start: &log::Start<'_>,
    check_location: impl FnOnce(&log::Log) -> Result<(), Refusal>,
) -> Result<Rc<log::Log>, ExitCode> {
    if cfg!(unix) {
        crate::ui::message!(
            warning,
            "note: the log contains file names; it is created with mode 0600"
        );
    }
    let created = log::Log::create(path).map_err(|err| {
        fail(
            Code::LogCreateFailed,
            Some(path),
            format!("{}: could not create the log: {err}", shown(path)),
        );
        ExitCode::from(EXIT_STOPPED)
    })?;
    if let Err(err) = check_location(&created) {
        if created.discard().is_err() {
            fail(
                Code::Io,
                Some(path),
                format!("{}: could not remove the log", shown(path)),
            );
        }
        fail(err.code, Some(path), &err);
        return Err(ExitCode::from(EXIT_STOPPED));
    }
    if let Err(err) = created.start(start) {
        let removed = if created.discard().is_ok() {
            ""
        } else {
            "; the file is left in place"
        };
        fail(
            Code::LogCreateFailed,
            Some(path),
            format!(
                "{}: could not write the log: {err}{removed}",
                crate::ui::shown(path),
                err = crate::ui::error_reason(&err)
            ),
        );
        return Err(ExitCode::from(EXIT_STOPPED));
    }
    let created = Rc::new(created);
    log::keep_open(Rc::clone(&created));
    Ok(created)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn failed_signal_query_returns_invalid_before_installing_a_handler() {
        let result =
            crate::fault::with_failure("sigaction_query", 1, libc::EIO, start_interrupt_guard);
        assert_eq!(result.err(), Some(ExitCode::from(EXIT_STOPPED)));
    }

    #[test]
    fn failed_log_open_returns_invalid_before_checking_its_location() {
        let dir = tempfile::tempdir().unwrap();
        let log_path = dir.path().join("erase.log");
        #[cfg(unix)]
        let denied = libc::EACCES;
        #[cfg(windows)]
        let denied = windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED as i32;
        let result = crate::fault::with_failure("open", 1, denied, || {
            open_log(&log_path, &start(&[]), |_| {
                panic!("a failed open has no location")
            })
        });

        assert_eq!(result.err(), Some(ExitCode::from(EXIT_STOPPED)));
        assert!(!log_path.exists());
    }

    #[test]
    fn open_log_removes_only_the_log_whose_location_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        std::fs::create_dir(&target).unwrap();
        let log_path = target.join("erase.log");
        let sentinel = target.join("keep");
        std::fs::write(&sentinel, b"keep this file").unwrap();
        #[cfg(unix)]
        let selected = [erase::Selected::open(&target).unwrap()];

        let check = |created: &log::Log| {
            created.check_open_location(
                std::slice::from_ref(&target),
                #[cfg(unix)]
                &selected,
            )
        };
        let mut rechecked = false;
        let targets = [target.clone()];
        let result = open_log(&log_path, &start(&targets), |created| {
            rechecked = true;
            assert!(log_path.is_file());
            let error = check(created).unwrap_err();
            assert!(
                error.text.contains("the log would be erased with"),
                "{error}"
            );
            assert_eq!(error.code, Code::LogInsideTarget);
            Err(error)
        });

        assert_eq!(result.err(), Some(ExitCode::from(EXIT_STOPPED)));
        assert!(rechecked);
        assert!(!log_path.exists());
        let accepted = dir.path().join("erase.log");
        drop(open_log(&accepted, &start(&targets), check).unwrap());
        assert!(accepted.is_file());
        assert_eq!(std::fs::read(&sentinel).unwrap(), b"keep this file");
        // the accepted log starts with its `start` record, and nothing else is written yet.
        let text = std::fs::read_to_string(&accepted).unwrap();
        assert_eq!(text.lines().count(), 1, "{text}");
        assert!(text.starts_with("{\"schema_version\":2,\"type\":\"start\","));
    }

    #[test]
    fn a_log_that_cannot_take_its_start_record_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let log_path = dir.path().join("erase.log");
        // the first write of the new file fails, the way a full disk does.
        let result = crate::fault::with_failure("log_write", 1, disk_full(), || {
            open_log(&log_path, &start(&[]), |_| Ok(()))
        });

        assert_eq!(result.err(), Some(ExitCode::from(EXIT_STOPPED)));
        assert!(!log_path.exists());
    }

    fn start(paths: &[PathBuf]) -> log::Start<'_> {
        log::Start {
            mode: "erase",
            read_back: false,
            paths,
            volume: None,
        }
    }

    #[cfg(unix)]
    fn disk_full() -> i32 {
        libc::ENOSPC
    }

    #[cfg(windows)]
    fn disk_full() -> i32 {
        windows_sys::Win32::Foundation::ERROR_DISK_FULL as i32
    }
}
