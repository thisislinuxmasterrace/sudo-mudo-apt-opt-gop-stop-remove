//! entry point: parses arguments, normalizes the paths and dispatches to an erase, a device erase or `free-space`.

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
mod card;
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
#[cfg(all(test, unix))]
#[allow(dead_code, reason = "some checks are only used by integration tests")]
#[path = "../tests/common/privileges.rs"]
mod test_privileges;
mod ui;
mod verify;
mod wipe;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use paths::{list_label, normalize, read_paths};
use run::{run_check, run_erase, run_free_space};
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
/// `check` found a copy of a kind it fails on.
const EXIT_FOUND: u8 = 5;
/// `check` found no such copy, but some part of it gave no full answer.
const EXIT_NOT_CHECKED: u8 = 6;
/// a second signal: the process exits at once.
const EXIT_SECOND_SIGNAL: u8 = 130;

// `--json` is looked for before anything else, so even the sudo refusal is a document.
fn main() -> ExitCode {
    document::start(document::asked(std::env::args_os()));
    let code = run();
    // the log's `end` record carries the same outcome and exit code as the document; an `end` that
    // cannot be written turns a finished run into an unfinished one.
    let code = log::finish(code);
    document::finish(code)
}

// the order of checks: sudo (1), the five words (2), every other usage error (2), the paths (1). so
// a run without sudo gets no other answer, and every usage error is found before any change.
fn run() -> ExitCode {
    // ask before looking at paths, but report a failure only for an actual file erase.
    #[cfg(windows)]
    let placeholders_visible = platform::windows::expose_placeholders();
    #[cfg(not(windows))]
    let placeholders_visible = true;

    if let Err(err) = invocation::check() {
        let text = crate::ui::error_reason(&err);
        crate::ui::failure!("{NAME}: {text}");
        document::error(err.code, None, text);
        return ExitCode::from(EXIT_STOPPED);
    }
    let cli = match cli::parse() {
        Ok(cli) => cli,
        Err(stop) => return stopped(stop),
    };
    // before the first line of the run: every later color decision reads it.
    ui::stream::set_color_choice(match cli.color {
        cli::ColorWhen::Auto => ui::stream::ColorChoice::Auto,
        cli::ColorWhen::Always => ui::stream::ColorChoice::Always,
        cli::ColorWhen::Never => ui::stream::ColorChoice::Never,
    });
    let mode = if cli.free_space.is_some() {
        document::Mode::FreeSpace
    } else if cli.check.is_some() {
        document::Mode::Check
    } else {
        document::Mode::Erase
    };
    document::set_mode(mode, cli.dry_run);
    // without a question, the document carries what the human lines would say. check never asks.
    crate::ui::set_errors_only(cli.json && (cli.yes || cli.dry_run || cli.check.is_some()));
    if let Some(word) = cli.shadowed_word {
        crate::ui::message!(warning, "note: {}", cli::shadowed_note(word));
    }
    if let Err(code) = check_usage(&cli) {
        return code;
    }
    run_paths(cli, placeholders_visible)
}

fn run_paths(cli: cli::Cli, placeholders_visible: bool) -> ExitCode {
    let opts = erase::Options {
        verbose: cli.verbose,
        force: cli.yes,
        kill_holders: cli.kill_holders,
        allow_protected: cli.allow_protected,
        // the progress line is not an error, so it goes with the rest of stderr.
        quiet: cli.quiet || crate::ui::errors_only(),
        read_back: cli.read_back,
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

    // a one-letter name followed by a stream can become a drive prefix during normalization.
    #[cfg(windows)]
    for path in given.iter().chain(cli.free_space.iter()) {
        if let Err(err) = paths::check_base_path(path) {
            let text = format!("{}: {err}", ui::shown(path));
            ui::refusal(document::Code::Io, Some(path), &run::refusal::plain(text));
            return run::stopped();
        }
    }

    if let Some(kinds) = &cli.check {
        let paths = paths::unique(&given);
        if paths.is_empty() {
            crate::ui::failure!("{NAME}: no paths were given");
            document::error(document::Code::NoPaths, None, "no paths were given");
            return ExitCode::from(EXIT_STOPPED);
        }
        let mut fail_on: Vec<&'static str> = Vec::new();
        for kind in kinds {
            if !fail_on.contains(&kind.code()) {
                fail_on.push(kind.code());
            }
        }
        return run_check(&paths, &cli, &fail_on);
    }
    match &cli.free_space {
        Some(dir) => run_free_space(&normalize(dir), &cli, &opts),
        // only an empty list gets here: clap asks for a path when there is no --files-from. the list
        // is input like the paths themselves, so this is a stop (1), not a usage error.
        None if given.is_empty() => {
            crate::ui::failure!("{NAME}: no paths were given");
            document::error(document::Code::NoPaths, None, "no paths were given");
            ExitCode::from(EXIT_STOPPED)
        }
        // windows can disguise a cloud placeholder as a plain file.
        None if !placeholders_visible && !cli.dry_run => {
            ui::refusal(
                document::Code::Io,
                None,
                &run::refusal::plain(
                    "windows could not expose cloud placeholders, refusing to erase files",
                ),
            );
            run::stopped()
        }
        None => run_erase(&given, &cli, &opts),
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
        cli::Stop::Removed(removed) => {
            crate::ui::report(document::Code::RemovedOption, &removed_option(removed))
        }
        cli::Stop::EraseOnly(flag) => {
            document::set_mode(document::Mode::FreeSpace, false);
            crate::ui::report(
                document::Code::Usage,
                &ui::error::Error::new(EXIT_USAGE, Message::text(cli::erase_only_text(&flag)))
                    .with_help(Help::command(cli::FREE_SPACE_HELP)),
            )
        }
        cli::Stop::Erasing(flag) => {
            document::set_mode(document::Mode::Check, false);
            crate::ui::report(
                document::Code::Usage,
                &ui::error::Error::new(EXIT_USAGE, Message::text(cli::erasing_text(&flag)))
                    .with_help(Help::command(cli::CHECK_HELP)),
            )
        }
        cli::Stop::MisplacedMode(word) => crate::ui::report(
            document::Code::Usage,
            &ui::error::Error::new(
                EXIT_USAGE,
                Message::text(format!("put {word} before all options to select that mode")),
            )
            .with_help(Help::fix(Message::text(format!(
                "to erase a file named {word}, use ./{word} or -- {word}"
            )))),
        ),
        cli::Stop::JoinedMode(first) => crate::ui::report(
            document::Code::Usage,
            &ui::error::Error::new(EXIT_USAGE, Message::text(cli::joined_mode_text(&first)))
                .with_note(Message::text(cli::JOINED_MODE_NOTE))
                .with_help(Help::command(cli::HELP)),
        ),
        cli::Stop::CheckListFile => {
            document::set_mode(document::Mode::Check, false);
            crate::ui::report(
                document::Code::Usage,
                &ui::error::Error::new(EXIT_USAGE, Message::text(cli::CHECK_LIST_FILE))
                    .with_note(Message::text(cli::CHECK_LIST_FILE_NOTE))
                    .with_help(Help::command(cli::CHECK_HELP)),
            )
        }
        cli::Stop::Vault => crate::ui::report(
            document::Code::Usage,
            &ui::error::Error::new(EXIT_USAGE, Message::text(cli::VAULT))
                .with_help(Help::fix(Message::text(cli::VAULT_HELP))),
        ),
        cli::Stop::Clap { err, .. } if !err.use_stderr() => {
            if err.kind() == clap::error::ErrorKind::DisplayVersion && document::wanted() {
                document::set_mode(document::Mode::Version, false);
                return ExitCode::from(EXIT_DONE);
            }
            err.exit()
        }
        cli::Stop::Clap { err, n_note, help } => {
            let mut text = cli::usage_text(&err, help);
            if n_note {
                text = cli::with_note(&text, cli::N_NOTE);
            }
            eprint!("{text}");
            document::error_with_help(document::Code::Usage, None, cli::usage_message(&text), help);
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

/// the error for an option that 0.5 removed or renamed: exit code 2, before any path is looked at.
fn removed_option(removed: cli::Removed) -> ui::error::Error {
    let mut error = ui::error::Error::new(EXIT_USAGE, Message::text(removed.what()));
    if let Some(note) = removed.note() {
        error = error.with_note(Message::text(note));
    }
    if let Some(instead) = removed.help() {
        error = error.with_help(Help::command(instead));
    }
    error
}

/// the usage errors that clap cannot find, all before any path is looked at (exit code 2).
fn check_usage(cli: &cli::Cli) -> Result<(), ExitCode> {
    if !cfg!(windows) && cli.kill_holders {
        return usage(
            document::Code::Usage,
            "--kill-holders is only supported on windows",
        );
    }

    // check asks nothing, so it reads its list from stdin and runs without a terminal.
    if cli.check.is_some() {
        return Ok(());
    }

    // the question after the list would read stdin, which the list has already used up.
    if cli.files_from.as_deref() == Some(Path::new("-")) && !cli.yes && !cli.dry_run {
        return usage(
            document::Code::NeedsYes,
            "reading the list from stdin needs -y or -n: the answer to the question cannot come from stdin",
        );
    }

    // an answer is never read from a pipe, and a question is never asked where nobody sees it.
    if !cli.yes && !cli.dry_run && !prompt::can_ask() {
        return Err(crate::ui::report(
            document::Code::NeedsTerminal,
            &no_terminal(no_terminal_help(names_erasable_device(cli))),
        ));
    }
    Ok(())
}

/// true when linux would erase the named paths as devices, whose typed path `-y` does not skip.
/// elsewhere a device is refused by its name, and that refusal is the answer `-y` leads to.
fn names_erasable_device(cli: &cli::Cli) -> bool {
    if !cfg!(target_os = "linux") {
        return false;
    }
    let paths: Vec<PathBuf> = cli.paths.iter().map(|path| normalize(path)).collect();
    device::is_device_run(&paths).unwrap_or(false)
}

/// what to do without a terminal: `-y` answers the question of a file run, never a device's.
fn no_terminal_help(device: bool) -> Help {
    Help::fix(Message::text(if device {
        device::NO_TERMINAL
    } else {
        "add -y to erase without a question, or -n to only look"
    }))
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
    fn hidden_cloud_placeholders_stop_an_erase_before_the_log_or_target_changes() {
        use clap::Parser;
        use std::fs;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data");
        let log = dir.path().join("log");
        fs::write(&path, b"sentinel").unwrap();
        let cli = cli::Cli::try_parse_from([
            "mudo",
            "-y",
            "--i-know-what-i-am-doing",
            "--log",
            log.to_str().unwrap(),
            path.to_str().unwrap(),
        ])
        .unwrap();

        assert_eq!(run_paths(cli, false), ExitCode::from(EXIT_STOPPED));
        assert_eq!(fs::read(path).unwrap(), b"sentinel");
        assert!(!log.exists());
    }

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
    fn a_removed_option_is_a_usage_error_with_its_note_or_new_name() {
        let passes = removed_option(cli::Removed::Passes);
        assert_eq!(passes.code, EXIT_USAGE);
        assert_eq!(passes.what.to_string(), "--passes was removed in 0.5");
        assert_eq!(
            passes.note.map(|note| note.to_string()).as_deref(),
            Some("one pass of random data is written; more passes reach nothing it misses")
        );
        assert_eq!(passes.help, None);
        let verify = removed_option(cli::Removed::Verify);
        assert_eq!(verify.note, None);
        assert_eq!(
            verify.help.map(|help| help.plain()).as_deref(),
            Some("--read-back")
        );
    }

    #[test]
    fn the_terminal_error_is_a_usage_error_with_its_fix() {
        let error = no_terminal(Help::fix(Message::text("add -y")));
        assert_eq!(error.code, EXIT_USAGE);
        assert_eq!(
            error.what.to_string(),
            "cannot ask the question: stdin or stderr is not a terminal"
        );
    }

    #[test]
    fn without_a_terminal_a_device_is_not_sent_to_y() {
        assert_eq!(
            no_terminal_help(false).plain(),
            "add -y to erase without a question, or -n to only look"
        );
        let device = no_terminal_help(true).plain();
        assert_eq!(device, device::NO_TERMINAL);
        assert!(device.contains("-y does not skip that"), "{device}");
    }
}
