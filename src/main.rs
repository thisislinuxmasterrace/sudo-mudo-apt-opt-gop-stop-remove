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
mod document;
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
mod probes;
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

// `--json` is looked for before anything else, so even the sudo refusal is a document.
fn main() -> ExitCode {
    document::start(document::asked(std::env::args_os()));
    document::finish(run())
}

// the order of checks: sudo (1), the five words (2), every other usage error (2), the paths (1). so
// a run without sudo gets no other answer, and every usage error is found before any change.
fn run() -> ExitCode {
    if let Err(err) = invocation::check() {
        let text = crate::ui::error_reason(&err);
        crate::ui::failure!("{NAME}: {text}");
        document::error(err.code, None, text);
        return ExitCode::from(EXIT_STOPPED);
    }
    let mut cli = match cli::parse() {
        Ok(cli) => cli,
        Err(stop) => return stopped(stop),
    };
    // an explanation changes nothing, so every later step treats it as a dry run.
    cli.dry_run |= cli.explain;
    let mode = if cli.wipe_free.is_some() {
        document::Mode::FreeSpace
    } else {
        document::Mode::Erase
    };
    document::set_mode(mode, cli.dry_run);
    // without a question, the document carries what the human lines would say.
    crate::ui::set_errors_only(cli.json && (cli.force || cli.dry_run));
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
        // the progress line is not an error, so it goes with the rest of stderr.
        quiet: cli.quiet || crate::ui::errors_only(),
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
                let text = crate::ui::error_reason(&err);
                crate::ui::failure!("{NAME}: {text}");
                let list = (source.as_os_str() != "-").then_some(source.as_path());
                document::error(document::Code::ListUnreadable, list, text);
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
            document::error(document::Code::NoPaths, None, "no paths were given");
            ExitCode::from(EXIT_STOPPED)
        }
        None => run_erase(&paths, &cli, &opts),
    }
}

/// the arguments gave no run: prints why, as before, and records it for the document. help goes
/// out as text and ends the process; with `--json` the version is the document itself.
fn stopped(stop: cli::Stop) -> ExitCode {
    match stop {
        cli::Stop::WrongWords => {
            eprintln!("{NAME}: {}. help: `{}`", cli::WRONG_WORDS, cli::HELP);
            document::error_with_help(
                document::Code::WrongWords,
                None,
                cli::WRONG_WORDS,
                cli::HELP,
            );
            ExitCode::from(EXIT_USAGE)
        }
        cli::Stop::Clap(err) if !err.use_stderr() => {
            if err.kind() == clap::error::ErrorKind::DisplayVersion && document::wanted() {
                document::set_mode(document::Mode::Version, false);
                return ExitCode::from(EXIT_DONE);
            }
            err.exit()
        }
        cli::Stop::Clap(err) => {
            let text = cli::usage_text(&err);
            eprint!("{text}");
            document::error_with_help(
                document::Code::Usage,
                None,
                cli::usage_message(&text),
                cli::HELP,
            );
            ExitCode::from(u8::try_from(err.exit_code()).unwrap_or(EXIT_USAGE))
        }
    }
}

/// a usage error clap cannot find: printed and recorded, exit code 2.
fn usage(code: document::Code, message: &str) -> Result<(), ExitCode> {
    crate::ui::failure!("{NAME}: {message}");
    document::error(code, None, message);
    Err(ExitCode::from(EXIT_USAGE))
}

/// the usage errors that clap cannot find, all before any path is looked at (exit code 2). adds the
/// zero pass to the pass count.
fn check_usage(cli: &mut cli::Cli) -> Result<(), ExitCode> {
    if cli.zero {
        let Some(passes) = cli.passes.checked_add(1) else {
            return usage(
                document::Code::Usage,
                "--zero needs room for one extra pass; reduce --passes",
            );
        };
        cli.passes = passes;
    }

    if !cfg!(windows) && cli.kill_holders {
        return usage(
            document::Code::Usage,
            "--kill-holders is only supported on windows",
        );
    }

    // the question after the list would read stdin, which the list has already used up.
    if cli.files_from.as_deref() == Some(Path::new("-")) && !cli.force && !cli.dry_run {
        return usage(
            document::Code::NeedsYes,
            "reading the list from stdin needs -f: the answer to the question cannot come from stdin",
        );
    }

    // an answer is never read from a pipe, and a question is never asked where nobody sees it.
    if !cli.force && !cli.dry_run && !prompt::can_ask() {
        return Err(crate::ui::report(
            document::Code::NeedsTerminal,
            &no_terminal(Help::fix(Message::text(
                "add -f to erase without a question, or --dry-run to only look",
            ))),
        ));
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
