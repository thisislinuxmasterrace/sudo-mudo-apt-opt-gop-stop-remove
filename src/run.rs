//! the runs: erase of paths, `free-space` and `check`, from validation to the exit code.

mod check;
mod free_space;
#[cfg(unix)]
mod nested;
pub(crate) mod refusal;
mod screen;
mod summary;
mod targets;

pub use check::run_check;
pub use free_space::run_free_space;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;
use std::time::Duration;

use crate::card::{self, Card, Mode, layout::Line};
use crate::cli::Cli;
use crate::confirm::{NotConfirmed, confirm_card};
use crate::document::{self, Code, Refusal};
use crate::progress::Work;
use crate::ui::error::Error;
use crate::ui::shown;
use crate::ui::stream::{Output, Stream};
use crate::{EXIT_DONE, EXIT_INCOMPLETE, EXIT_STOPPED, device, erase, log, preview, safety};
use screen::{leftovers, print_dry_run, print_lines};
use targets::{End, Outcome, Targets};

/// prints an error of the erase run in the `error:` shape and records it for the json document.
fn refuse(code: Code, path: Option<&Path>, error: &Error) {
    crate::ui::refusal(code, path, error);
}

/// ends a run that changed nothing: after its errors, one line says so.
pub(crate) fn stopped() -> ExitCode {
    crate::ui::message!(plain, "nothing was erased");
    ExitCode::from(EXIT_STOPPED)
}

/// a mount point given as a target is refused up front; inside a tree the erase skips it instead.
fn target_is_mount_point(path: &Path, mounts: &erase::MountTable) -> bool {
    match preview::is_target_boundary_in(path, mounts) {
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
    let mut mounts = erase::MountScan::default();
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
                if target_is_mount_point(path, mounts.current(path)) {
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
        Err(err) => return device::refuse_paths(&err, cli, paths),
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
    #[cfg(unix)]
    let (kept, selected, repeats) = {
        let folded = nested::fold(paths.to_vec(), selected, &cli.exclude);
        folded.print_notes();
        (folded.paths, folded.selected, folded.repeats)
    };
    #[cfg(unix)]
    let paths: &[PathBuf] = &kept;
    if let Some(log_path) = &cli.log
        && !cli.dry_run
        && let Err(err) = log::check_path(log_path, paths)
    {
        refuse(err.code, Some(log_path), &refusal::plain(err.text));
        return stopped();
    }

    // the volume probes run while the tree is counted, and are joined before anything is printed
    // or written. every run counts: the card is printed for the question, a dry run and -y alike.
    // the spinner turns while they and the copies pass run, and goes before the card.
    let checking = crate::progress::checking(opts.quiet);
    let probes = crate::probes::start(paths);
    let parts = preview::summarize(paths, cli.recursive, &cli.exclude, cli.allow_protected);
    probes.join();
    #[cfg(target_os = "linux")]
    let report_cache = crate::storage::mountinfo::cache_reports();
    #[cfg(unix)]
    let real = selected.iter().map(erase::Selected::real);
    #[cfg(not(unix))]
    let real = paths.iter().map(PathBuf::as_path);
    #[cfg(not(unix))]
    let repeats = Vec::new();
    let card = Card::build(
        paths,
        &parts,
        &cli.exclude,
        cli.dry_run && cli.log.is_some(),
        repeats,
    )
    .for_erase(real);
    drop(checking);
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
            let mut lines = card.lines(Mode::or_detailed(Mode::NoQuestion, cli.verbose));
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

    #[cfg(target_os = "linux")]
    drop(report_cache);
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
    // one bar for every target of the run; the result takes its place.
    let bar = crate::progress::start(Work::Erase, Some(card.bytes()), opts.quiet, cli.verbose);
    #[cfg(unix)]
    let removals = card.watch_copies(&selected);
    let outcome = Targets {
        paths,
        cli,
        opts,
        planned: &planned,
        log: log_file.as_deref(),
        #[cfg(unix)]
        selected: &selected,
        #[cfg(unix)]
        removals: &removals,
    }
    .erase();
    let elapsed = bar.finish();
    #[cfg(unix)]
    let card = card.after_erase(&removals);
    conclude(&card, &outcome, elapsed, cli)
}

/// the lines that take the place of the bar, and the exit code.
fn conclude(card: &Card<'_>, outcome: &Outcome, elapsed: Duration, cli: &Cli) -> ExitCode {
    let print = |lines: Vec<Line>| {
        crate::ui::summary(&card::render(&lines, &Output::probe(Stream::Stderr)));
    };
    let entries = card.all_entries();
    let done = outcome.tally.erased + outcome.tally.removed;
    match &outcome.end {
        End::NothingChanged => NotConfirmed::Interrupted.stop(),
        End::LogBeforeStart => {
            crate::ui::print_error(&refusal::during("the log could not be written"));
            stopped()
        }
        End::Interrupted { file } => {
            print(summary::interrupted(entries, done, file.as_deref()));
            ExitCode::from(EXIT_INCOMPLETE)
        }
        End::NotStarted { path } => {
            print(summary::not_started(entries, done, path));
            ExitCode::from(EXIT_INCOMPLETE)
        }
        End::Finished { failed: true } => {
            print(summary::not_finished(
                entries,
                &outcome.tally,
                erase::disk_error_seen(),
            ));
            leftovers(card, cli.quiet && cli.yes, true);
            ExitCode::from(EXIT_INCOMPLETE)
        }
        End::Finished { failed: false } => {
            if !cli.quiet {
                let mut lines = summary::erased(&card.action(), elapsed, entries, &outcome.tally);
                if cli.read_back && outcome.tally.erased > 0 {
                    lines.push(summary::read_back(
                        outcome.tally.erased,
                        crate::verify::REQUESTS_CACHE_DROP,
                    ));
                }
                print_lines(Stream::Stderr, &lines);
            }
            leftovers(card, cli.quiet && cli.yes, false);
            ExitCode::from(EXIT_DONE)
        }
    }
}

/// routes ctrl+c, sigterm and sighup to the interrupt flag from the question to the end of the erase.
pub fn start_interrupt_guard() -> Result<erase::InterruptGuard, ExitCode> {
    erase::InterruptGuard::install().map_err(|err| {
        let text = format!("could not install the interrupt handler: {err}");
        refuse(Code::Io, None, &refusal::plain(text));
        stopped()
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
    let refuse_log = |code, text: String| refuse(code, Some(path), &refusal::plain(text));
    let created = log::Log::create(path).map_err(|err| {
        refuse_log(
            Code::LogCreateFailed,
            format!("{}: could not create the log: {err}", shown(path)),
        );
        stopped()
    })?;
    if let Err(err) = check_location(&created) {
        if created.discard().is_err() {
            refuse_log(
                Code::Io,
                format!("{}: could not remove the log", shown(path)),
            );
        }
        refuse_log(err.code, err.text);
        return Err(stopped());
    }
    if let Err(err) = created.start(start) {
        let removed = if created.discard().is_ok() {
            ""
        } else {
            "; the file is left in place"
        };
        refuse_log(
            Code::LogCreateFailed,
            format!(
                "{}: could not write the log: {err}{removed}",
                shown(path),
                err = crate::ui::error_reason(&err)
            ),
        );
        return Err(stopped());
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
