//! everything the card, the json document and the log say about one command-line target, read
//! once per target: its volume facts, what its walk counted, the verdict and the not-checked list.
//! the codes and the human strings come from the same values, so the two never disagree.
#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the card shows the lines next; json uses the codes"
    )
)]

use std::path::{Path, PathBuf};

use super::key::{self, KeyFacts};
use super::not_checked::{self, CouldNotCheck, Coverage, Found, NotChecked};
use super::target::{self, TargetFacts};
use super::verdict::{self, FileFacts, TargetVerdict, VerdictLine};
use crate::preview::Summary;

/// one target of a file or tree erase.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TargetReport {
    pub(crate) path: PathBuf,
    pub(crate) facts: TargetFacts,
    pub(crate) files: FileFacts,
    pub(crate) coverage: Coverage,
    pub(crate) verdict: TargetVerdict,
    /// in priority order.
    pub(crate) not_checked: Vec<NotChecked>,
    /// probes that ran and gave no answer, in the order they were asked.
    pub(crate) could_not_check: Vec<CouldNotCheck>,
    /// the keys that protect the target: a luks container, a fscrypt folder.
    pub(crate) key: KeyFacts,
}

impl TargetReport {
    /// reads the volume facts of a validated target and judges it with the counts of its walk.
    /// `found` and `could_not_check` come from the copy search of the same target.
    pub(crate) fn for_erase(
        path: &Path,
        summary: &Summary,
        found: Found,
        could_not_check: Vec<CouldNotCheck>,
    ) -> Self {
        Self::from_facts(path, target::observe(path), summary, found, could_not_check)
    }

    /// the same from facts already read. the key facts are read here, and only where those facts
    /// point to a key (`key::detect`).
    pub(crate) fn from_facts(
        path: &Path,
        facts: TargetFacts,
        summary: &Summary,
        found: Found,
        could_not_check: Vec<CouldNotCheck>,
    ) -> Self {
        let files = FileFacts::of(summary);
        let coverage = Coverage::of(summary);
        let verdict = verdict::decide(&facts, &files);
        let not_checked = not_checked::for_erase(&verdict, coverage, found, facts.volume.os);
        let key = key::detect(path, &facts);
        Self {
            path: path.to_path_buf(),
            facts,
            files,
            coverage,
            verdict,
            not_checked,
            could_not_check,
            key,
        }
    }

    /// `<glyph> <verdict>: <reason>[ (<x> encrypts them)]`, with the glyph apart.
    pub(crate) fn verdict_line(&self) -> VerdictLine {
        self.verdict.line(&self.facts, &self.files)
    }

    /// the `· <fact>` lines the verdict's inputs and the key facts add under the target.
    pub(crate) fn fact_lines(&self) -> Vec<String> {
        let mut lines = verdict::fact_lines(&self.facts, &self.files);
        lines.extend(self.key.fact_lines(&self.path, &self.facts));
        lines
    }

    /// `not checked: <items>[, and N more]`.
    pub(crate) fn not_checked_line(&self) -> String {
        not_checked::line(&self.could_not_check, &self.not_checked)
    }

    /// the json `not_checked` codes, in priority order.
    pub(crate) fn not_checked_codes(&self) -> Vec<&'static str> {
        self.not_checked.iter().map(|item| item.code()).collect()
    }

    /// the json `could_not_check` codes.
    pub(crate) fn could_not_check_codes(&self) -> Vec<&'static str> {
        self.could_not_check
            .iter()
            .map(|item| item.code())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assessment::target::{Journal, Os, TargetKind, TargetVolume};
    use crate::assessment::verdict::{Cause, Level};
    use crate::storage::{Layers, Medium};
    use crate::wipe::facts::JournalMode;

    fn rotational_ext4() -> TargetFacts {
        TargetFacts {
            kind: TargetKind::Dir,
            link: None,
            volume: TargetVolume {
                filesystem: Some("ext4".to_owned()),
                mount: Some(PathBuf::from("/srv")),
                medium: Medium::Rotational,
                journal: Journal::Mode(JournalMode::Ordered),
                layers: Some(Layers::default()),
                ..TargetVolume::unread(Os::Linux)
            },
        }
    }

    #[test]
    fn a_report_joins_the_verdict_the_facts_and_the_not_checked_list() {
        let summary = Summary {
            files: 12,
            excluded: 2,
            ..Summary::default()
        };
        let report = TargetReport::from_facts(
            Path::new("/srv/keys"),
            rotational_ext4(),
            &summary,
            Found {
                git: true,
                sync: false,
            },
            vec![CouldNotCheck::Git],
        );
        assert_eq!(report.verdict.level(), Level::InPlace);
        assert_eq!(report.verdict.causes(), [Cause::Rotational]);
        assert_eq!(
            report.verdict_line().text,
            "overwrite writes in place: reported rotational, ext4"
        );
        assert!(report.fact_lines().is_empty());
        assert_eq!(
            report.not_checked_codes(),
            [
                "excluded_entries",
                "git_clones_and_forks",
                "earlier_versions_in_free_space",
                "backup_tools",
                "swap"
            ]
        );
        assert_eq!(report.could_not_check_codes(), ["git"]);
        assert_eq!(
            report.not_checked_line(),
            "not checked: git (timed out), what --exclude keeps (2 entries), other clones and forks, earlier versions in free space, and 2 more"
        );
    }

    #[test]
    fn a_compressed_tree_gets_the_fact_line_and_no_earlier_versions() {
        let facts = TargetFacts {
            volume: TargetVolume {
                filesystem: Some("ntfs".to_owned()),
                drive: Some('D'),
                ..TargetVolume::unread(Os::Windows)
            },
            ..rotational_ext4()
        };
        let summary = Summary {
            files: 4,
            compressed: 3,
            ..Summary::default()
        };
        let report = TargetReport::from_facts(
            Path::new(r"D:\data"),
            facts,
            &summary,
            Found::default(),
            Vec::new(),
        );
        assert_eq!(report.verdict.level(), Level::WillNotReach);
        assert_eq!(report.fact_lines(), ["3 files are compressed by ntfs"]);
        assert_eq!(report.not_checked_codes(), ["backup_tools", "recycle_bin"]);
    }

    #[test]
    fn a_real_target_reads_its_facts_once_and_stays_consistent() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a"), b"a").unwrap();
        let summary =
            crate::preview::summarize(&[dir.path().to_path_buf()], true, &[], true, false)
                .remove(0);
        let report = TargetReport::for_erase(dir.path(), &summary, Found::default(), Vec::new());
        assert_eq!(report.facts, target::observe(dir.path()));
        assert_eq!(report.files.files, 1);
        assert_eq!(report.verdict.level(), report.verdict.causes()[0].level());
        assert_eq!(
            report
                .not_checked
                .contains(&NotChecked::EarlierVersionsInFreeSpace),
            report.verdict.leaves_earlier_versions()
        );
        assert!(report.not_checked_line().starts_with("not checked: "));
    }
}
