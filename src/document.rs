//! the `--json` document, schema version 2: exactly one line on stdout for every exit, refusals and
//! usage errors included. the two exits without one are help, which prints its text, and a second
//! signal (exit code 130), which ends the process at once. the run adds its parts as it goes, and
//! `finish` prints the document with the exit code.

mod code;
mod key;
mod target;
#[cfg(test)]
mod tests;

pub(crate) use code::{Code, Refusal};
pub(crate) use target::{RunResult, Target, TargetResult, Totals};

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::json;

/// the major version of the document. fields and enum values may be added within a version; a
/// rename or a removal raises it.
pub(crate) const SCHEMA_VERSION: u64 = 2;

/// what the run was asked to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// an error came before the mode was known.
    None,
    Erase,
    FreeSpace,
    Check,
    Device,
    Version,
}

impl Mode {
    /// the `mode` value, also written in the `start` record of the log.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Erase => "erase",
            Self::FreeSpace => "free_space",
            Self::Check => "check",
            Self::Device => "device",
            Self::Version => "version",
        }
    }
}

/// how the run ended, read from the exit code: each code has one meaning in every mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Previewed,
    Done,
    Declined,
    Refused,
    UsageError,
    Incomplete,
    Interrupted,
    NoneFound,
    Found,
    NotFullyChecked,
}

impl Outcome {
    fn of(code: u8, mode: Mode, dry_run: bool, interrupted: bool) -> Self {
        match code {
            crate::EXIT_DONE if mode == Mode::Check => Self::NoneFound,
            crate::EXIT_FOUND => Self::Found,
            crate::EXIT_NOT_CHECKED => Self::NotFullyChecked,
            crate::EXIT_DONE if dry_run => Self::Previewed,
            crate::EXIT_DONE => Self::Done,
            crate::EXIT_USAGE => Self::UsageError,
            crate::EXIT_NOT_CONFIRMED => Self::Declined,
            crate::EXIT_INCOMPLETE if interrupted => Self::Interrupted,
            crate::EXIT_INCOMPLETE => Self::Incomplete,
            _ => Self::Refused,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Previewed => "previewed",
            Self::Done => "done",
            Self::Declined => "declined",
            Self::Refused => "refused",
            Self::UsageError => "usage_error",
            Self::Incomplete => "incomplete",
            Self::Interrupted => "interrupted",
            Self::NoneFound => "none_found",
            Self::Found => "found",
            Self::NotFullyChecked => "not_fully_checked",
        }
    }
}

/// one `errors[]` item. `message` is the human error without the program name.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ErrorRecord {
    code: Code,
    path: Option<PathBuf>,
    message: String,
    help: Option<String>,
}

#[derive(Debug)]
struct Document {
    mode: Mode,
    dry_run: bool,
    /// an interrupt ended the run after something changed.
    interrupted: bool,
    /// the kinds a `check` run fails on, in the order given.
    fail_on: Option<Vec<&'static str>>,
    targets: Vec<Target>,
    totals: Option<Totals>,
    errors: Vec<ErrorRecord>,
}

impl Document {
    const EMPTY: Self = Self {
        mode: Mode::None,
        dry_run: false,
        interrupted: false,
        fail_on: None,
        targets: Vec::new(),
        totals: None,
        errors: Vec::new(),
    };

    fn render(&self, code: u8) -> String {
        let mut out = String::from("{");
        json::push_u64_field(&mut out, "schema_version", SCHEMA_VERSION);
        out.push_str(",\"tool_version\":");
        json::push_str(&mut out, env!("CARGO_PKG_VERSION"));
        out.push_str(",\"mode\":");
        json::push_str(&mut out, self.mode.as_str());
        out.push_str(",\"dry_run\":");
        out.push_str(json::bool_str(self.dry_run));
        out.push_str(",\"outcome\":");
        json::push_str(
            &mut out,
            Outcome::of(code, self.mode, self.dry_run, self.interrupted).as_str(),
        );
        out.push(',');
        json::push_u64_field(&mut out, "exit_code", u64::from(code));
        if let Some(kinds) = &self.fail_on {
            out.push_str(",\"fail_on\":[");
            for (index, kind) in kinds.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                json::push_str(&mut out, kind);
            }
            out.push(']');
        }
        out.push_str(",\"targets\":[");
        for (index, target) in self.targets.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            target.write(&mut out);
        }
        out.push_str("],\"totals\":");
        match &self.totals {
            Some(totals) => totals.write(&mut out),
            None => out.push_str("null"),
        }
        out.push_str(",\"errors\":[");
        for (index, error) in self.errors.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            out.push_str("{\"code\":");
            json::push_str(&mut out, error.code.as_str());
            out.push(',');
            match &error.path {
                Some(path) => json::push_path_fields(&mut out, path),
                None => out.push_str("\"path\":null"),
            }
            out.push_str(",\"message\":");
            json::push_str(&mut out, &error.message);
            out.push_str(",\"help\":");
            match &error.help {
                Some(help) => json::push_str(&mut out, help),
                None => out.push_str("null"),
            }
            out.push('}');
        }
        out.push_str("]}");
        out
    }
}

static WANTED: AtomicBool = AtomicBool::new(false);
static DOCUMENT: Mutex<Document> = Mutex::new(Document::EMPTY);

/// the document is plain data: a panic elsewhere cannot leave it half written, so a poisoned lock
/// is still read.
fn document() -> MutexGuard<'static, Document> {
    DOCUMENT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// whether `--json` is among the arguments, looked for before sudo and the five words are
/// checked, so that their errors are a document too. arguments after `--` are paths.
pub(crate) fn asked(args: impl IntoIterator<Item = OsString>) -> bool {
    args.into_iter()
        .skip(1)
        .take_while(|arg| arg != "--")
        .any(|arg| arg == "--json")
}

pub(crate) fn start(wanted: bool) {
    WANTED.store(wanted, Ordering::Relaxed);
}

/// whether this run prints a document.
pub(crate) fn wanted() -> bool {
    WANTED.load(Ordering::Relaxed)
}

pub(crate) fn set_mode(mode: Mode, dry_run: bool) {
    let mut document = document();
    document.mode = mode;
    document.dry_run = dry_run;
}

/// the kinds a `check` run fails on, for its `fail_on` field.
pub(crate) fn set_fail_on(kinds: Vec<&'static str>) {
    document().fail_on = Some(kinds);
}

/// records an error; `message` is what the human line says after the program name.
pub(crate) fn error(code: Code, path: Option<&Path>, message: impl Into<String>) {
    record(code, path, message.into(), None);
}

/// records an error with the fix the human output gives.
pub(crate) fn error_with_help(
    code: Code,
    path: Option<&Path>,
    message: impl Into<String>,
    help: impl Into<String>,
) {
    record(code, path, message.into(), Some(help.into()));
}

fn record(code: Code, path: Option<&Path>, message: String, help: Option<String>) {
    if !wanted() {
        return;
    }
    document().errors.push(ErrorRecord {
        code,
        path: path.map(Path::to_path_buf),
        message,
        help,
    });
}

/// how many errors were recorded so far: the run compares it before and after one target.
pub(crate) fn error_count() -> usize {
    document().errors.len()
}

/// the errors with `code` recorded after the first `since`.
pub(crate) fn errors_since(since: usize, code: Code) -> u64 {
    document()
        .errors
        .iter()
        .skip(since)
        .filter(|error| error.code == code)
        .count() as u64
}

/// the targets as the run sees them before anything is changed, and their totals.
pub(crate) fn set_targets(targets: Vec<Target>, totals: Option<Totals>) {
    if !wanted() {
        return;
    }
    let mut document = document();
    document.targets = targets;
    document.totals = totals;
}

/// what the run did with the target at `index`.
pub(crate) fn set_result(index: usize, result: TargetResult) {
    if let Some(target) = document().targets.get_mut(index) {
        target.result = Some(result);
    }
}

/// an interrupt stopped the run after something changed.
pub(crate) fn interrupted() {
    document().interrupted = true;
}

/// the exit code describes the operation. a reader can close its pipe early, but a failed
/// save needs a diagnostic even in quiet mode.
pub(crate) fn finish(code: ExitCode) -> ExitCode {
    if wanted() {
        let line = document().render(number(code));
        let mut out = std::io::stdout().lock();
        if let Err(err) = writeln!(out, "{line}").and_then(|()| out.flush())
            && err.kind() != std::io::ErrorKind::BrokenPipe
        {
            let _ = writeln!(
                std::io::stderr().lock(),
                "error: could not write the complete json result: {}",
                crate::ui::error_reason(&err)
            );
        }
    }
    code
}

/// the `outcome` and the number of an exit code, as the document gives them: the log's `end`
/// record says the same.
pub(crate) fn outcome(code: ExitCode) -> (&'static str, u8) {
    let number = number(code);
    let document = document();
    (
        Outcome::of(
            number,
            document.mode,
            document.dry_run,
            document.interrupted,
        )
        .as_str(),
        number,
    )
}

/// the document as `finish` prints it, for the tests that run an erase in a process of their own.
#[cfg(all(test, unix))]
pub(crate) fn rendered(code: ExitCode) -> String {
    document().render(number(code))
}

/// `ExitCode` cannot be read back, so the code is found among the ones the program returns. every
/// run returns one of these; a second signal never gets here.
fn number(code: ExitCode) -> u8 {
    [
        crate::EXIT_DONE,
        crate::EXIT_STOPPED,
        crate::EXIT_USAGE,
        crate::EXIT_NOT_CONFIRMED,
        crate::EXIT_INCOMPLETE,
        crate::EXIT_FOUND,
        crate::EXIT_NOT_CHECKED,
    ]
    .into_iter()
    .find(|&number| ExitCode::from(number) == code)
    .unwrap_or(crate::EXIT_STOPPED)
}
