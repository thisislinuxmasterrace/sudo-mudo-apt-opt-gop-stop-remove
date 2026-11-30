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

const NAME: &str = "mudo";

// exit codes, documented in docs/reference.md. clap exits with 2 on a bad command line by itself.
const EXIT_INVALID: u8 = 1;
const EXIT_ARGS: u8 = 2;
const EXIT_DECLINED: u8 = 3;
const EXIT_INCOMPLETE: u8 = 4;

fn main() -> ExitCode {
    if let Err(err) = invocation::check() {
        crate::ui::failure!("mudo: {err}", err = crate::ui::error_reason(&err));
        return ExitCode::from(EXIT_INVALID);
    }
    let mut cli = cli::parse();
    // an explanation changes nothing, so every later step treats it as a dry run.
    cli.dry_run |= cli.explain;
    if cli.zero {
        let Some(passes) = cli.passes.checked_add(1) else {
            crate::ui::failure!("{NAME}: --zero needs room for one extra pass; reduce --passes");
            return ExitCode::from(EXIT_ARGS);
        };
        cli.passes = passes;
    }

    if !cfg!(windows) && cli.kill_holders {
        crate::ui::failure!("{NAME}: --kill-holders is only supported on windows");
        return ExitCode::from(EXIT_ARGS);
    }

    // the question after the list would read stdin, which the list has already used up.
    if cli.files_from.as_deref() == Some(Path::new("-")) && !cli.force && !cli.dry_run {
        crate::ui::failure!(
            "{NAME}: reading the list from stdin needs -f: the answer to the question cannot come from stdin"
        );
        return ExitCode::from(EXIT_ARGS);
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
                return ExitCode::from(EXIT_INVALID);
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
        None if paths.is_empty() => {
            crate::ui::failure!("{NAME}: no paths were given");
            ExitCode::from(EXIT_INVALID)
        }
        None => run_erase(&paths, &cli, &opts),
    }
}
