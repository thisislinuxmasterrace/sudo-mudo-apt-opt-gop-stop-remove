//! the `free-space` run, from the retained directory to the exit code.

use std::path::Path;
use std::process::ExitCode;

use super::{refuse, start_interrupt_guard, stopped};
use crate::cli::Cli;
use crate::confirm::{NotConfirmed, confirm_wipe};
use crate::document::{self, Code};
use crate::ui::error::{Error, Message};
use crate::{
    EXIT_DONE, EXIT_INCOMPLETE, EXIT_STOPPED, erase, explain, log, preview, storage, wipe,
};

pub fn run_free_space(dir: &Path, cli: &Cli, opts: &erase::Options) -> ExitCode {
    // `--i-know-what-i-am-doing` is an option of erasing paths: no protected directory is filled.
    let selected = match wipe::Directory::open(dir, false) {
        Ok(selected) => selected,
        Err(err) => {
            let code = Code::of_io(&err, Code::Io);
            refuse(code, Some(dir), &refusal(dir, code, &err));
            return stopped();
        }
    };

    // warnings describe the filesystem that gets filled, so a link is resolved first.
    let filled = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    for warning in storage::warnings(std::slice::from_ref(&filled)) {
        crate::ui::message!(warning, "warning: {warning}");
    }

    // only a dry run with -v reads the volume facts, so nothing below writes after them.
    let advice = (cli.dry_run && cli.verbose).then(|| wipe_advice(&selected, &filled));
    let free = match &advice {
        Some((free, _)) => *free,
        None => selected.free_bytes(),
    };
    let space = space_lines(free);
    document::set_targets(vec![document::Target::free_space(dir, free)], None);

    if cli.dry_run {
        if cli.json {
            return ExitCode::from(EXIT_DONE);
        }
        crate::ui::section("dry run: would fill the free space of", false);
        crate::ui::stdout_line(format_args!("  {}", crate::ui::shown(dir)));
        crate::ui::section("summary", false);
        for line in &space {
            crate::ui::stdout_line(format_args!("  {line}"));
        }
        crate::ui::stdout_line(format_args!("  1 pass"));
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
    if !cli.yes
        && let Err(reason) = confirm_wipe(dir, &space)
    {
        return reason.stop();
    }
    if erase::interrupted() {
        return NotConfirmed::Interrupted.stop();
    }

    // the log is created after the answer, like for an erase: a `start` with the volume, and an
    // `end` with the bytes written, which `log::finish` writes whichever way the run ends.
    let paths = [dir.to_path_buf()];
    let start = log::Start {
        mode: document::Mode::FreeSpace.as_str(),
        read_back: false,
        paths: &paths,
        volume: Some(dir),
    };
    let log_file = match &cli.log {
        // the fill only adds files, so no place on the volume would erase the log.
        Some(log_path) => match super::open_log(log_path, &start, |_| Ok(())) {
            Ok(log) => Some(log),
            Err(code) => return code,
        },
        None => None,
    };

    let shown = crate::ui::shown(dir);
    // the bar counts against the free space measured before the question.
    let bar = crate::progress::start(
        crate::progress::Work::FreeSpace,
        free.filter(|&free| free > 0),
        opts.quiet,
        cli.verbose,
    );
    let result = wipe::wipe_selected(&selected, opts);
    let elapsed = bar.finish();
    if let (Some(log), Ok(outcome)) = (&log_file, &result) {
        log.set_written(outcome.written);
    }
    match result {
        Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {
            let text = format!(
                "interrupted: {shown}: free space was partly wiped, the temporary files are removed"
            );
            crate::ui::failure!("{text}");
            document::error(Code::Interrupted, Some(dir), text);
            document::interrupted();
            ExitCode::from(EXIT_INCOMPLETE)
        }
        Ok(outcome) if outcome.exceeded => {
            refuse(
                Code::Io,
                Some(dir),
                &super::refusal::during(format!(
                    "{shown}: the free space may not all be erased; the temporary files are removed"
                )),
            );
            ExitCode::from(EXIT_INCOMPLETE)
        }
        // nothing was written and the temporary files are gone: nothing changed (design 3.8).
        Ok(outcome) if outcome.written == 0 => {
            refuse(
                Code::NothingWritten,
                Some(dir),
                &super::refusal::plain(format!(
                    "{shown}: no free space was written (the volume has no free blocks left)"
                )),
            );
            stopped()
        }
        Ok(outcome) => {
            let written = outcome.written;
            document::set_result(0, document::TargetResult::FreeSpace { written });
            if !cli.quiet {
                let lines = super::summary::free_space(dir, written, elapsed);
                super::screen::print_lines(crate::ui::stream::Stream::Stderr, &lines);
            }
            ExitCode::from(EXIT_DONE)
        }
        Err(err) => {
            refuse(
                Code::of_io(&err, Code::Io),
                Some(dir),
                &super::refusal::during(format!("{shown}: {err}")),
            );
            ExitCode::from(EXIT_INCOMPLETE)
        }
    }
}

/// why the free space of `dir` is not filled, in the `error:`/`note:` shape, exit code 1.
fn refusal(dir: &Path, code: Code, err: &std::io::Error) -> Error {
    let what = Message::path(&crate::paths::absolute_as_given(dir));
    let error = |text: String| Error::new(EXIT_STOPPED, what.clone().and_text(text));
    let elsewhere = "the fill puts temporary files in the directory; name another directory on the same filesystem";
    if let Some(note) = storage::free_space_note(code) {
        return error(format!(" {err}")).with_note(Message::text(note));
    }
    match code {
        Code::ProtectedPath => {
            error(" is a protected system path".to_owned()).with_note(Message::text(elsewhere))
        }
        Code::FilesystemRoot => {
            error(" is a filesystem root".to_owned()).with_note(Message::text(elsewhere))
        }
        _ => super::refusal::plain(format!(
            "{}: {}",
            crate::ui::shown(dir),
            crate::ui::error_reason(err)
        )),
    }
}

/// the free space and the advice for `free-space -n -v`, from one observation of the retained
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
