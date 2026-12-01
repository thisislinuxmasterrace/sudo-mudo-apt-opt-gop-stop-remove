//! the two runs: erase of paths and `--wipe-free` (`free_space`), from validation to the exit code.

mod free_space;

pub use free_space::run_wipe_free;

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::assessment::known_copies;
use crate::assessment::report::TargetReport;
use crate::cli::Cli;
use crate::confirm::{NotConfirmed, confirm, strict_paths};
use crate::document::{self, Code, Refusal};
use crate::{
    EXIT_DONE, EXIT_INCOMPLETE, EXIT_STOPPED, NAME, device, erase, explain, log, preview, safety,
    storage,
};

/// prints a refusal or a failure as `<name>: <text>` and records it for the json document.
pub(crate) fn fail(code: Code, path: Option<&Path>, text: impl fmt::Display) {
    let text = crate::ui::error_reason(&text);
    crate::ui::failure!("{NAME}: {text}");
    document::error(code, path, text);
}

/// a mount point given as a target is refused up front; inside a tree the erase skips it instead.
/// unix only: `is_target_boundary` opens the parent directory, which windows does not allow, so on
/// windows it would refuse every target.
#[cfg(unix)]
fn target_is_mount_point(path: &Path) -> bool {
    match preview::is_target_boundary(path) {
        Ok(false) => false,
        Ok(true) => {
            fail(
                Code::MountPoint,
                Some(path),
                format!(
                    "{}: is a mount point or on another filesystem, refusing to erase it",
                    crate::ui::shown(path)
                ),
            );
            true
        }
        Err(err) => {
            fail(
                Code::of_io(&err, Code::Io),
                Some(path),
                format!("{}: {err}", crate::ui::shown(path)),
            );
            true
        }
    }
}

#[cfg(not(unix))]
fn target_is_mount_point(_path: &Path) -> bool {
    false
}

/// the document's targets, from the counts of each target's walk, one read of its facts and one
/// copies pass over all of them, so each repository keeps one git time budget for the run.
fn document_targets(paths: &[PathBuf], parts: &[preview::Summary]) -> Vec<document::Target> {
    let mut copies = known_copies::Pass::default();
    paths
        .iter()
        .zip(parts)
        .map(|(path, summary)| {
            let facts = crate::assessment::target::observe(path);
            let known = copies.find(path, facts.kind, summary);
            let report = TargetReport::from_facts(
                path,
                facts,
                summary,
                known.found(),
                known.could_not_check.clone(),
            );
            document::Target::erase(&report, summary, &known)
        })
        .collect()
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

    // validate every path before touching any file: one bad path aborts the whole run.
    let mut invalid = false;
    for path in paths {
        match safety::validate_target(path, cli.recursive, cli.allow_protected) {
            Ok(protected) => {
                if protected {
                    crate::ui::message!(
                        flag_warning,
                        "{NAME}: warning: {}: protected system path, erasing it because --i-know-what-i-am-doing was given",
                        crate::ui::shown(path)
                    );
                }
                if let Err(err) = erase::validate_hard_link(path, cli.allow_protected) {
                    fail(Code::HardLink, Some(path), err);
                    invalid = true;
                }
                if target_is_mount_point(path) {
                    invalid = true;
                }
            }
            Err(err) => {
                fail(err.code, Some(path), &err);
                if err.code == Code::NotFound && cli.number_after_n.as_deref() == Some(path) {
                    crate::ui::error_note(crate::cli::N_NOTE);
                }
                invalid = true;
            }
        }
    }
    if invalid {
        return ExitCode::from(EXIT_STOPPED);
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
                    fail(
                        Code::of_io(&err, Code::Io),
                        Some(path),
                        format!("could not retain selected paths: {err}"),
                    );
                    return ExitCode::from(EXIT_STOPPED);
                }
            }
        }
        selected
    };
    if let Some(log_path) = &cli.log
        && !cli.dry_run
        && let Err(err) = log::check_path(log_path, paths)
    {
        fail(err.code, Some(log_path), &err);
        return ExitCode::from(EXIT_STOPPED);
    }

    // the volume probes run while the warnings are read and the tree is counted, and are joined
    // below before anything is printed or written.
    let probes = crate::probes::start(paths);

    // warnings about these paths are always shown; the general notes below are left out by `-q -f`.
    let mut warnings: Vec<_> = storage::warnings(paths)
        .into_iter()
        .map(|warning| format!("warning: {warning}"))
        .collect();

    // counting walks the whole tree, so it only happens when someone is going to read it: the
    // question, a dry run or the json document. only the advice shows the assessment of each entry.
    let counted = if cli.dry_run || !cli.yes || cli.json {
        Some(preview::summarize(
            paths,
            cli.recursive,
            &cli.exclude,
            cli.allow_protected,
            cli.explain,
        ))
    } else {
        None
    };
    probes.join();
    // the preview walk counts flagged files; a `-f` run without it counts them during the erase.
    if let Some(parts) = &counted {
        let flagged: Vec<_> = paths
            .iter()
            .zip(parts)
            .map(|(path, part)| (path.as_path(), part.placeholders))
            .collect();
        warnings.extend(
            storage::placeholder_warning(storage::placeholder_kind(), &flagged)
                .map(|warning| format!("warning: {warning}")),
        );
    }
    let total = counted.as_deref().map(preview::total);
    if cli.json
        && let (Some(parts), Some(total)) = (&counted, &total)
    {
        document::set_targets(
            document_targets(paths, parts),
            Some(document::Totals::of(paths.len(), total)),
        );
    }
    let summary = total.as_ref().map_or_else(Vec::new, |total| total.lines(1));

    if cli.dry_run {
        for warning in &warnings {
            crate::ui::message!(warning, "{warning}");
        }
        if cli.log.is_some() {
            crate::ui::message!(warning, "note: --log is not written by --dry-run");
        }
        if cli.json {
            return ExitCode::from(EXIT_DONE);
        }
        crate::ui::section("dry run: would erase", false);
        for path in paths {
            crate::ui::stdout_line(format_args!("  {}", crate::ui::shown(path)));
        }
        crate::ui::section("summary", false);
        for line in &summary {
            crate::ui::stdout_line(format_args!("  {line}"));
        }
        if cli.explain
            && let Some(total) = &total
        {
            crate::ui::section("advice", false);
            let targets = explain::Targets {
                paths,
                recursive: cli.recursive,
                excludes: &cli.exclude,
            };
            for line in explain::lines(&targets, &total.assessments) {
                crate::ui::stdout_line(format_args!("{line}"));
            }
        }
        return ExitCode::from(EXIT_DONE);
    }

    if erase::running_as_root()
        && !cli.allow_protected
        && total.as_ref().is_some_and(|total| total.hard_linked > 0)
    {
        warnings.push(
            "note: under root, hard-linked files are refused unless every name is inside the same erased tree; --i-know-what-i-am-doing allows other links"
        .to_owned());
    }
    let mut notes = warnings.clone();
    notes.push("note: overwriting is best effort: ssds, snapshots, copy-on-write filesystems and backups can keep old data. see --explain.".to_owned());
    if cli.read_back {
        notes.push(
            "note: --read-back checks the new contents, not whether old copies are gone".to_owned(),
        );
    }
    let strict = match &counted {
        Some(parts) if cli.recursive => strict_paths(paths, parts),
        _ => Vec::new(),
    };
    // from here a signal is recorded instead of killing the process: at the question and before the
    // first change it ends the run with nothing erased.
    let _interrupts = match start_interrupt_guard() {
        Ok(guard) => guard,
        Err(code) => return code,
    };
    if cli.yes {
        crate::ui::risks(if cli.quiet { &warnings } else { &notes }, false);
    } else if let Err(reason) = confirm(paths, &summary, &strict, &notes) {
        return reason.stop();
    }
    if erase::interrupted() {
        return NotConfirmed::Interrupted.stop();
    }

    let log_file = match &cli.log {
        Some(log_path) => match open_log(log_path, |log| {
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
    let mut flagged: Vec<(&Path, u64)> = Vec::new();
    for (index, path) in paths.iter().enumerate() {
        if log_file.as_ref().is_some_and(|log| log.failed()) {
            crate::ui::failure!(
                "{NAME}: the log could not be written: the remaining paths were not erased"
            );
            break;
        }
        if erase::interrupted() {
            return interrupted_before(index, path, counted.is_none(), &flagged);
        }
        if cli.verbose {
            crate::ui::message!(info, "erasing {} (1 pass)", crate::ui::shown(path));
        }
        erase::take_placeholders();
        erase::take_changed();
        erase::take_tally();
        let errors_before = document::error_count();
        #[cfg(unix)]
        let result = erase::erase_selected(
            path,
            &selected[index],
            opts,
            &cli.exclude,
            log_file.as_ref(),
        );
        #[cfg(not(unix))]
        let result = erase::erase_path(path, opts, &cli.exclude, log_file.as_ref());
        let changed = erase::take_changed();
        flagged.push((path, erase::take_placeholders()));
        // a target that an interrupt stopped before any change keeps a null result.
        let untouched = !changed
            && result
                .as_ref()
                .is_err_and(|err| err.kind() == std::io::ErrorKind::Interrupted);
        // the error is recorded before the result, so a named file whose read-back differed is
        // counted as a mismatch like an entry of a tree.
        let failure = match &result {
            Err(err) if err.kind() != std::io::ErrorKind::Interrupted => {
                let text = format!(
                    "{NAME}: {}: {err}",
                    crate::ui::shown(path),
                    err = crate::ui::error_reason(err)
                );
                // the entries of a tree name their own errors; a target without them gets this one.
                if document::error_count() == errors_before {
                    let message = text.strip_prefix(&format!("{NAME}: ")).unwrap_or(&text);
                    document::error(Code::of_io(err, Code::Io), Some(path), message);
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
                return interrupted_before(index, path, counted.is_none(), &flagged);
            }
            if counted.is_none() {
                warn_erased_placeholders(&flagged);
            }
            let text = if std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir()) {
                format!(
                    "interrupted: {}: an entry may be partly overwritten, the rest was kept",
                    crate::ui::shown(path)
                )
            } else {
                format!(
                    "interrupted: {}: {err}",
                    crate::ui::shown(path),
                    err = crate::ui::error_reason(&err)
                )
            };
            crate::ui::failure!("{text}");
            document::error(Code::Interrupted, Some(path), text);
            document::interrupted();
            return ExitCode::from(EXIT_INCOMPLETE);
        }
        if let Some(text) = failure {
            crate::ui::failure!("{text}");
            failed = true;
        }
    }

    // a line that could not be written leaves its object erased without a line: that is not a success.
    let failed = failed || log_file.as_ref().is_some_and(|log| log.failed());
    if counted.is_none() {
        warn_erased_placeholders(&flagged);
    }
    crate::ui::result(paths, erased, kept, failed, cli.quiet, !cli.yes);
    if failed {
        ExitCode::from(EXIT_INCOMPLETE)
    } else {
        ExitCode::from(EXIT_DONE)
    }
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
fn interrupted_before(
    index: usize,
    path: &Path,
    unpreviewed: bool,
    flagged: &[(&Path, u64)],
) -> ExitCode {
    if index == 0 {
        return NotConfirmed::Interrupted.stop();
    }
    if unpreviewed {
        warn_erased_placeholders(flagged);
    }
    let text = format!(
        "interrupted: {}: not erased, the remaining paths were skipped",
        crate::ui::shown(path)
    );
    crate::ui::failure!("{text}");
    document::error(Code::Interrupted, Some(path), text);
    document::interrupted();
    ExitCode::from(EXIT_INCOMPLETE)
}

/// without a preview, flagged files are only known after the erase. one line for the whole run, shown
/// with -q like the other path warnings, and named like the other warnings printed after work starts.
fn warn_erased_placeholders(flagged: &[(&Path, u64)]) {
    if let Some(warning) = storage::placeholder_warning(storage::placeholder_kind(), flagged) {
        crate::ui::message!(warning, "{NAME}: warning: {warning}");
    }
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
/// the location is checked again once the file exists; if the check fails, the new file is removed.
pub fn open_log(
    path: &Path,
    check_location: impl FnOnce(&log::Log) -> Result<(), Refusal>,
) -> Result<log::Log, ExitCode> {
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
            format!(
                "{}: could not create the log: {err}",
                crate::ui::shown(path)
            ),
        );
        ExitCode::from(EXIT_STOPPED)
    })?;
    if let Err(err) = check_location(&created) {
        if created.discard().is_err() {
            fail(
                Code::Io,
                Some(path),
                format!("{}: could not remove the log", crate::ui::shown(path)),
            );
        }
        fail(err.code, Some(path), &err);
        return Err(ExitCode::from(EXIT_STOPPED));
    }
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
            open_log(&log_path, |_| panic!("a failed open has no location"))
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
        let result = open_log(&log_path, |created| {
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
        drop(open_log(&accepted, check).unwrap());
        assert!(accepted.is_file());
        assert_eq!(std::fs::read(&sentinel).unwrap(), b"keep this file");
    }
}
