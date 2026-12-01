//! entry point: parses arguments, normalizes the paths and dispatches to an erase, a device erase or `--wipe-free`.

macro_rules! fault_call {
    ($name:literal, $error:path, $call:expr) => {{
        #[cfg(test)]
        if let Some(code) = crate::fault::take($name) {
            Err($error(code))
        } else {
            $call
        }
        #[cfg(not(test))]
        $call
    }};
}

macro_rules! fault_io {
    ($name:literal, $call:expr) => {
        fault_call!($name, std::io::Error::from_raw_os_error, $call)
    };
}

#[cfg(unix)]
macro_rules! fault_errno {
    ($name:literal, $call:expr) => {
        fault_call!($name, nix::errno::Errno::from_raw, $call)
    };
}

mod advisory;
mod assessment;
mod cli;
mod confirm;
mod copies;
mod device;
mod entry;
mod erase;
mod explain;
#[cfg(test)]
mod fault;
mod invocation;
mod json;
mod log;
mod paths;
mod platform;
mod preview;
mod progress;
mod prompt;
mod run;
mod safety;
mod snapshots;
mod storage;
mod ui;
mod verify;
mod wipe;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use paths::{list_label, normalize, read_paths};
use run::{run_erase, run_wipe_free};
use ui::error::{Help, Message};

use cli::NAME;

// exit codes, documented in docs/reference.md. each code has one meaning in every mode; a script
// tells "nothing changed" (1, 2, 3) from "something changed" (4). clap exits with 2 by itself.
/// done: everything was erased, or a dry run, help or version.
const EXIT_DONE: u8 = 0;
/// stopped with nothing changed: no sudo, a refused path, a log or list that cannot be used.
const EXIT_STOPPED: u8 = 1;
// 2, bad usage found before any change: arguments, combinations, no terminal for the question.
// defined next to the parser, which exits with it.
use cli::EXIT_USAGE;
/// not confirmed, nothing changed: a declined or unanswered question, or a signal before the first change.
const EXIT_NOT_CONFIRMED: u8 = 3;
/// not finished, something changed: failed entries, an interrupt, a log that could not be written.
const EXIT_INCOMPLETE: u8 = 4;
/// copies found by the planned non-destructive check.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "reserved for the check mode, not there yet")
)]
const EXIT_FOUND: u8 = 5;
/// nothing found by the planned check, but some part of it could not run.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "reserved for the check mode, not there yet")
)]
const EXIT_NOT_CHECKED: u8 = 6;
/// a second signal: the process exits at once.
const EXIT_SECOND_SIGNAL: u8 = 130;

// the order of checks: sudo (1), the five words (2), every other usage error (2), the paths (1). so
// a run without sudo gets no other answer, and every usage error is found before any change.
fn main() -> ExitCode {
    if let Err(err) = invocation::check() {
        crate::ui::failure!("{NAME}: {err}", err = crate::ui::error_reason(&err));
        return ExitCode::from(EXIT_STOPPED);
    }
    let mut cli = cli::parse();
    // an explanation changes nothing, so every later step treats it as a dry run.
    cli.dry_run |= cli.explain;
    if let Err(code) = check_usage(&mut cli) {
        return code;
    }

    let opts = erase::Options {
        passes: cli.passes,
        zero: cli.zero,
        verbose: cli.verbose,
        force: cli.force,
        kill_holders: cli.kill_holders,
        allow_protected: cli.allow_protected,
        quiet: cli.quiet,
        verify: cli.verify,
    };

    let mut given = cli.paths.clone();
    if let Some(source) = &cli.files_from {
        match read_paths(source, cli.null) {
            Ok(read) => {
                crate::ui::message!(
                    warning,
                    "note: {} read from {}",
                    crate::ui::count(read.len() as u64, "path", "paths"),
                    list_label(source)
                );
                given.extend(read);
            }
            Err(err) => {
                crate::ui::failure!("{NAME}: {err}", err = crate::ui::error_reason(&err));
                return ExitCode::from(EXIT_STOPPED);
            }
        }
    }

    // trailing slashes and `.` make `lstat` follow a symlink (`link/` is the target directory),
    // so every path is normalized before it is checked or used.
    // a repeated path is kept once: erasing it twice would fail with NotFound on the second run.
    // `a/../a.txt` is not recognized as a repeat: its second erase fails with NotFound (exit 4).
    // the data is not lost, the first erase already removed it.
    let mut seen = HashSet::new();
    let mut paths: Vec<PathBuf> = Vec::new();
    for path in &given {
        let path = normalize(path);
        if seen.insert(path.clone()) {
            paths.push(path);
        }
    }

    match &cli.wipe_free {
        Some(dir) => run_wipe_free(&normalize(dir), &cli, &opts),
        // only an empty list gets here: clap asks for a path when there is no --files-from. the list
        // is input like the paths themselves, so this is a stop (1), not a usage error.
        None if paths.is_empty() => {
            crate::ui::failure!("{NAME}: no paths were given");
            ExitCode::from(EXIT_STOPPED)
        }
        None => run_erase(&paths, &cli, &opts),
    }
}

/// the usage errors that clap cannot find, all before any path is looked at (exit code 2). adds the
/// zero pass to the pass count.
fn check_usage(cli: &mut cli::Cli) -> Result<(), ExitCode> {
    if cli.zero {
        let Some(passes) = cli.passes.checked_add(1) else {
            crate::ui::failure!("{NAME}: --zero needs room for one extra pass; reduce --passes");
            return Err(ExitCode::from(EXIT_USAGE));
        };
        cli.passes = passes;
    }

    if !cfg!(windows) && cli.kill_holders {
        crate::ui::failure!("{NAME}: --kill-holders is only supported on windows");
        return Err(ExitCode::from(EXIT_USAGE));
    }

    // the question after the list would read stdin, which the list has already used up.
    if cli.files_from.as_deref() == Some(Path::new("-")) && !cli.force && !cli.dry_run {
        crate::ui::failure!(
            "{NAME}: reading the list from stdin needs -f: the answer to the question cannot come from stdin"
        );
        return Err(ExitCode::from(EXIT_USAGE));
    }

    // an answer is never read from a pipe, and a question is never asked where nobody sees it.
    if !cli.force && !cli.dry_run && !prompt::can_ask() {
        return Err(crate::ui::report(&no_terminal(Help::fix(Message::text(
            "add -f to erase without a question, or --dry-run to only look",
        )))));
    }
    Ok(())
}

/// the question needs stdin and stderr on a terminal; `help` says what to do without one.
fn no_terminal(help: Help) -> ui::error::Error {
    ui::error::Error::new(
        EXIT_USAGE,
        Message::text("cannot ask the question: stdin or stderr is not a terminal"),
    )
    .with_help(help)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_match_the_documented_table() {
        // one value per meaning, as docs/reference.md lists them; scripts depend on these numbers.
        let codes = [
            EXIT_DONE,
            EXIT_STOPPED,
            EXIT_USAGE,
            EXIT_NOT_CONFIRMED,
            EXIT_INCOMPLETE,
            EXIT_FOUND,
            EXIT_NOT_CHECKED,
            EXIT_SECOND_SIGNAL,
        ];
        assert_eq!(codes, [0, 1, 2, 3, 4, 5, 6, 130]);
    }

    #[test]
    fn the_terminal_error_is_a_usage_error_with_its_fix() {
        let error = no_terminal(Help::fix(Message::text("add -f")));
        assert_eq!(error.code, EXIT_USAGE);
        assert_eq!(
            error.what.to_string(),
            "cannot ask the question: stdin or stderr is not a terminal"
        );
    }
}
