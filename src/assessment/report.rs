//! everything the card, the json document and the log say about one command-line target, read
//! once per target: its volume facts, what its walk counted, the verdict and the not-checked list.
//! the codes and the human strings come from the same values, so the two never disagree.

use std::path::{Path, PathBuf};

use super::key::{self, KeyFacts};
use super::not_checked::{self, CouldNotCheck, Coverage, Found, NotChecked};
use super::target::TargetFacts;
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
    /// judges a validated target from its facts (`target::observe`) and the counts of its walk.
    /// `found` and `could_not_check` come from the copies pass of the same target. the key facts
    /// are read here, and only where those facts point to a key (`key::detect`).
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
    use crate::assessment::target::{self, Journal, Os, TargetKind, TargetVolume};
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

    fn report(facts: TargetFacts, summary: &Summary) -> TargetReport {
        TargetReport::from_facts(
            Path::new("/srv/keys"),
            facts,
            summary,
            Found::default(),
            Vec::new(),
        )
    }

    #[test]
    fn shared_or_unread_extents_rule_out_an_in_place_verdict() {
        for fs in ["xfs", "ocfs2"] {
            let mut facts = rotational_ext4();
            facts.volume.filesystem = Some(fs.to_owned());
            let mut summary = Summary {
                files: 2,
                shared_checked: true,
                ..Summary::default()
            };
            let level = |summary: &Summary| report(facts.clone(), summary).verdict.level();
            assert_eq!(level(&summary), Level::InPlace);
            summary.shared = 1;
            assert_eq!(level(&summary), Level::WillNotReach);
            summary.shared_unknown = 1;
            let mixed = report(facts.clone(), &summary);
            assert_eq!(mixed.verdict.level(), Level::WillNotReach);
            assert_eq!(mixed.verdict.causes()[0].code(), "shared_blocks");
            assert!(mixed.verdict_line().text.contains("shared blocks"));
            summary.shared = 0;
            let unknown = report(facts.clone(), &summary);
            assert_eq!(unknown.verdict.level(), Level::Unknown);
            assert_eq!(unknown.verdict.causes()[0].code(), "shared_blocks_unknown");
            summary.shared_unknown = 0;
            summary.shared_checked = false;
            assert_eq!(level(&summary), Level::Unknown);
            assert_eq!(verdict::decide_fill(&facts).level(), Level::InPlace);
        }
    }

    #[test]
    fn name_only_needs_a_complete_walk_of_the_selected_files() {
        let facts = TargetFacts {
            volume: TargetVolume {
                filesystem: Some("apfs".to_owned()),
                ..TargetVolume::unread(Os::Macos)
            },
            ..rotational_ext4()
        };
        let mut summary = Summary {
            files: 1,
            dataless: 1,
            ..Summary::default()
        };
        let level = |summary: &Summary| report(facts.clone(), summary).verdict.level();
        assert_eq!(level(&summary), Level::NameOnly);
        summary.excluded = 1;
        let selected = report(facts.clone(), &summary);
        assert_eq!(selected.verdict.level(), Level::NameOnly);
        assert!(selected.verdict_line().text.contains("selected files"));
        summary.excluded = 0;
        for n in [1, 2] {
            summary.unreadable = n;
            let partial = report(facts.clone(), &summary);
            assert_eq!(partial.verdict.level(), Level::WillNotReach);
            assert_eq!(partial.verdict.causes(), [Cause::CopyOnWrite]);
            assert!(
                partial
                    .not_checked
                    .contains(&NotChecked::UnreadableEntries(n))
            );
        }
        summary.unreadable = 0;
        summary.depth_limited = true;
        assert_ne!(level(&summary), Level::NameOnly);
        summary.depth_limited = false;
        summary.files = 2;
        assert_ne!(level(&summary), Level::NameOnly);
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
            not_checked::line(&report.could_not_check, &report.not_checked),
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
            crate::preview::summarize(&[dir.path().to_path_buf()], true, &[], true).remove(0);
        let report = TargetReport::from_facts(
            dir.path(),
            target::observe(dir.path()),
            &summary,
            Found::default(),
            Vec::new(),
        );
        assert_eq!(report.facts, target::observe(dir.path()));
        assert_eq!(report.files.files, 1);
        assert_eq!(report.verdict.level(), report.verdict.causes()[0].level());
        assert_eq!(
            report
                .not_checked
                .contains(&NotChecked::EarlierVersionsInFreeSpace),
            report.verdict.leaves_earlier_versions()
        );
        assert!(
            not_checked::line(&report.could_not_check, &report.not_checked)
                .starts_with("not checked: ")
        );
    }
}
