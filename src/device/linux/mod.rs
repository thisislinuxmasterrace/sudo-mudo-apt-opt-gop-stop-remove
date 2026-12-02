//! the linux erase of a whole disk or partition. `erase` resolves the targets, inspects them, shows
//! the card with the other ways to erase a drive, asks for each path to be typed and writes. the
//! steps live in the modules below.

mod card;
mod facts;
mod log_check;
mod mounts;
mod refusal;
mod sysfs;
mod target;
pub(crate) mod topology;
mod write;

use std::ffi::OsStr;
use std::io;
use std::path::PathBuf;
use std::process::ExitCode;

use crate::card::layout::Line;
use crate::cli::Cli;
use crate::confirm::{self, NotConfirmed};
use crate::device::advice::{Hints, Platform};
use crate::document::{self, Code};
use crate::erase::{self, Options};
use crate::log::{self, Done, Kind};
use crate::prompt;
use crate::run::refusal::{during, plain};
use crate::run::stopped;
use crate::ui::error::{Help, Message};
use crate::ui::stream::{Output, Stream};
use crate::{EXIT_DONE, EXIT_INCOMPLETE};

use card::{Device, Notes};
use facts::{Facts, inspect, layout_error};
use log_check::{check_log, check_open_log};
use target::{Target, overlap_error};
use write::{buffer_for, open_for_write, overwrite, unchanged};

const SECTOR: u64 = 512;
/// size of each write. a power of two, so it is a multiple of every logical block size it accepts.
const CHUNK: usize = 1024 * 1024;
/// the write buffer is aligned to at least a page, as `O_DIRECT` asks, and to the logical block size.
const ALIGN: usize = 4096;

/// lays out `lines` for `stream` and prints them.
fn print(stream: Stream, lines: &[Line]) {
    crate::ui::block(stream, &crate::card::render(lines, &Output::probe(stream)));
}

/// resolves every named device; a bad name stops the run after every name was tried.
fn resolve(paths: &[PathBuf]) -> Result<Vec<Target>, ExitCode> {
    let mut targets = Vec::new();
    let mut invalid = false;
    for shown in paths {
        match Target::resolve(shown) {
            Ok(target) => targets.push(target),
            Err(error) => {
                crate::ui::refusal(Code::Device, Some(shown), &error);
                invalid = true;
            }
        }
    }
    if invalid {
        return Err(stopped());
    }
    if let Some(text) = overlap_error(&targets) {
        crate::ui::refusal(Code::Device, None, &plain(text));
        return Err(stopped());
    }
    Ok(targets)
}

/// reads every device and checks it. a fact that cannot be read stops the run at once; every
/// refusal of every device is printed, then the other ways to erase the refused whole disks. a
/// refused partition gets none: the advice erases its whole drive.
fn inspect_all(targets: &[Target], allow: bool) -> Result<Vec<Facts>, ExitCode> {
    let mut states = Vec::new();
    let mut refused = false;
    let mut advised: Vec<Hints> = Vec::new();
    for target in targets {
        let unreadable = |text: String| {
            let text = format!("{}: {text}", crate::ui::shown(&target.shown));
            crate::ui::refusal(Code::Device, Some(&target.shown), &plain(text));
            stopped()
        };
        let facts = inspect(target).map_err(unreadable)?;
        if let Some(text) = layout_error(&facts) {
            return Err(unreadable(text));
        }
        let problems = facts.problems();
        for problem in &problems {
            if allow {
                crate::ui::warning(&refusal::lifted(target, problem), true);
            } else {
                let error = refusal::problem(target, problem);
                crate::ui::refusal(Code::Device, Some(&target.shown), &error);
            }
        }
        if !allow && !problems.is_empty() {
            refused = true;
            advised.extend(card::refusal_hints(target, &facts));
        }
        states.push(facts);
    }
    if refused {
        if !advised.is_empty() {
            crate::device::refusal::print_advice(Platform::Linux, &advised);
        }
        return Err(stopped());
    }
    Ok(states)
}

pub(super) fn erase(paths: &[PathBuf], cli: &Cli, opts: &Options) -> ExitCode {
    let targets = match resolve(paths) {
        Ok(targets) => targets,
        Err(code) => return code,
    };
    let states = match inspect_all(&targets, cli.allow_protected) {
        Ok(states) => states,
        Err(code) => return code,
    };

    if let Some(log_path) = &cli.log
        && !cli.dry_run
        && let Err(err) = check_log(log_path, paths, &targets)
    {
        crate::ui::refusal(err.code, Some(log_path), &plain(err.text));
        return stopped();
    }
    // like an erase of files, the document lists the targets only once every check passed.
    document::set_targets(
        targets
            .iter()
            .zip(&states)
            .map(|(target, facts)| {
                document::Target::device(&target.shown, target.partition, facts.size)
            })
            .collect(),
        None,
    );
    let devices: Vec<Device<'_>> = targets
        .iter()
        .zip(&states)
        .map(|(target, facts)| Device::new(target, facts))
        .collect();
    let depth = card::depth(&devices);

    if cli.dry_run {
        if !cli.json {
            let notes = Notes {
                log_not_written: cli.log.is_some(),
                yes: false,
            };
            let mut lines = card::lines(&devices, notes);
            if cli.verbose {
                lines.push(Line::Blank);
                lines.extend(depth);
            }
            lines.push(Line::Blank);
            lines.push(Line::text(0, "dry run: nothing was erased"));
            print(Stream::Stdout, &lines);
        }
        return ExitCode::from(EXIT_DONE);
    }

    // the path is typed at the keyboard: a pipe cannot answer it, and -y does not skip it. without -y
    // the run has already stopped at this check; with -y it is a usage error found here, still before
    // anything is written.
    if !prompt::can_ask() {
        return crate::ui::report(
            Code::NeedsTerminal,
            &crate::no_terminal(Help::fix(Message::text(crate::device::NO_TERMINAL))),
        );
    }
    // every device is asked for by its path, so its card is shown even with -y and --json.
    crate::ui::set_errors_only(false);
    // opened before the questions, so a missing permission is reported before anything is asked.
    let mut files = Vec::new();
    for target in &targets {
        match open_for_write(target, cli.allow_protected) {
            Ok(file) => files.push(file),
            Err(error) => {
                crate::ui::refusal(Code::Device, Some(&target.shown), &error);
                return stopped();
            }
        }
    }

    // installed before the questions: a signal there ends the run with nothing erased.
    let _interrupts = match crate::run::start_interrupt_guard() {
        Ok(guard) => guard,
        Err(code) => return code,
    };
    let notes = Notes {
        log_not_written: false,
        yes: cli.yes,
    };
    let mut lines = card::lines(&devices, notes);
    if cli.verbose {
        lines.push(Line::Blank);
        lines.extend(depth.iter().cloned());
    }
    lines.push(Line::Blank);
    print(Stream::Stderr, &lines);
    for device in &devices {
        let typed = OsStr::new(&device.target.typed);
        let question = format!("{} ", device.question());
        if let Err(reason) = confirm::typed(&question, typed, "device path", &depth) {
            return reason.stop();
        }
    }
    if erase::interrupted() {
        return NotConfirmed::Interrupted.stop();
    }

    let log_file = match &cli.log {
        Some(path) => {
            let start = log::Start {
                mode: document::Mode::Device.as_str(),
                read_back: false,
                paths,
                volume: None,
            };
            match crate::run::open_log(path, &start, |log| check_open_log(path, log, &targets)) {
                Ok(log) => Some(log),
                Err(code) => return code,
            }
        }
        None => None,
    };

    // one bar for every device of the run; it goes when the run returns.
    let total = states.iter().map(|facts| facts.size).sum();
    let _bar = crate::progress::start(
        crate::progress::Work::Device,
        Some(total),
        opts.quiet,
        cli.verbose,
    );
    for (index, ((target, facts), file)) in targets
        .iter()
        .zip(&states)
        .zip(files.iter_mut())
        .enumerate()
    {
        crate::progress::target(&target.shown);
        crate::progress::file(&target.shown);
        let shown = crate::ui::shown(&target.shown);
        let rest = "this device and any later targets were not erased";
        // before the first device nothing has been written: the run stops like a refusal (exit
        // code 1); after it, the run is unfinished (exit code 4).
        let stop = |code: Code, text: String| {
            if index == 0 {
                crate::ui::refusal(code, Some(&target.shown), &plain(text));
                stopped()
            } else {
                crate::ui::refusal(
                    code,
                    Some(&target.shown),
                    &during(format!("{text}; {rest}")),
                );
                ExitCode::from(EXIT_INCOMPLETE)
            }
        };
        let log_failed = || {
            if index == 0 {
                crate::ui::print_error(&plain("the log could not be written"));
                stopped()
            } else {
                let text = format!("the log could not be written: {rest}");
                crate::ui::print_error(&during(text));
                ExitCode::from(EXIT_INCOMPLETE)
            }
        };
        if log_file.as_ref().is_some_and(|log| log.failed()) {
            return log_failed();
        }
        if erase::interrupted() {
            if index == 0 {
                return NotConfirmed::Interrupted.stop();
            }
            interrupted(
                &target.shown,
                format!("interrupted: {shown}: this device and any later targets were skipped"),
            );
            return ExitCode::from(EXIT_INCOMPLETE);
        }
        // after the log exists and the handler is installed, right before this device is written.
        match unchanged(target, facts, file) {
            Ok(true) => {}
            Ok(false) if index == 0 => {
                return stop(
                    Code::Device,
                    format!("{shown}: the device changed while waiting for the confirmation"),
                );
            }
            Ok(false) => return stop(Code::Device, format!("{shown}: the device changed")),
            Err(text) => return stop(Code::Device, text),
        }

        let kind = if target.partition {
            Kind::Partition
        } else {
            Kind::Device
        };
        // the device's own record comes right before its entry, as the target of a file erase does.
        if let Some(log) = &log_file {
            log.target(&document::Target::device(
                &target.shown,
                target.partition,
                facts.size,
            ));
            if log.failed() {
                return log_failed();
            }
        }
        let entry = |done, overwritten, detail| log::Entry {
            path: &target.shown,
            kind,
            size: facts.size,
            done,
            overwritten,
            read_back: None,
            name_at_reboot: false,
            detail,
        };
        let mut buf = match fault_io!("device_buffer", buffer_for(facts.logical_block)) {
            Ok(buf) => buf,
            Err(err) => {
                let code = Code::of_io(&err, Code::Io);
                if let Some(log) = &log_file {
                    log.entry(&entry(Done::Failed, Some(false), Some(code.as_str())));
                }
                return stop(code, format!("{shown}: {err}"));
            }
        };
        let begun = std::time::Instant::now();
        match overwrite(file, facts.size, buf.as_mut_slice(), opts) {
            Ok(()) => {
                if let Some(log) = &log_file {
                    log.entry(&entry(Done::Erased, Some(true), None));
                }
                document::set_result(
                    index,
                    document::TargetResult::Erase(document::RunResult {
                        erased: 1,
                        ..document::RunResult::default()
                    }),
                );
                if !cli.quiet {
                    print(Stream::Stderr, &[devices[index].erased(begun.elapsed())]);
                }
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {
                if let Some(log) = &log_file {
                    let interrupted = Some(Code::Interrupted.as_str());
                    log.interrupted_entry(&entry(Done::Failed, None, interrupted));
                }
                failed_device(index);
                interrupted(
                    &target.shown,
                    format!(
                        "interrupted: {shown}: device partly overwritten, the data cannot be restored"
                    ),
                );
                return ExitCode::from(EXIT_INCOMPLETE);
            }
            Err(err) => {
                let code = Code::of_io(&err, Code::Io);
                if let Some(log) = &log_file {
                    log.entry(&entry(Done::Failed, None, Some(code.as_str())));
                }
                failed_device(index);
                let text = format!("{shown}: {}", crate::ui::error_reason(&err));
                crate::ui::refusal(code, Some(&target.shown), &during(text));
                return ExitCode::from(EXIT_INCOMPLETE);
            }
        }
    }

    if log_file.as_ref().is_some_and(|log| log.failed()) {
        ExitCode::from(EXIT_INCOMPLETE)
    } else {
        ExitCode::from(EXIT_DONE)
    }
}

/// a device the write started on and did not finish: it may be partly overwritten.
fn failed_device(index: usize) {
    document::set_result(
        index,
        document::TargetResult::Erase(document::RunResult {
            failed: 1,
            ..document::RunResult::default()
        }),
    );
}

/// an interrupt that stopped the run after a device was written.
fn interrupted(path: &std::path::Path, text: String) {
    crate::ui::failure!("{text}");
    document::error(Code::Interrupted, Some(path), text);
    document::interrupted();
}
