//! the two runs: erase of paths and `--wipe-free`, from validation to the exit code.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::cli::Cli;
use crate::confirm::{NotConfirmed, confirm, confirm_wipe, strict_paths};
use crate::{
    EXIT_DONE, EXIT_INCOMPLETE, EXIT_STOPPED, NAME, device, erase, explain, log, preview, safety,
    storage, wipe,
};

/// a mount point given as a target is refused up front; inside a tree the erase skips it instead.
/// unix only: `is_target_boundary` opens the parent directory, which windows does not allow, so on
/// windows it would refuse every target.
#[cfg(unix)]
fn target_is_mount_point(path: &Path) -> bool {
    match preview::is_target_boundary(path) {
        Ok(false) => false,
        Ok(true) => {
            crate::ui::failure!(
                "{NAME}: {}: is a mount point or on another filesystem, refusing to erase it",
                crate::ui::shown(path)
            );
            true
        }
        Err(err) => {
            crate::ui::failure!(
                "{NAME}: {}: {err}",
                crate::ui::shown(path),
                err = crate::ui::error_reason(&err)
            );
            true
        }
    }
}

#[cfg(not(unix))]
fn target_is_mount_point(_path: &Path) -> bool {
    false
}

pub fn run_erase(paths: &[PathBuf], cli: &Cli, opts: &erase::Options) -> ExitCode {
    match device::is_device_run(paths) {
        Ok(true) => {
            return device::run(paths, cli, opts);
        }
        Ok(false) => {}
        Err(err) => {
            crate::ui::failure!("{NAME}: {err}", err = crate::ui::error_reason(&err));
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
                        warning,
                        "{NAME}: warning: {}: protected system path, erasing it because --i-know-what-i-am-doing was given",
                        crate::ui::shown(path)
                    );
                }
                if let Err(err) = erase::validate_hard_link(path, cli.allow_protected) {
                    crate::ui::failure!("{NAME}: {err}", err = crate::ui::error_reason(&err));
                    invalid = true;
                }
                if target_is_mount_point(path) {
                    invalid = true;
                }
            }
            Err(err) => {
                crate::ui::failure!("{NAME}: {err}", err = crate::ui::error_reason(&err));
                invalid = true;
            }
        }
    }
    if invalid {
        return ExitCode::from(EXIT_STOPPED);
    }
    #[cfg(unix)]
    let selected = match paths
        .iter()
        .map(|path| {
            let selected = erase::Selected::open(path)?;
            selected.check(cli.recursive, cli.allow_protected)?;
            Ok(selected)
        })
        .collect::<std::io::Result<Vec<_>>>()
    {
        Ok(selected) => selected,
        Err(err) => {
            crate::ui::failure!(
                "{NAME}: could not retain selected paths: {err}",
                err = crate::ui::error_reason(&err)
            );
            return ExitCode::from(EXIT_STOPPED);
        }
    };
    if let Some(log_path) = &cli.log
        && !cli.dry_run
        && let Err(err) = log::check_path(log_path, paths)
    {
        crate::ui::failure!("{NAME}: {err}", err = crate::ui::error_reason(&err));
        return ExitCode::from(EXIT_STOPPED);
    }

    // only json, explain and a written log show the volume facts, so only they start the slower
    // probes. a dry run never writes the log.
    #[cfg(any(target_os = "macos", windows))]
    storage::facts::set_volume_details(
        cli.json || cli.explain || (cli.log.is_some() && !cli.dry_run),
    );

    // warnings about these paths are always shown; the general notes below are left out by `-q -f`.
    let mut warnings: Vec<_> = storage::warnings(paths)
        .into_iter()
        .map(|warning| format!("warning: {warning}"))
        .collect();

    // counting walks the whole tree, so it only happens when someone is going to read it. only the
    // json and the advice show the assessment of each entry.
    let counted = if cli.dry_run || !cli.force {
        Some(preview::summarize(
            paths,
            cli.recursive,
            &cli.exclude,
            cli.allow_protected,
            cli.json || cli.explain,
        ))
    } else {
        None
    };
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
    let summary = total
        .as_ref()
        .map_or_else(Vec::new, |total| total.lines(cli.passes));

    if cli.dry_run {
        for warning in &warnings {
            crate::ui::message!(warning, "{warning}");
        }
        if cli.log.is_some() {
            crate::ui::message!(warning, "note: --log is not written by --dry-run");
        }
        if let Some(total) = total.as_ref().filter(|_| cli.json) {
            println!("{}", preview::to_json(paths, cli.passes, total));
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
    if cli.verify {
        notes.push(
            "note: --verify checks the new contents, not whether old copies are gone".to_owned(),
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
    if cli.force {
        crate::ui::risks(if cli.quiet { &warnings } else { &notes }, false);
    } else if let Err(reason) = confirm(paths, &summary, &strict, &notes) {
        return reason.stop();
    }
    if erase::interrupted() {
        return NotConfirmed::Interrupted.stop();
    }

    let log_file = match &cli.log {
        Some(log_path) => match open_log(log_path, cli.passes, |log| {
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
    // with -f there was no preview: read the volume facts for the log now, before the first write,
    // so the probes never run between writes. after a preview they are already cached.
    #[cfg(any(target_os = "macos", windows))]
    if log_file.is_some() {
        for path in paths {
            storage::facts::warm_up(path);
        }
    }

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
            crate::ui::message!(
                info,
                "erasing {} ({})",
                crate::ui::shown(path),
                crate::ui::count(cli.passes.into(), "pass", "passes")
            );
        }
        erase::take_placeholders();
        erase::take_changed();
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
        match &result {
            Ok(false) => erased += 1,
            Ok(true) => kept += 1,
            Err(_) => {}
        }
        if let Err(err) = result {
            if err.kind() == std::io::ErrorKind::Interrupted {
                // an interrupt in the hard-link inventory or before the first entry left this path
                // as it was.
                if !changed {
                    return interrupted_before(index, path, counted.is_none(), &flagged);
                }
                if counted.is_none() {
                    warn_erased_placeholders(&flagged);
                }
                if std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir()) {
                    crate::ui::failure!(
                        "interrupted: {}: an entry may be partly overwritten, the rest was kept",
                        crate::ui::shown(path)
                    );
                } else {
                    crate::ui::failure!(
                        "interrupted: {}: {err}",
                        crate::ui::shown(path),
                        err = crate::ui::error_reason(&err)
                    );
                }
                return ExitCode::from(EXIT_INCOMPLETE);
            }
            crate::ui::failure!(
                "{NAME}: {}: {err}",
                crate::ui::shown(path),
                err = crate::ui::error_reason(&err)
            );
            failed = true;
        }
    }

    // a line that could not be written leaves its object erased without a line: that is not a success.
    let failed = failed || log_file.as_ref().is_some_and(|log| log.failed());
    if counted.is_none() {
        warn_erased_placeholders(&flagged);
    }
    crate::ui::result(paths, erased, kept, failed, cli.quiet, !cli.force);
    if failed {
        ExitCode::from(EXIT_INCOMPLETE)
    } else {
        ExitCode::from(EXIT_DONE)
    }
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
    crate::ui::failure!(
        "interrupted: {}: not erased, the remaining paths were skipped",
        crate::ui::shown(path)
    );
    ExitCode::from(EXIT_INCOMPLETE)
}

/// without a preview, flagged files are only known after the erase. one line for the whole run, shown
/// with -q like the other path warnings, and named like the other warnings printed after work starts.
fn warn_erased_placeholders(flagged: &[(&Path, u64)]) {
    if let Some(warning) = storage::placeholder_warning(storage::placeholder_kind(), flagged) {
        crate::ui::message!(warning, "{NAME}: warning: {warning}");
    }
}

pub fn run_wipe_free(dir: &Path, cli: &Cli, opts: &erase::Options) -> ExitCode {
    let selected = match wipe::Directory::open(dir, cli.allow_protected) {
        Ok(selected) => selected,
        Err(err) => {
            crate::ui::failure!(
                "{NAME}: {}: {err}",
                crate::ui::shown(dir),
                err = crate::ui::error_reason(&err)
            );
            return ExitCode::from(EXIT_STOPPED);
        }
    };
    if selected.is_protected() {
        crate::ui::message!(
            warning,
            "{NAME}: warning: {}: protected system path, filling it because --i-know-what-i-am-doing was given",
            crate::ui::shown(dir)
        );
    }

    // warnings describe the filesystem that gets filled, so a link is resolved first.
    let filled = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    for warning in storage::warnings(std::slice::from_ref(&filled)) {
        crate::ui::message!(warning, "{NAME}: warning: {warning}");
    }

    // only --explain reads the volume facts; it is always a dry run, so nothing below writes.
    let advice = cli.explain.then(|| wipe_advice(&selected, &filled));
    let free = match &advice {
        Some((free, _)) => *free,
        None => selected.free_bytes(),
    };
    let space = space_lines(free);

    if cli.dry_run {
        crate::ui::section("dry run: would fill the free space of", false);
        crate::ui::stdout_line(format_args!("  {}", crate::ui::shown(dir)));
        crate::ui::section("summary", false);
        for line in &space {
            crate::ui::stdout_line(format_args!("  {line}"));
        }
        crate::ui::stdout_line(format_args!(
            "  {}",
            crate::ui::count(cli.passes.into(), "pass", "passes")
        ));
        if let Some((_, lines)) = &advice {
            crate::ui::section("advice", false);
            for line in lines {
                crate::ui::stdout_line(format_args!("{line}"));
            }
        }
        return ExitCode::from(EXIT_DONE);
    }

    // installed before the question, like for an erase.
    let _interrupts = match start_interrupt_guard() {
        Ok(guard) => guard,
        Err(code) => return code,
    };
    if !cli.force
        && let Err(reason) = confirm_wipe(dir, cli.passes, &space)
    {
        return reason.stop();
    }
    if erase::interrupted() {
        return NotConfirmed::Interrupted.stop();
    }

    match wipe::wipe_selected(&selected, opts) {
        Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {
            crate::ui::failure!(
                "interrupted: {}: free space was partly wiped, the temporary files are removed",
                crate::ui::shown(dir)
            );
            ExitCode::from(EXIT_INCOMPLETE)
        }
        Ok(outcome) if outcome.exceeded_pass.is_some() => {
            crate::ui::failure!(
                "{NAME}: {}: free space may not be wiped, the temporary files are removed",
                crate::ui::shown(dir)
            );
            ExitCode::from(EXIT_INCOMPLETE)
        }
        Ok(outcome) if outcome.written == 0 => {
            crate::ui::failure!(
                "{NAME}: {}: no free space was written, nothing was wiped (the volume has no free blocks left)",
                crate::ui::shown(dir)
            );
            ExitCode::from(EXIT_INCOMPLETE)
        }
        Ok(outcome) => {
            let written = outcome.written;
            if !cli.force {
                crate::ui::section("result", true);
            }
            crate::ui::message!(
                success,
                "free space of {} erased ({} written)",
                crate::ui::shown(dir),
                preview::human_bytes(written)
            );
            ExitCode::from(EXIT_DONE)
        }
        Err(err) => {
            crate::ui::failure!(
                "{NAME}: {}: {err}",
                crate::ui::shown(dir),
                err = crate::ui::error_reason(&err)
            );
            ExitCode::from(EXIT_INCOMPLETE)
        }
    }
}

/// the free space and the advice for `--explain --wipe-free`, from one observation of the retained
/// directory. `filled` is the resolved path, because the fill follows a link.
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn wipe_advice(selected: &wipe::Directory, filled: &Path) -> (Option<u64>, Vec<String>) {
    let facts = wipe::facts::inspect(selected);
    (facts.free_bytes, explain::wipe_lines(filled, &facts))
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn wipe_advice(selected: &wipe::Directory, _filled: &Path) -> (Option<u64>, Vec<String>) {
    (selected.free_bytes(), Vec::new())
}

/// routes ctrl+c, sigterm and sighup to the interrupt flag from the question to the end of the erase.
pub fn start_interrupt_guard() -> Result<erase::InterruptGuard, ExitCode> {
    erase::InterruptGuard::install().map_err(|err| {
        crate::ui::failure!(
            "{NAME}: could not install the interrupt handler: {err}",
            err = crate::ui::error_reason(&err)
        );
        ExitCode::from(EXIT_STOPPED)
    })
}

/// creates the `--log` file once the erase is confirmed. the note comes first: the log holds names.
/// the location is checked again once the file exists; if the check fails, the new file is removed.
pub fn open_log(
    path: &Path,
    passes: u32,
    check_location: impl FnOnce(&log::Log) -> Result<(), String>,
) -> Result<log::Log, ExitCode> {
    if cfg!(unix) {
        crate::ui::message!(
            warning,
            "note: the log contains file names; it is created with mode 0600"
        );
    }
    let created = log::Log::create(path, passes).map_err(|err| {
        crate::ui::failure!(
            "{NAME}: {}: could not create the log: {err}",
            crate::ui::shown(path),
            err = crate::ui::error_reason(&err)
        );
        ExitCode::from(EXIT_STOPPED)
    })?;
    if let Err(err) = check_location(&created) {
        if created.discard().is_err() {
            crate::ui::failure!(
                "{NAME}: {}: could not remove the log",
                crate::ui::shown(path)
            );
        }
        crate::ui::failure!("{NAME}: {err}", err = crate::ui::error_reason(&err));
        return Err(ExitCode::from(EXIT_STOPPED));
    }
    Ok(created)
}

/// the space a wipe can use on this volume, for the dry run and the prompt. the run is root, so
/// the figure includes the blocks reserved for root.
fn space_lines(free_bytes: Option<u64>) -> Vec<String> {
    match free_bytes {
        Some(0) => vec!["free space: none, a wipe would write nothing".to_owned()],
        Some(bytes) => {
            let label = if cfg!(unix) {
                "free space (including blocks reserved for root)"
            } else {
                "free space"
            };
            vec![format!("{label}: {}", preview::human_bytes(bytes))]
        }
        None => vec!["free space: unknown".to_owned()],
    }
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
            open_log(&log_path, 1, |_| panic!("a failed open has no location"))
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
        let result = open_log(&log_path, 1, |created| {
            rechecked = true;
            assert!(log_path.is_file());
            let error = check(created).unwrap_err();
            assert!(error.contains("the log would be erased with"), "{error}");
            Err(error)
        });

        assert_eq!(result.err(), Some(ExitCode::from(EXIT_STOPPED)));
        assert!(rechecked);
        assert!(!log_path.exists());
        let accepted = dir.path().join("erase.log");
        drop(open_log(&accepted, 1, check).unwrap());
        assert!(accepted.is_file());
        assert_eq!(std::fs::read(&sentinel).unwrap(), b"keep this file");
    }
}
