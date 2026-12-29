//! the `free-space` run, from the retained directory to the exit code.

use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use super::screen::print_lines;
use super::{refuse, start_interrupt_guard, stopped};
use crate::card::{FreeSpace, layout::Line};
use crate::cli::Cli;
use crate::confirm::{NotConfirmed, confirm_free_space};
use crate::document::{self, Code};
use crate::ui::error::{Error, Message};
use crate::ui::stream::Stream;
use crate::{EXIT_DONE, EXIT_INCOMPLETE, EXIT_STOPPED, erase, log, storage, wipe};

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

    // a fill adds files, so the log may be inside the selected directory.
    if let Some(path) = &cli.log
        && !cli.dry_run
        && let Err(err) = log::check_path(path, &[])
    {
        refuse(err.code, Some(path), &super::refusal::plain(err.text));
        return stopped();
    }

    // the card describes the filesystem that gets filled, so a link is resolved first. its facts
    // and the volume probes are read before the question, so nothing reads them between writes.
    let filled = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let checking = crate::progress::checking(opts.quiet);
    crate::probes::start(std::slice::from_ref(&filled)).join();
    let card = FreeSpace::build(dir, &filled, &selected, cli.dry_run && cli.log.is_some());
    drop(checking);
    let free = card.free();
    document::set_targets(
        vec![document::Target::free_space(
            dir,
            free,
            card.trash(),
            &card.gaps(),
        )],
        None,
    );

    if cli.dry_run {
        if !cli.json {
            let mut lines = with_depth(card.lines(), &card, cli.verbose);
            lines.push(Line::Blank);
            lines.push(Line::text(0, "dry run: nothing was erased"));
            print_lines(Stream::Stdout, &lines);
        }
        return ExitCode::from(EXIT_DONE);
    }

    // installed before the question, like for an erase.
    let _interrupts = match start_interrupt_guard() {
        Ok(guard) => guard,
        Err(code) => return code,
    };
    if !cli.yes {
        if let Err(reason) = confirm_free_space(&card, cli.verbose) {
            return reason.stop();
        }
    } else if !cli.quiet {
        print_lines(
            Stream::Stderr,
            &with_depth(card.lines(), &card, cli.verbose),
        );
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
        Some(log_path) => match super::open_log(log_path, &start, |_| Ok(())) {
            Ok(log) => Some(log),
            Err(code) => return code,
        },
        None => None,
    };

    // the bar counts against the free space measured before the question.
    let bar = crate::progress::start(
        crate::progress::Work::FreeSpace,
        free.filter(|&free| free > 0),
        opts.quiet,
        cli.verbose,
    );
    let result = wipe::wipe_selected(&selected, opts);
    conclude(dir, cli.quiet, log_file.as_deref(), bar.finish(), result)
}

fn conclude(
    dir: &Path,
    quiet: bool,
    log_file: Option<&log::Log>,
    elapsed: Duration,
    result: std::io::Result<wipe::Outcome>,
) -> ExitCode {
    let shown = crate::ui::shown(dir);
    let code = match result {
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
                    "{shown}: the fill exceeded the reported size limit. some free space may remain untouched. the temporary files are removed"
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
                    "{shown}: no free space was written (the filesystem reported no space left)"
                )),
            );
            stopped()
        }
        Ok(outcome) => {
            let written = outcome.written;
            if let Some(log) = log_file {
                log.set_written(written);
            }
            document::set_result(0, document::TargetResult::FreeSpace { written });
            let code = log::finish(ExitCode::from(EXIT_DONE));
            if code != ExitCode::from(EXIT_DONE) {
                crate::ui::failure!(
                    "not finished: {shown}: {} written, temporary files removed, log incomplete",
                    crate::ui::count_grouped(written, "byte", "bytes")
                );
            } else if !quiet {
                print_lines(
                    Stream::Stderr,
                    &super::summary::free_space(dir, written, elapsed),
                );
            }
            return code;
        }
        Err(err) => {
            refuse(
                Code::of_io(&err, Code::Io),
                Some(dir),
                &super::refusal::during(format!("{shown}: {err}")),
            );
            ExitCode::from(EXIT_INCOMPLETE)
        }
    };
    log::finish(code)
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

/// the card, with the depth view under `-v`.
fn with_depth(mut lines: Vec<Line>, card: &FreeSpace, verbose: bool) -> Vec<Line> {
    if verbose {
        lines.push(Line::Blank);
        lines.extend(card.depth());
    }
    lines
}

#[cfg(all(test, unix, not(miri)))]
mod tests {
    use std::io;
    use std::rc::Rc;

    use super::*;
    use crate::log::test_support::Memory;
    use serde_json::{Value, json};

    const CASE: &str = "MUDO_TEST_FREE_SPACE_RESULT";

    // the document and terminal settings belong to one run. each subprocess gets a synthetic
    // result and an in-memory log, with no directory or fill files.
    #[test]
    fn fill_results_agree_with_the_log_and_document() {
        if let Ok(case) = std::env::var(CASE) {
            check_result(&case);
            return;
        }
        for case in [
            "done",
            "quiet",
            "empty",
            "exceeded",
            "quota",
            "interrupt",
            "log",
            "empty_log",
        ] {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "run::free_space::tests::fill_results_agree_with_the_log_and_document",
                    "--nocapture",
                ])
                .env(CASE, case)
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{case}: {stdout}{stderr}");
            assert!(stdout.contains("1 passed"), "{case}: {stdout}");
            assert_eq!(
                stderr.contains("erased the free space of"),
                case == "done",
                "{case}: {stderr}"
            );
            match case {
                "quiet" => assert!(stderr.is_empty(), "{stderr}"),
                "log" => {
                    assert!(stderr.contains("99 bytes written"), "{stderr}");
                    assert!(stderr.contains("log incomplete"), "{stderr}");
                }
                "exceeded" => assert!(stderr.contains("reported size limit"), "{stderr}"),
                "empty" | "empty_log" => assert!(stderr.contains("nothing was erased"), "{stderr}"),
                _ => {}
            }
        }
    }

    fn check_result(case: &str) {
        let dir = Path::new("volume");
        let mode = document::Mode::FreeSpace;
        document::start(true);
        document::set_mode(mode, false);
        document::set_targets(
            vec![document::Target::free_space(dir, Some(99), None, &[])],
            None,
        );
        let memory = Memory::default();
        let log = Rc::new(log::Log::new(Path::new("log"), Box::new(memory.clone())));
        log.start(&log::Start {
            mode: mode.as_str(),
            read_back: false,
            paths: &[dir.to_owned()],
            volume: Some(dir),
        })
        .unwrap();
        log::keep_open(Rc::clone(&log));

        let filled = |written, exceeded| Ok(wipe::Outcome { written, exceeded });
        let (result, number, outcome, error) = match case {
            "done" | "quiet" => (filled(99, false), 0, "done", None),
            "empty" | "empty_log" => (filled(0, false), 1, "refused", Some("nothing_written")),
            "exceeded" => (filled(101, true), 4, "incomplete", Some("io")),
            "quota" => (
                Err(io::Error::from_raw_os_error(libc::EDQUOT)),
                4,
                "incomplete",
                Some("io"),
            ),
            "interrupt" => (
                Err(io::ErrorKind::Interrupted.into()),
                4,
                "interrupted",
                Some("interrupted"),
            ),
            "log" => (filled(99, false), 4, "incomplete", Some("log_write_failed")),
            _ => panic!("unknown fill result"),
        };
        let run = || conclude(dir, case == "quiet", Some(&log), Duration::ZERO, result);
        let log_failed = matches!(case, "log" | "empty_log");
        let code = if log_failed {
            crate::fault::with_failure("log_write", 1, libc::ENOSPC, run)
        } else {
            run()
        };
        assert_eq!(code, ExitCode::from(number));
        assert_eq!(log::finish(code), code);
        let doc: Value = serde_json::from_str(&document::rendered(code)).unwrap();
        assert_eq!(doc["outcome"], outcome);
        assert_eq!(doc["exit_code"], number);
        let written = matches!(case, "done" | "quiet" | "log").then_some(99);
        assert_eq!(
            doc["targets"][0]["result"],
            json!(written.map(|n| json!({"written": n})))
        );
        if let Some(error) = error {
            assert_eq!(doc["errors"][0]["code"], error);
        } else {
            assert_eq!(doc["errors"], json!([]));
        }
        if log_failed {
            assert_eq!(memory.text().lines().count(), 1);
            assert!(memory.records("end").is_empty());
            assert_eq!(
                doc["errors"].as_array().unwrap().last().unwrap()["code"],
                "log_write_failed"
            );
        } else {
            assert_eq!(memory.text().lines().count(), 2);
            let end = &memory.records("end")[0];
            assert_eq!(end["outcome"], doc["outcome"]);
            assert_eq!(end["exit_code"], doc["exit_code"]);
            assert_eq!(end.get("written"), Some(&json!(written)));
        }
    }
}
