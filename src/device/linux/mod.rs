//! the linux erase of a whole disk or partition. `erase` resolves the targets, inspects them, asks for the
//! confirmation and writes. the steps live in the modules below.

mod facts;
mod log_check;
mod mounts;
mod summary;
mod sysfs;
mod target;
pub(crate) mod topology;
mod write;

use std::ffi::OsStr;
use std::io;
use std::path::PathBuf;
use std::process::ExitCode;

use crate::cli::Cli;
use crate::confirm::{self, NotConfirmed};
use crate::document::{self, Code};
use crate::erase::{self, Options};
use crate::log::{self, Done, Kind};
use crate::prompt;
use crate::run::fail;
use crate::ui::error::{Help, Message};
use crate::{EXIT_DONE, EXIT_INCOMPLETE, EXIT_STOPPED, NAME};

use facts::{inspect, layout_error};
use log_check::{check_log, check_open_log};
use summary::summary;
use target::{Target, overlap_error};
use write::{buffer_for, open_for_write, overwrite, unchanged};

const SECTOR: u64 = 512;
/// size of each write. a power of two, so it is a multiple of every logical block size it accepts.
const CHUNK: usize = 1024 * 1024;
/// the write buffer is aligned to at least a page, as `O_DIRECT` asks, and to the logical block size.
const ALIGN: usize = 4096;

pub(super) fn erase(paths: &[PathBuf], cli: &Cli, opts: &Options) -> ExitCode {
    let mut targets = Vec::new();
    let mut invalid = false;
    for shown in paths {
        match Target::resolve(shown) {
            Ok(target) => targets.push(target),
            Err(err) => {
                fail(Code::Device, Some(shown), err);
                invalid = true;
            }
        }
    }
    if invalid {
        return ExitCode::from(EXIT_STOPPED);
    }
    if let Some(err) = overlap_error(&targets) {
        fail(Code::Device, None, err);
        return ExitCode::from(EXIT_STOPPED);
    }

    let mut states = Vec::new();
    let mut refused = false;
    for target in &targets {
        let shown = crate::ui::shown(&target.shown);
        let facts = match inspect(target) {
            Ok(facts) => facts,
            Err(err) => {
                fail(Code::Device, Some(&target.shown), format!("{shown}: {err}"));
                return ExitCode::from(EXIT_STOPPED);
            }
        };
        if let Some(err) = layout_error(&facts) {
            fail(Code::Device, Some(&target.shown), format!("{shown}: {err}"));
            return ExitCode::from(EXIT_STOPPED);
        }
        if cli.verbose {
            crate::ui::section("device advice", true);
            crate::ui::message!(plain, "  {}:", crate::ui::shown(&target.shown));
            for line in super::advice::lines(target.partition, !facts.reported_rotating()) {
                crate::ui::message!(plain, "  - {line}");
            }
        }
        for problem in facts.problems() {
            if cli.allow_protected {
                crate::ui::message!(
                    flag_warning,
                    "{NAME}: warning: {shown}: {problem}, erasing it because --i-know-what-i-am-doing was given"
                );
            } else {
                fail(
                    Code::Device,
                    Some(&target.shown),
                    format!(
                        "{shown}: {problem}, refusing to erase it (--i-know-what-i-am-doing allows it)"
                    ),
                );
                refused = true;
            }
        }
        states.push(facts);
    }
    if refused {
        return ExitCode::from(EXIT_STOPPED);
    }

    if let Some(log_path) = &cli.log
        && !cli.dry_run
        && let Err(err) = check_log(log_path, paths, &targets)
    {
        fail(err.code, Some(log_path), &err);
        return ExitCode::from(EXIT_STOPPED);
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

    if cli.dry_run {
        if cli.log.is_some() {
            crate::ui::message!(warning, "note: --log is not written by --dry-run");
        }
        if cli.json {
            return ExitCode::from(EXIT_DONE);
        }
        for (target, facts) in targets.iter().zip(&states) {
            crate::ui::section("dry run: would erase device", false);
            crate::ui::stdout_line(format_args!("  {}", crate::ui::shown(&target.shown)));
            crate::ui::section("summary", false);
            for line in summary(target, facts) {
                crate::ui::stdout_line(format_args!("  {line}"));
            }
        }
        return ExitCode::from(EXIT_DONE);
    }

    // the path is typed at the keyboard: a pipe cannot answer it, and -y does not skip it. without -y
    // the run has already stopped at this check; with -y it is a usage error found here, still before
    // anything is written.
    if !prompt::can_ask() {
        return crate::ui::report(
            Code::NeedsTerminal,
            &crate::no_terminal(Help::fix(Message::text(
                "run it from a terminal: a device is erased only after its path is typed, and -y does not skip that",
            ))),
        );
    }
    // every device is asked for by its path, so its screen is shown even with -y and --json.
    crate::ui::set_errors_only(false);
    if cli.yes {
        crate::ui::message!(
            warning,
            "note: -y does not skip the confirmation for devices: each one is asked for by its path"
        );
    }
    // opened before the questions, so a missing permission is reported before anything is asked.
    let mut files = Vec::new();
    for target in &targets {
        match open_for_write(target, cli.allow_protected) {
            Ok(file) => files.push(file),
            Err(err) => {
                fail(Code::Device, Some(&target.shown), err);
                return ExitCode::from(EXIT_STOPPED);
            }
        }
    }

    // installed before the questions: a signal there ends the run with nothing erased.
    let _interrupts = match crate::run::start_interrupt_guard() {
        Ok(guard) => guard,
        Err(code) => return code,
    };
    for (target, facts) in targets.iter().zip(&states) {
        crate::ui::section("device", true);
        crate::ui::message!(plain, "the following device will be irreversibly erased:");
        for line in summary(target, facts) {
            crate::ui::message!(plain, "  {line}");
        }
        let question = format!(
            "type the device path ({}) to erase it:",
            crate::ui::shown_str(&target.typed)
        );
        crate::ui::message!();
        if let Err(reason) = confirm::typed(
            &format!("{question} "),
            OsStr::new(&target.typed),
            "device path",
        ) {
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

    for (index, ((target, facts), file)) in targets
        .iter()
        .zip(&states)
        .zip(files.iter_mut())
        .enumerate()
    {
        let shown = crate::ui::shown(&target.shown);
        let rest = if index == 0 {
            "no device was written"
        } else {
            "this device and any later targets were not erased"
        };
        if log_file.as_ref().is_some_and(|log| log.failed()) {
            crate::ui::failure!("{NAME}: the log could not be written: {rest}");
            return ExitCode::from(EXIT_INCOMPLETE);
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
                fail(
                    Code::Device,
                    Some(&target.shown),
                    format!(
                        "{shown}: device state changed while waiting for confirmation, nothing was written"
                    ),
                );
                return ExitCode::from(EXIT_STOPPED);
            }
            Ok(false) => {
                fail(
                    Code::Device,
                    Some(&target.shown),
                    format!(
                        "{shown}: device state changed; this device and any later targets were not erased"
                    ),
                );
                return ExitCode::from(EXIT_INCOMPLETE);
            }
            Err(err) if index == 0 => {
                fail(Code::Device, Some(&target.shown), err);
                return ExitCode::from(EXIT_STOPPED);
            }
            Err(err) => {
                fail(
                    Code::Device,
                    Some(&target.shown),
                    format!("{err}; this device and any later targets were not erased"),
                );
                return ExitCode::from(EXIT_INCOMPLETE);
            }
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
                crate::ui::failure!("{NAME}: the log could not be written: {rest}");
                // before the first device nothing has been written yet.
                return ExitCode::from(if index == 0 {
                    EXIT_STOPPED
                } else {
                    EXIT_INCOMPLETE
                });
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
                if let Some(log) = &log_file {
                    let code = Code::of_io(&err, Code::Io).as_str();
                    log.entry(&entry(Done::Failed, Some(false), Some(code)));
                }
                fail(
                    Code::of_io(&err, Code::Io),
                    Some(&target.shown),
                    format!("{shown}: {err}; {rest}"),
                );
                return ExitCode::from(if index == 0 {
                    EXIT_STOPPED
                } else {
                    EXIT_INCOMPLETE
                });
            }
        };
        if cli.verbose {
            crate::ui::message!(info, "erasing {shown} (1 pass)");
        }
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
                crate::ui::section("result", true);
                crate::ui::message!(success, "erased {shown} (1 pass)");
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
                if let Some(log) = &log_file {
                    let code = Code::of_io(&err, Code::Io).as_str();
                    log.entry(&entry(Done::Failed, None, Some(code)));
                }
                failed_device(index);
                fail(
                    Code::of_io(&err, Code::Io),
                    Some(&target.shown),
                    format!("{shown}: {err}"),
                );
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
