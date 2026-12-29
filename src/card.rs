//! the card: the one screen before an erase. a dry run prints it on stdout and ends with `dry run:
//! nothing was erased`; a run with the question prints it on stderr with the question after it; a
//! run with `-y` prints it on stderr and erases. it names the targets, the copies of known kinds,
//! the verdict about overwriting in place and what was not checked, in that order. `?` at the
//! question and `-v` add the depth view (`depth`). every part has a line budget, so the question
//! fits in an 80 by 24 terminal; what does not fit is counted and listed by the depth view.

mod check;
mod copies;
mod depth;
mod free_space;
pub(crate) mod layout;
mod question;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use crate::assessment::known_copies::{self, KnownCopies, KnownCopy};
use crate::assessment::not_checked::{self, CouldNotCheck, NotChecked};
use crate::assessment::report::TargetReport;
use crate::assessment::target::{self, TargetKind};
use crate::preview::{Summary, human_bytes};
use crate::ui::glyph::Glyph;
use crate::ui::paint::Paint;
use crate::ui::{count, count_grouped, shown};
use layout::{Line, glyph, label, verdict_glyph, words};

pub(crate) use check::Ending;
pub(crate) use depth::free_space_preview;
pub(crate) use free_space::FreeSpace;
pub(crate) use layout::render;
#[cfg(test)]
use question::typeable;
pub(crate) use question::{Question, Typed};

/// targets named before `and N more`.
const SHOWN_TARGETS: usize = 3;
/// rows of fact lines under the targets at 80 columns, for the whole card.
const FACT_ROWS: usize = 2;
/// `--exclude` patterns the fact line names before `and N more`.
const SHOWN_PATTERNS: usize = 3;
/// kinds of copies before `and N more`.
const SHOWN_COPIES: usize = 3;
/// rows of the copies block at 80 columns, its heading, actions, commands and `and N more`
/// included.
const COPY_LINES: usize = 7;
/// verdict lines: the worst one, with the number of other verdicts at its end.
const SHOWN_VERDICTS: usize = 1;

/// what follows the card, which decides how the hidden part is reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// the question: `?` lists everything.
    Question,
    /// a dry run or `-y`: `-v` lists everything.
    NoQuestion,
    /// `-v` was given: the details under the card list everything.
    Detailed,
}

impl Mode {
    /// `Detailed` under `-v`, otherwise `plain`.
    pub(crate) fn or_detailed(plain: Self, verbose: bool) -> Self {
        if verbose { Self::Detailed } else { plain }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::Question => "? lists them",
            Self::NoQuestion => "-v lists them",
            Self::Detailed => "listed below",
        }
    }
}

/// one command-line target: what its walk counted, its report and its copies.
pub(crate) struct Target<'a> {
    /// as given, normalized.
    pub(crate) path: &'a Path,
    pub(crate) summary: &'a Summary,
    pub(crate) report: TargetReport,
    /// every copy found, as the json document lists them.
    pub(crate) copies: KnownCopies,
    /// sorted paths of copies this run erases too, as another target or inside one.
    erased_here: Vec<PathBuf>,
}

impl Target<'_> {
    fn kind(&self) -> TargetKind {
        self.report.facts.kind
    }

    fn mark_erased(
        &mut self,
        erased: &[(PathBuf, bool)],
        desktop: &copies::Covered<'_>,
        excludes: &[String],
    ) {
        self.erased_here = self
            .copies
            .copies
            .iter()
            .filter_map(|copy| {
                let path = copy_path(copy)?;
                let covered = if matches!(copy, KnownCopy::EditorBackup { .. }) {
                    erased_by_run(path, erased, excludes)
                } else {
                    desktop.contains(path)
                };
                covered.then_some(path)
            })
            .cloned()
            .collect();
        self.erased_here.sort_unstable();
    }

    /// a target can have thousands of entries in the trash.
    fn shown_copies(&self) -> impl Iterator<Item = &KnownCopy> {
        self.copies.copies.iter().filter(|copy| {
            copy_path(copy).is_none_or(|path| self.erased_here.binary_search(path).is_err())
        })
    }

    /// the path a reader recognizes wherever the command ran.
    fn absolute(&self) -> PathBuf {
        crate::paths::absolute_as_given(self.path)
    }

    fn line(&self, indent: usize) -> Line {
        Line::Target {
            indent,
            path: shown(&self.absolute()),
            counts: self.counts(),
        }
    }

    /// `2.1 mib` for a file; `1,204 files, 87 directories, 2.3 gib` for a tree.
    fn counts(&self) -> String {
        let summary = self.summary;
        match self.kind() {
            TargetKind::File => human_bytes(summary.bytes),
            TargetKind::Link => "link".to_owned(),
            TargetKind::Other => "special file".to_owned(),
            TargetKind::Dir => {
                let mut parts: Vec<String> = [
                    (summary.files, "file", "files"),
                    (summary.dirs, "directory", "directories"),
                    (summary.links, "link", "links"),
                ]
                .into_iter()
                .filter(|(n, _, _)| *n > 0)
                .map(|(n, one, many)| count_grouped(n, one, many))
                .collect();
                if summary.files > 0 || summary.bytes > 0 {
                    parts.push(human_bytes(summary.bytes));
                }
                parts.join(", ")
            }
        }
    }

    /// the `· <fact>` lines under the target, every one of them: what `--exclude` keeps (naming up
    /// to `limit` of its patterns), hard links, compressed files and the keys that protect the
    /// target.
    fn facts(&self, excludes: &[String], limit: usize) -> Vec<String> {
        let summary = self.summary;
        let mut facts = Vec::new();
        if summary.excluded > 0 {
            let mut patterns: Vec<String> = excludes
                .iter()
                .take(limit)
                .map(|pattern| crate::ui::shown_str(pattern))
                .collect();
            if excludes.len() > limit {
                patterns.push(format!("and {} more", excludes.len() - limit));
            }
            let mut fact = format!("kept by --exclude: {}", patterns.join(", "));
            if self.kind() == TargetKind::Dir && summary.kept_dirs > 0 {
                let name = self
                    .path
                    .file_name()
                    .map_or_else(|| shown(self.path), |name| shown(Path::new(name)));
                fact.push_str(&format!("; {name} itself stays"));
            }
            facts.push(fact);
        }
        if let Some(fact) = self.hard_links() {
            facts.push(fact);
        }
        facts.extend(self.report.fact_lines());
        facts
    }

    /// where the other names of hard-linked files are: names inside the tree are erased with it,
    /// names elsewhere stay and lose the content.
    fn hard_links(&self) -> Option<String> {
        let summary = self.summary;
        if summary.hard_linked == 0 {
            return None;
        }
        if self.kind() != TargetKind::Dir {
            return Some("the file has other names (hard links); they lose its content too".into());
        }
        let outside = summary
            .hard_linked
            .saturating_sub(summary.hard_linked_inside);
        let files = |n| {
            let verb = if n == 1 { "has" } else { "have" };
            format!("{} {verb}", count(n, "file", "files"))
        };
        Some(if outside == 0 {
            format!(
                "{} other names inside this tree (hard links)",
                files(summary.hard_linked)
            )
        } else if summary.coverage_limited {
            // under root without the override the erase keeps such a file (`hard_link_rule`).
            format!(
                "{} other names outside this tree (hard links): kept without --i-know-what-i-am-doing",
                files(outside)
            )
        } else {
            format!(
                "{} other names outside this tree (hard links), emptied too",
                files(outside)
            )
        })
    }
}

/// everything the card says about one run.
pub(crate) struct Card<'a> {
    pub(crate) targets: Vec<Target<'a>>,
    excludes: &'a [String],
    /// a dry run with `--log`: the log is not written, and the card says so.
    log_not_written: bool,
}

impl<'a> Card<'a> {
    /// reads the facts of every validated target, judges it with the counts of its walk and looks
    /// for its copies. one copies pass serves the whole run, so each repository keeps one git
    /// time budget. the volume probes must have been joined.
    pub(crate) fn build(
        paths: &'a [PathBuf],
        parts: &'a [Summary],
        excludes: &'a [String],
        log_not_written: bool,
        repeats: Vec<(PathBuf, PathBuf)>,
    ) -> Self {
        let mut pass = known_copies::Pass::with_repeats(repeats);
        let targets = paths
            .iter()
            .zip(parts)
            .map(|(path, summary)| {
                let facts = target::observe(path);
                let copies = pass.find(path, &facts, summary);
                let report = TargetReport::from_facts(
                    path,
                    facts,
                    summary,
                    copies.found(),
                    copies.could_not_check.clone(),
                );
                Target {
                    path,
                    summary,
                    report,
                    copies,
                    erased_here: Vec::new(),
                }
            })
            .collect();
        Self {
            targets,
            excludes,
            log_not_written,
        }
    }

    /// only the erase can take a copy with it. compare desktop names against
    /// the parents retained before the walk, even for paths given via aliases.
    pub(crate) fn for_erase<'b>(mut self, real: impl Iterator<Item = &'b Path>) -> Self {
        let erased: Vec<_> = self
            .targets
            .iter()
            .map(|target| (target.absolute(), target.kind() == TargetKind::Dir))
            .collect();
        let desktop = copies::Covered::new(&self.targets, real);
        for target in &mut self.targets {
            target.mark_erased(&erased, &desktop, self.excludes);
        }
        self
    }

    /// a copy tied to a target was found, so the question says `anyway`. snapshots, the verdict
    /// and checks that could not run never do: they would ask it on almost every run.
    pub(crate) fn anyway(&self) -> bool {
        self.targets
            .iter()
            .any(|target| target.shown_copies().any(|copy| copy.fails()))
    }

    /// every target is a tree whose every entry `--exclude` keeps.
    pub(crate) fn nothing_to_erase(&self) -> bool {
        !self.targets.is_empty()
            && self.targets.iter().all(|target| {
                let summary = target.summary;
                target.kind() == TargetKind::Dir
                    && summary.excluded > 0
                    && !summary.coverage_limited
                    && !summary.depth_limited
                    && summary.other + summary.skipped + summary.refused + summary.unreadable == 0
                    && summary.objects() == summary.kept_dirs
            })
    }

    /// `nothing to erase: every entry under <name> matches --exclude`.
    pub(crate) fn nothing_to_erase_lines(&self) -> Vec<Line> {
        let under = match self.targets.as_slice() {
            [only] => only
                .path
                .file_name()
                .map_or_else(|| shown(only.path), |name| shown(Path::new(name))),
            _ => "these paths".to_owned(),
        };
        vec![Line::item(
            0,
            vec![
                label("nothing to erase:", Paint::Warn),
                words(format!(" every entry under {under} matches --exclude")),
            ],
        )]
    }

    /// the card without the question: targets, facts, copies, verdict, not checked.
    pub(crate) fn lines(&self, mode: Mode) -> Vec<Line> {
        let hint = mode.hint();
        let mut lines = Vec::new();
        // facts while their rows at 80 columns fit; the first one is always shown.
        let mut facts_left = Some(FACT_ROWS);
        for target in self.targets.iter().take(SHOWN_TARGETS) {
            lines.push(target.line(2));
            for fact in target.facts(self.excludes, SHOWN_PATTERNS) {
                let Some(left) = facts_left else { break };
                let line = Line::item(4, vec![glyph(Glyph::Fact), words(format!(" {fact}"))]);
                let rows = layout::rows(std::slice::from_ref(&line));
                if rows > left && left < FACT_ROWS {
                    facts_left = None;
                    break;
                }
                lines.push(line);
                facts_left = left.checked_sub(rows).filter(|left| *left > 0);
            }
        }
        if self.targets.len() > SHOWN_TARGETS {
            lines.push(Line::text(
                2,
                format!("and {} more ({hint})", self.targets.len() - SHOWN_TARGETS),
            ));
        }
        lines.push(Line::Blank);
        lines.extend(copies::card_lines(self, hint));
        lines.extend(self.verdict_lines(hint));
        lines.push(Line::text(2, self.not_checked_line()));
        if self.log_not_written {
            lines.push(Line::text(2, "--log is not written in a dry run"));
        }
        lines
    }

    /// the depth view: every target, copy, fact and command, and everything not checked.
    pub(crate) fn depth(&self) -> Vec<Line> {
        depth::lines(self)
    }

    /// the copies a finished erase left, per target that has any.
    pub(crate) fn still_there(&self) -> Vec<(PathBuf, Vec<String>)> {
        self.targets
            .iter()
            .map(|target| (target.absolute(), copies::still_there(target)))
            .filter(|(_, items)| !items.is_empty())
            .collect()
    }

    /// targets with the same verdict line share one, the worst first.
    fn verdict_lines(&self, hint: &str) -> Vec<Line> {
        let mut groups: Vec<(u8, Glyph, String, u64)> = Vec::new();
        for target in &self.targets {
            let line = target.report.verdict_line();
            match groups.iter_mut().find(|group| group.2 == line.text) {
                Some(group) => group.3 += 1,
                None => groups.push((
                    severity(target.report.verdict.row()),
                    line.glyph,
                    line.text,
                    1,
                )),
            }
        }
        groups.sort_by_key(|group| group.0);
        let several = self.targets.len() > 1;
        let hidden = groups.len().saturating_sub(SHOWN_VERDICTS);
        groups
            .iter()
            .take(SHOWN_VERDICTS)
            .enumerate()
            .map(|(index, (_, glyph, text, paths))| {
                let mut text = format!(" {text}");
                if several {
                    text.push_str(&format!(" ({})", count(*paths, "path", "paths")));
                }
                if hidden > 0 && index + 1 == SHOWN_VERDICTS {
                    text.push_str(&format!(", and {hidden} more ({hint})"));
                }
                Line::item(2, vec![verdict_glyph(*glyph), words(text)])
            })
            .collect()
    }

    /// what no target of the run had checked, could-not-check first.
    fn not_checked(&self) -> (Vec<CouldNotCheck>, Vec<NotChecked>) {
        let could = not_checked::merged_could_not(
            self.targets
                .iter()
                .map(|target| target.report.could_not_check.as_slice()),
        );
        let items = not_checked::merged(
            self.targets
                .iter()
                .map(|target| target.report.not_checked.as_slice()),
        );
        (could, items)
    }

    /// `not checked: <2-4 items>[, and N more]` for the whole run.
    pub(crate) fn not_checked_line(&self) -> String {
        let (could, items) = self.not_checked();
        not_checked::line(&could, &items)
    }
}

/// the copy itself, when it has a local path that the run can erase.
fn copy_path(copy: &KnownCopy) -> Option<&PathBuf> {
    match copy {
        KnownCopy::EditorBackup { path }
        | KnownCopy::TrashEntry { path, .. }
        | KnownCopy::Thumbnail { path, .. } => Some(path),
        _ => None,
    }
}

/// a copy this run erases too: another target, or an entry of a tree target that no `--exclude`
/// pattern keeps, itself or a directory above it. `erased` holds each target's absolute path and
/// whether it is a tree.
fn erased_by_run(copy: &Path, erased: &[(PathBuf, bool)], excludes: &[String]) -> bool {
    erased.iter().any(|(path, tree)| {
        if copy == path {
            return true;
        }
        let Some(rel) = copy.strip_prefix(path).ok().filter(|_| *tree) else {
            return false;
        };
        let mut inside = PathBuf::new();
        !rel.components().any(|part| {
            inside.push(part);
            crate::erase::is_excluded(excludes, &inside)
        })
    })
}

/// the rank of a verdict row on the card, lowest shown first. the rows of the levels table are in
/// the order they are evaluated for one target, where a link or a placeholder decides before the
/// volume is looked at. across targets the worst reason wins: a link and a name-only placeholder
/// touch no data, so their neutral lines rank after every line about overwriting data.
fn severity(row: u8) -> u8 {
    match row {
        1 => u8::MAX,
        2 => u8::MAX - 1,
        row => row,
    }
}
