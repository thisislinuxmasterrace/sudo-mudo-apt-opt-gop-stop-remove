//! the `check` run: looks at every path the way the card of an erase does and reports the copies
//! of known kinds on stdout. it changes nothing, asks nothing and erases nothing; its exit code
//! says whether a copy counts (5), every detector answered and none does (0), or some check gave
//! no full answer (6).

use std::path::PathBuf;
use std::process::ExitCode;

use super::refusal;
use super::screen::print_lines;
use crate::card::{Card, Ending};
use crate::cli::Cli;
use crate::document::{self, Code};
use crate::ui::shown;
use crate::ui::stream::Stream;
use crate::{EXIT_DONE, EXIT_FOUND, EXIT_NOT_CHECKED, EXIT_STOPPED, preview};

pub fn run_check(paths: &[PathBuf], cli: &Cli, fail_on: &[&'static str]) -> ExitCode {
    document::set_fail_on(fail_on.to_vec());
    // every path must be there before anything is looked at; nothing else is refused, since
    // nothing is erased: protected paths, roots and mount points are looked at like the rest.
    let mut missing = false;
    for path in paths {
        if let Err(err) = std::fs::symlink_metadata(path) {
            let text = format!("{}: {err}", shown(path));
            crate::ui::refusal(
                Code::of_io(&err, Code::Io),
                Some(path),
                &refusal::plain(text),
            );
            missing = true;
        }
    }
    if missing {
        return ExitCode::from(EXIT_STOPPED);
    }

    let quiet = cli.quiet || crate::ui::errors_only();
    let checking = crate::progress::checking(quiet);
    let probes = crate::probes::start(paths);
    let parts = preview::summarize_for_check(paths, &cli.exclude);
    probes.join();
    #[cfg(target_os = "linux")]
    let _report_cache = crate::storage::mountinfo::cache_reports();
    let card = Card::build(paths, &parts, &cli.exclude, false, Vec::new()).for_check();
    drop(checking);
    let report = card.check(fail_on);
    if cli.json {
        let targets = card
            .targets
            .iter()
            .map(|target| {
                document::Target::check(&target.report, target.summary, &target.copies, &|copy| {
                    report.fails(copy)
                })
            })
            .collect();
        document::set_targets(
            targets,
            Some(document::Totals::of(paths.len(), &preview::total(&parts))),
        );
    } else if cli.quiet {
        print_lines(Stream::Stdout, &report.quiet_lines());
    } else {
        print_lines(Stream::Stdout, &report.lines(cli.verbose));
    }
    ExitCode::from(match report.ending() {
        Ending::NoneFound => EXIT_DONE,
        Ending::Found(_) => EXIT_FOUND,
        Ending::NotFullyChecked(_) => EXIT_NOT_CHECKED,
    })
}
