//! the report of `check`: each target's path and the copies of known kinds found for it, what was
//! not checked, and one line with the result. nothing is erased, so there is no question; the
//! verdict about each volume is printed only with `-v`, and the json document always has it.

use super::copies;
use super::layout::{Line, label, verdict_glyph, whole, words};
use super::{Card, Target};
use crate::assessment::known_copies::KnownCopy;
use crate::assessment::not_checked::{CouldNotCheck, NotChecked};
use crate::assessment::target::TargetKind;
use crate::ui::paint::Paint;
use crate::ui::{count, shown};

/// how a check ends; each ending has its exit code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Ending {
    /// every detector answered, and no copy counts: exit 0.
    NoneFound,
    /// a copy that counts was found for this many targets: exit 5, even when a check gave no
    /// answer.
    Found(usize),
    /// no copy counts, but these checks gave no full answer: exit 6.
    NotFullyChecked(Vec<String>),
}

/// a card read as the report of `check`, with the kinds it fails on.
pub(crate) struct Check<'c, 'a> {
    card: &'c Card<'a>,
    fail_on: &'c [&'static str],
}

impl<'a> Card<'a> {
    /// the card of a check. nothing is erased, so no editor backup is left out as erased by the
    /// run, the editor backups inside a tree are copies too, and the not-checked item about
    /// overwriting in place is dropped.
    pub(crate) fn for_check(mut self) -> Self {
        for target in &mut self.targets {
            target.erased_here.clear();
            let gaps = &target.report.could_not_check;
            if target.kind() == TargetKind::Dir
                && target.summary.dirs > 0
                && !gaps.contains(&CouldNotCheck::PathCopies)
            {
                // the walk meets entries in the order the filesystem lists them.
                let mut backups: Vec<_> = target
                    .summary
                    .backups
                    .iter()
                    .map(|path| crate::paths::absolute_as_given(path))
                    .collect();
                backups.sort();
                target.copies.copies.extend(
                    backups
                        .into_iter()
                        .map(|path| KnownCopy::EditorBackup { path }),
                );
                target.copies.ran.editor_backups = true;
            }
            target
                .report
                .not_checked
                .retain(|item| *item != NotChecked::EarlierVersionsInFreeSpace);
        }
        self
    }

    /// the report of a check that fails on `fail_on`, the json names of the kinds.
    pub(crate) fn check<'c>(&'c self, fail_on: &'c [&'static str]) -> Check<'c, 'a> {
        Check {
            card: self,
            fail_on,
        }
    }
}

impl Check<'_, '_> {
    /// a copy counts when its kind is named and it is tied to the target. snapshots belong to a
    /// volume or subvolume, so they count whenever `snapshots` is named.
    pub(crate) fn fails(&self, copy: &KnownCopy) -> bool {
        self.fail_on.contains(&copy.kind())
            && (copy.fails() || matches!(copy, KnownCopy::Snapshots { .. }))
    }

    fn counts(&self, target: &Target<'_>) -> bool {
        target.copies.copies.iter().any(|copy| self.fails(copy))
    }

    /// the checks that gave no full answer, as far as the kinds named depend on them: git only
    /// when `git` is named, a snapshot probe only when `snapshots` is. unreadable entries hide
    /// copies of every kind.
    fn gaps(&self) -> Vec<String> {
        let mut could: Vec<CouldNotCheck> = Vec::new();
        let mut unreadable = 0;
        for target in &self.card.targets {
            for item in &target.report.could_not_check {
                let kinds: &[&str] = match item {
                    CouldNotCheck::TargetMetadata => self.fail_on,
                    CouldNotCheck::PathCopies => &["git", "editor_backup", "sync"],
                    CouldNotCheck::Git
                    | CouldNotCheck::GitRepositoryLimit
                    | CouldNotCheck::GitUnavailable
                    | CouldNotCheck::GitHistoryShallow => &["git"],
                    CouldNotCheck::LocalSnapshots
                    | CouldNotCheck::ShadowCopies
                    | CouldNotCheck::BtrfsSnapshots
                    | CouldNotCheck::ZfsSnapshots => &["snapshots"],
                    CouldNotCheck::SharedBlocks => &["shared_blocks"],
                    CouldNotCheck::Cloud => &["cloud"],
                    CouldNotCheck::Trash => &["trash"],
                    CouldNotCheck::Thumbnail => &["thumbnail"],
                };
                if kinds.iter().any(|kind| self.fail_on.contains(kind)) && !could.contains(item) {
                    could.push(*item);
                }
            }
            unreadable += target.summary.unreadable;
        }
        let mut gaps: Vec<String> = could.iter().map(|item| item.text().to_owned()).collect();
        if unreadable > 0 {
            gaps.push(count(unreadable, "unreadable entry", "unreadable entries"));
        }
        gaps
    }

    pub(crate) fn ending(&self) -> Ending {
        let found = self
            .card
            .targets
            .iter()
            .filter(|target| self.counts(target))
            .count();
        if found > 0 {
            return Ending::Found(found);
        }
        let gaps = self.gaps();
        if gaps.is_empty() {
            Ending::NoneFound
        } else {
            Ending::NotFullyChecked(gaps)
        }
    }

    /// per target its path and its copies, or the detectors that found none; `-v` adds the
    /// actions and the verdict. then `not checked:` and the result.
    pub(crate) fn lines(&self, verbose: bool) -> Vec<Line> {
        let mut lines = Vec::new();
        for target in &self.card.targets {
            lines.push(Line::item(0, vec![whole(shown(&target.absolute()))]));
            let findings =
                copies::findings(target, self.card.excludes, &|copy| self.fails(copy), 2);
            // snapshots of the volume and a repository an erase would take follow this line: they
            // are not copies of this path.
            if !findings.iter().any(|finding| finding.tied) {
                let ran = target.copies.ran.names();
                lines.push(Line::text(
                    2,
                    if ran.is_empty() {
                        "no copies of known kinds found".to_owned()
                    } else {
                        format!("no copies of known kinds found ({})", ran.join(", "))
                    },
                ));
            }
            for finding in findings {
                if verbose {
                    lines.extend(finding.with_actions);
                } else {
                    lines.push(Line::item(2, finding.text));
                }
            }
            if verbose {
                let verdict = target.report.verdict_line();
                lines.push(Line::item(
                    2,
                    vec![
                        verdict_glyph(verdict.glyph),
                        words(format!(" {}", verdict.text)),
                    ],
                ));
            }
        }
        lines.push(Line::text(0, self.card.not_checked_line()));
        lines.push(self.ending_line());
        lines
    }

    /// `-q`: one line per copy that counts, `not fully checked:` when that is the ending, and
    /// always `not checked:` last.
    pub(crate) fn quiet_lines(&self) -> Vec<Line> {
        let mut lines = Vec::new();
        for target in &self.card.targets {
            let path = shown(&target.absolute());
            for finding in copies::findings(target, self.card.excludes, &|copy| self.fails(copy), 0)
            {
                if finding.fails {
                    let mut spans = vec![whole(path.clone()), words(": ")];
                    spans.extend(finding.text);
                    lines.push(Line::item(0, spans));
                }
            }
        }
        if let Ending::NotFullyChecked(_) = self.ending() {
            lines.push(self.ending_line());
        }
        lines.push(Line::text(0, self.card.not_checked_line()));
        lines
    }

    /// what the result line speaks of. a copy of a kind left out of `--fail-on` is still listed
    /// above it, so then the line names only the kinds the run fails on.
    fn kinds(&self) -> &'static str {
        let every = [
            "git",
            "editor_backup",
            "sync",
            "cloud",
            "shared_blocks",
            "trash",
            "thumbnail",
        ];
        if every.iter().all(|kind| self.fail_on.contains(kind)) {
            "known kinds"
        } else {
            "the kinds in --fail-on"
        }
    }

    /// `found:`, `none found:` or `not fully checked:`.
    fn ending_line(&self) -> Line {
        let kinds = self.kinds();
        let targets = self.card.targets.len();
        let paths = |n: usize| count(n as u64, "path", "paths");
        match self.ending() {
            Ending::Found(found) => {
                let of = if targets == 1 {
                    paths(found)
                } else {
                    format!("{found} of {}", paths(targets))
                };
                Line::item(
                    0,
                    vec![
                        label("found:", Paint::Warn),
                        words(format!(" copies of {kinds} for {of}")),
                    ],
                )
            }
            Ending::NoneFound => Line::text(
                0,
                format!("none found: no copies of {kinds} for {}", paths(targets)),
            ),
            Ending::NotFullyChecked(gaps) => {
                let rest = if kinds == "known kinds" {
                    "nothing else found".to_owned()
                } else {
                    format!("no copies of {kinds} found")
                };
                Line::item(
                    0,
                    vec![
                        label("not fully checked:", Paint::Warn),
                        words(format!(" {}; {rest}", gaps.join(", "))),
                    ],
                )
            }
        }
    }
}
